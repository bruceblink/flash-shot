//! Explicitly authorized, prepared (not started) WASAPI loopback session.
//!
//! The caller selects an exact render endpoint. Nothing reads audio samples or
//! starts the stream here. The prepared session stays on its owning COM thread.

use crate::audio_pcm::LoopbackPcmFormat;
use std::{io, marker::PhantomData, rc::Rc};

const MAX_ENDPOINT_ID_UTF16: usize = 4096;

/// An initialized shared-mode loopback client, including its capture service.
/// The session cannot be sent or shared across threads. Dropping it releases
/// the capture client, the audio client, and then the COM apartment.
/// No Start, GetBuffer, or sample access is exposed by this slice.
pub struct PreparedLoopbackSession {
    format: LoopbackPcmFormat,
    buffer_frames: u32,
    #[cfg(windows)]
    _native: native::Session,
    _same_thread: PhantomData<Rc<()>>,
}

impl PreparedLoopbackSession {
    pub fn format(&self) -> LoopbackPcmFormat {
        self.format
    }

    pub fn buffer_frames(&self) -> u32 {
        self.buffer_frames
    }
}

/// Prepare only the exact authorized render endpoint, without starting capture.
/// Call on a dedicated background COM MTA thread, and drop the session there.
/// Endpoint changes or unsupported mix formats are errors, not fallback requests.
pub fn prepare_loopback_session(
    endpoint_id: &str,
    explicitly_authorized: bool,
) -> io::Result<PreparedLoopbackSession> {
    validate_request(endpoint_id, explicitly_authorized)?;
    #[cfg(windows)]
    {
        native::prepare(endpoint_id)
    }
    #[cfg(not(windows))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "WASAPI loopback preparation requires Windows",
        ))
    }
}

fn validate_request(endpoint_id: &str, explicitly_authorized: bool) -> io::Result<()> {
    if !explicitly_authorized {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "explicit authorization is required to prepare a WASAPI loopback session",
        ));
    }
    if endpoint_id.trim().is_empty()
        || endpoint_id.contains('\0')
        || endpoint_id
            .encode_utf16()
            .take(MAX_ENDPOINT_ID_UTF16 + 1)
            .count()
            > MAX_ENDPOINT_ID_UTF16
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid WASAPI endpoint identity",
        ));
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn validate_buffer_frames(format: LoopbackPcmFormat, frames: u32) -> io::Result<u32> {
    // The existing packet contract bounds one packet to one second.
    if frames == 0 || frames > format.sample_rate() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "WASAPI engine buffer exceeds the supported frame bound",
        ));
    }
    Ok(frames)
}

#[cfg(windows)]
mod native {
    use super::{PreparedLoopbackSession, validate_buffer_frames};
    use crate::audio_pcm::LoopbackPcmFormat;
    use std::{io, marker::PhantomData, ptr::NonNull, slice};
    use windows::{
        Win32::{
            Media::Audio::{
                AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE,
                IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, IMMEndpoint,
                MMDeviceEnumerator, WAVEFORMATEX, eRender,
            },
            System::Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
                CoUninitialize,
            },
        },
        core::{Interface, PCWSTR},
    };

    // Shared-mode requested engine buffer duration (100 ms, in 100 ns units).
    const BUFFER_DURATION: i64 = 1_000_000;
    const HEADER_BYTES: usize = 18;
    const EXTENSIBLE_BYTES: usize = 22;

    struct Apartment;

    impl Apartment {
        fn initialize() -> io::Result<Self> {
            // SAFETY: the caller owns one successful initialization on this thread.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
                .ok()
                .map_err(|error| api_error("CoInitializeEx", error))?;
            Ok(Self)
        }
    }

    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: exactly one matching successful initialization on this thread.
            unsafe { CoUninitialize() };
        }
    }

    /// A non-null OS-owned GetMixFormat result. No format pointer escapes.
    struct MixFormat(NonNull<WAVEFORMATEX>);

    impl MixFormat {
        /// SAFETY: ptr must be the sole task-allocation ownership returned by
        /// successful GetMixFormat, or a test allocation with the same layout.
        unsafe fn from_raw(ptr: *mut WAVEFORMATEX) -> io::Result<Self> {
            NonNull::new(ptr).map(Self).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "GetMixFormat returned null")
            })
        }

        fn parse(&self) -> io::Result<LoopbackPcmFormat> {
            // SAFETY: successful GetMixFormat guarantees the 18-byte header.
            // Read packed bytes rather than referencing unaligned SDK fields.
            let header =
                unsafe { slice::from_raw_parts(self.0.as_ptr().cast::<u8>(), HEADER_BYTES) };
            let extra = usize::from(u16::from_le_bytes([header[16], header[17]]));
            if !matches!(extra, 0 | EXTENSIBLE_BYTES) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "unsupported GetMixFormat extension size",
                ));
            }
            // SAFETY: GetMixFormat returns the complete WAVEFORMATEX allocation
            // including cbSize extension bytes; admit only bounded known sizes.
            let bytes = unsafe {
                slice::from_raw_parts(self.0.as_ptr().cast::<u8>(), HEADER_BYTES + extra)
            };
            LoopbackPcmFormat::parse_wave_format(bytes)
        }
    }

    impl Drop for MixFormat {
        fn drop(&mut self) {
            // SAFETY: this guard owns the task allocation and frees it exactly once.
            unsafe { CoTaskMemFree(Some(self.0.as_ptr().cast())) };
        }
    }

    // Field declaration order is the release order. Never uninitialize COM
    // before either interface has been released. No stream was started.
    pub(super) struct Session {
        _capture: IAudioCaptureClient,
        _client: IAudioClient,
        _apartment: Apartment,
    }

    fn api_error(operation: &str, error: windows::core::Error) -> io::Error {
        io::Error::other(format!(
            "WASAPI {operation} failed (HRESULT 0x{:08x}): {error}",
            error.code().0 as u32
        ))
    }

    pub(super) fn prepare(endpoint_id: &str) -> io::Result<PreparedLoopbackSession> {
        let apartment = Apartment::initialize()?;
        // SAFETY: all interfaces below are created and used on this COM thread.
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|error| api_error("CoCreateInstance", error))?;
        let wide: Vec<u16> = endpoint_id.encode_utf16().chain(Some(0)).collect();
        // SAFETY: request validation rejects embedded NULs; wide lives through call.
        let device = unsafe { enumerator.GetDevice(PCWSTR(wide.as_ptr())) }
            .map_err(|error| api_error("GetDevice", error))?;
        let endpoint: IMMEndpoint = device
            .cast()
            .map_err(|error| api_error("IMMEndpoint", error))?;
        let flow =
            unsafe { endpoint.GetDataFlow() }.map_err(|error| api_error("GetDataFlow", error))?;
        let state = unsafe { device.GetState() }.map_err(|error| api_error("GetState", error))?;
        if flow != eRender || state != DEVICE_STATE_ACTIVE {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "selected WASAPI endpoint is not an active render endpoint",
            ));
        }
        // SAFETY: only the exact authorized live render device is activated.
        let client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None) }
            .map_err(|error| api_error("Activate(IAudioClient)", error))?;
        let ptr =
            unsafe { client.GetMixFormat() }.map_err(|error| api_error("GetMixFormat", error))?;
        let mix = unsafe { MixFormat::from_raw(ptr) }?;
        let format = mix.parse()?;
        // SAFETY: the live mix allocation is retained through Initialize. Shared
        // loopback only; no event mode, exclusive mode, Start, or sample access.
        unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                BUFFER_DURATION,
                0,
                mix.0.as_ptr(),
                None,
            )
        }
        .map_err(|error| api_error("Initialize(shared loopback)", error))?;
        let buffer_frames = validate_buffer_frames(
            format,
            unsafe { client.GetBufferSize() }.map_err(|error| api_error("GetBufferSize", error))?,
        )?;
        let capture: IAudioCaptureClient = unsafe { client.GetService() }
            .map_err(|error| api_error("GetService(IAudioCaptureClient)", error))?;
        // Release temporary references before transferring apartment ownership.
        drop(mix);
        drop(endpoint);
        drop(device);
        drop(enumerator);
        Ok(PreparedLoopbackSession {
            format,
            buffer_frames,
            _native: Session {
                _capture: capture,
                _client: client,
                _apartment: apartment,
            },
            _same_thread: PhantomData,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::System::Com::CoTaskMemAlloc;

        #[test]
        fn s2b_native_mix_format_guard_rejects_null_and_bounded_malformed_headers() {
            assert!(unsafe { MixFormat::from_raw(std::ptr::null_mut()) }.is_err());
            // Test real task allocator ownership without opening an audio endpoint.
            for extra in [0_u16, 23, u16::MAX] {
                let mut bytes = [0_u8; HEADER_BYTES];
                bytes[..2].copy_from_slice(&1_u16.to_le_bytes());
                bytes[2..4].copy_from_slice(&2_u16.to_le_bytes());
                bytes[4..8].copy_from_slice(&48_000_u32.to_le_bytes());
                bytes[8..12].copy_from_slice(&192_000_u32.to_le_bytes());
                bytes[12..14].copy_from_slice(&4_u16.to_le_bytes());
                bytes[14..16].copy_from_slice(&16_u16.to_le_bytes());
                bytes[16..18].copy_from_slice(&extra.to_le_bytes());
                // SAFETY: allocate exactly the test header. Invalid extension
                // sizes must be rejected before the parser would read beyond it.
                let ptr = unsafe { CoTaskMemAlloc(HEADER_BYTES) }.cast::<u8>();
                assert!(!ptr.is_null());
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, HEADER_BYTES) };
                let owned = unsafe { MixFormat::from_raw(ptr.cast()) }.unwrap();
                if extra == 0 {
                    assert_eq!(owned.parse().unwrap().sample_rate(), 48_000);
                } else {
                    assert_eq!(
                        owned.parse().unwrap_err().kind(),
                        io::ErrorKind::Unsupported
                    );
                }
                drop(owned);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s2b_native_session_requires_explicit_authorization_and_bounded_exact_identity() {
        let error = |id: &str, allowed| prepare_loopback_session(id, allowed).err().unwrap().kind();
        assert_eq!(error("endpoint", false), io::ErrorKind::PermissionDenied);
        assert_eq!(error("", false), io::ErrorKind::PermissionDenied);
        for id in [
            "",
            " \t",
            "endpoint\0suffix",
            &"x".repeat(MAX_ENDPOINT_ID_UTF16 + 1),
        ] {
            assert_eq!(error(id, true), io::ErrorKind::InvalidInput);
        }
        assert!(validate_request("Opaque Endpoint ID", true).is_ok());
        assert!(validate_request(&"😀".repeat(MAX_ENDPOINT_ID_UTF16 / 2), true).is_ok());
        assert!(validate_request(&"😀".repeat(MAX_ENDPOINT_ID_UTF16 / 2 + 1), true).is_err());
        #[cfg(not(windows))]
        assert_eq!(error("endpoint", true), io::ErrorKind::Unsupported);
    }

    #[test]
    fn s2b_native_session_bounds_engine_buffer_before_exposing_session() {
        let bytes = [1, 0, 2, 0, 128, 187, 0, 0, 0, 238, 2, 0, 4, 0, 16, 0, 0, 0];
        let format = LoopbackPcmFormat::parse_wave_format(&bytes).unwrap();
        assert_eq!(validate_buffer_frames(format, 1).unwrap(), 1);
        assert_eq!(validate_buffer_frames(format, 48_000).unwrap(), 48_000);
        for invalid in [0, 48_001, u32::MAX] {
            assert_eq!(
                validate_buffer_frames(format, invalid).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn s2b_native_session_preparation_when_requested() {
        if std::env::var("FLASH_SHOT_S2B_NATIVE_SESSION_REQUIRED").as_deref() != Ok("1") {
            return;
        }
        // This gate initializes a session only when an actual default exists.
        // It never starts capture, regardless of the endpoint inventory.
        let inventory = crate::audio_endpoint::discover_render_endpoints().unwrap();
        let Some(id) = inventory.default_multimedia_id() else {
            println!(
                "S2B_NATIVE_SESSION_BLOCKED no_default=true active_count={} capture_started=false",
                inventory.active_ids().len()
            );
            return;
        };
        let prepared = prepare_loopback_session(id, true).unwrap();
        println!(
            "S2B_NATIVE_SESSION_PREPARED rate={} channels={} buffer_frames={} capture_started=false",
            prepared.format().sample_rate(),
            prepared.format().channels(),
            prepared.buffer_frames()
        );
        drop(prepared);
    }
}
