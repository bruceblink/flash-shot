//! Explicitly authorized WASAPI loopback preparation and single-packet capture.
//!
//! The caller selects an exact render endpoint. Preparing never starts capture;
//! an explicit consuming start call creates a running, thread-owned session.

use crate::audio_pcm::{LoopbackPcmFormat, LoopbackPcmPacket};

#[cfg(any(windows, test))]
pub mod audio_pipeline;
#[cfg(any(windows, test))]
mod capture;
#[cfg(any(windows, test))]
pub mod capture_worker;
#[cfg(any(windows, test))]
pub mod named_pipe;
#[cfg(any(windows, test))]
pub mod pipe_stream;
#[cfg(any(windows, test))]
pub mod timeline;
pub mod transport;
use std::{io, marker::PhantomData, rc::Rc};

const MAX_ENDPOINT_ID_UTF16: usize = 4096;

/// An initialized shared-mode loopback client, including its capture service.
/// The session cannot be sent or shared across threads. Dropping it releases
/// the capture client, the audio client, and then the COM apartment.
/// Preparation never starts capture. Call start explicitly to consume it.
pub struct PreparedLoopbackSession {
    format: LoopbackPcmFormat,
    buffer_frames: u32,
    #[cfg(windows)]
    native: native::Session,
    _same_thread: PhantomData<Rc<()>>,
}

impl PreparedLoopbackSession {
    pub fn format(&self) -> LoopbackPcmFormat {
        self.format
    }

    pub fn buffer_frames(&self) -> u32 {
        self.buffer_frames
    }

    /// Explicitly starts the already authorized session. Consumes preparation
    /// so a failed or stopped session cannot be restarted accidentally.
    pub fn start(self) -> io::Result<RunningLoopbackSession> {
        #[cfg(windows)]
        {
            let inner = capture::Started::start(self.native, self.format, self.buffer_frames)?;
            Ok(RunningLoopbackSession {
                format: self.format,
                buffer_frames: self.buffer_frames,
                inner,
                _same_thread: PhantomData,
            })
        }
        #[cfg(not(windows))]
        {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "WASAPI capture requires Windows",
            ))
        }
    }
}

/// Device frame position and QPC-derived time in 100 ns units. These are
/// observations only, not a synchronized video timeline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoopbackPacketPosition {
    pub device_frames: u64,
    pub qpc_100ns: u64,
}

/// An owned packet. All OS buffer references have already been released.
/// When the timestamp error flag is set, position is absent.
#[derive(Debug, PartialEq)]
pub struct CapturedLoopbackPacket {
    format: LoopbackPcmFormat,
    pcm: LoopbackPcmPacket<'static>,
    position: Option<LoopbackPacketPosition>,
}

impl CapturedLoopbackPacket {
    pub fn format(&self) -> LoopbackPcmFormat {
        self.format
    }
    pub fn pcm(&self) -> &LoopbackPcmPacket<'static> {
        &self.pcm
    }
    pub fn position(&self) -> Option<LoopbackPacketPosition> {
        self.position
    }
}

/// One running session on the COM-owning thread. Dropping attempts Stop once.
/// Explicit stop reports errors. Any read/release failure poisons the session.
pub struct RunningLoopbackSession {
    format: LoopbackPcmFormat,
    buffer_frames: u32,
    #[cfg(windows)]
    inner: capture::Started<native::Session>,
    _same_thread: PhantomData<Rc<()>>,
}

impl RunningLoopbackSession {
    pub fn format(&self) -> LoopbackPcmFormat {
        self.format
    }
    pub fn buffer_frames(&self) -> u32 {
        self.buffer_frames
    }
    /// Poll once without sleeping or retaining the native buffer. None is an
    /// empty poll, not a synthesized packet. A returned packet is fully owned.
    pub fn read_packet(&mut self) -> io::Result<Option<CapturedLoopbackPacket>> {
        #[cfg(windows)]
        {
            self.inner.read()
        }
        #[cfg(not(windows))]
        {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "WASAPI capture requires Windows",
            ))
        }
    }
    /// Terminal stop. Even on error the session is consumed and COM released.
    pub fn stop(self) -> io::Result<()> {
        #[cfg(windows)]
        {
            self.inner.stop()
        }
        #[cfg(not(windows))]
        {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "WASAPI capture requires Windows",
            ))
        }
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
    use super::capture::{Backend, Header};
    use super::{PreparedLoopbackSession, validate_buffer_frames};
    use crate::audio_pcm::{LoopbackPcmFormat, PACKET_SILENT};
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

    // Field declaration order is the release order. Started owns the Stop
    // attempt before these interfaces and the apartment are released.
    pub(super) struct Session {
        capture: IAudioCaptureClient,
        client: IAudioClient,
        _apartment: Apartment,
        format: LoopbackPcmFormat,
        pending: Option<(Header, *mut u8)>,
    }

    impl Backend for Session {
        fn start(&mut self) -> io::Result<()> {
            // SAFETY: initialized client, on its owning COM thread.
            unsafe { self.client.Start() }.map_err(|error| api_error("Start", error))
        }

        fn stop(&mut self) -> io::Result<()> {
            // SAFETY: Started attempts Stop once; all packet guards are gone.
            unsafe { self.client.Stop() }.map_err(|error| api_error("Stop", error))
        }

        fn next_size(&mut self) -> io::Result<u32> {
            if self.pending.is_some() {
                return Err(io::Error::other("native packet is still acquired"));
            }
            // SAFETY: the session is started and there is no outstanding buffer.
            unsafe { self.capture.GetNextPacketSize() }
                .map_err(|error| api_error("GetNextPacketSize", error))
        }

        fn acquire(&mut self) -> io::Result<Option<Header>> {
            if self.pending.is_some() {
                return Err(io::Error::other("native packet is still acquired"));
            }
            let mut data = std::ptr::null_mut();
            let mut header = Header {
                frames: 0,
                flags: 0,
                device_position: 0,
                qpc_100ns: 0,
            };
            // SAFETY: live capture interface on the owning thread, all outputs
            // are valid writable storage. A failing call acquires nothing.
            unsafe {
                self.capture.GetBuffer(
                    &mut data,
                    &mut header.frames,
                    &mut header.flags,
                    Some(&mut header.device_position),
                    Some(&mut header.qpc_100ns),
                )
            }
            .map_err(|error| api_error("GetBuffer", error))?;
            // AUDCLNT_S_BUFFER_EMPTY is success with zero frames. In that
            // case other output fields may be unspecified; do not release.
            if header.frames == 0 {
                return Ok(None);
            }
            self.pending = Some((header, data));
            Ok(Some(header))
        }

        fn data(&self, len: usize) -> io::Result<&[u8]> {
            let (header, ptr) = self
                .pending
                .ok_or_else(|| io::Error::other("no native packet acquired"))?;
            if header.flags & PACKET_SILENT != 0
                || self.format.packet_byte_len(header.frames)? != len
                || ptr.is_null()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid native PCM buffer metadata",
                ));
            }
            // SAFETY: a successful non-silent GetBuffer guarantees exactly
            // frames * block_align readable contiguous bytes until ReleaseBuffer.
            // The engine bound has been validated and the borrow cannot escape
            // acquisition or overlap the mutable release.
            Ok(unsafe { slice::from_raw_parts(ptr, len) })
        }

        fn release(&mut self, frames: u32) -> io::Result<()> {
            let (header, _) = self
                .pending
                .take()
                .ok_or_else(|| io::Error::other("native packet was not acquired"))?;
            // Never retry a failed or ambiguous release. Only full packet or
            // zero frames is legal; reject any other count after relinquishing it.
            let valid = frames == 0 || frames == header.frames;
            // SAFETY: one matching successful nonempty GetBuffer on this thread.
            unsafe { self.capture.ReleaseBuffer(if valid { frames } else { 0 }) }
                .map_err(|error| api_error("ReleaseBuffer", error))?;
            if !valid {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid native release frame count",
                ));
            }
            Ok(())
        }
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
            native: Session {
                capture,
                client,
                _apartment: apartment,
                format,
                pending: None,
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
    #[cfg(windows)]
    #[test]
    fn s2b_native_capture_lifecycle_when_requested() {
        if std::env::var("FLASH_SHOT_S2B_NATIVE_CAPTURE_REQUIRED").as_deref() != Ok("1") {
            return;
        }
        let inventory = crate::audio_endpoint::discover_render_endpoints().unwrap();
        let Some(id) = inventory.default_multimedia_id() else {
            println!(
                "S2B_NATIVE_CAPTURE_BLOCKED no_default=true active_count={} capture_started=false",
                inventory.active_ids().len()
            );
            return;
        };
        let mut session = prepare_loopback_session(id, true).unwrap().start().unwrap();
        // Disposable runner only: bounded poll, no playback injection, no
        // recording, no sample or endpoint identity output. No packet is a
        // distinct observation, never a claim of successful sample capture.
        let mut packets = 0;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
        while std::time::Instant::now() < deadline {
            if let Some(packet) = session.read_packet().unwrap() {
                assert!(packet.pcm().frames() <= session.buffer_frames());
                assert_eq!(
                    packet.pcm().bytes().len(),
                    session
                        .format()
                        .packet_byte_len(packet.pcm().frames())
                        .unwrap()
                );
                packets = 1;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        session.stop().unwrap();
        println!(
            "S2B_NATIVE_CAPTURE_LIFECYCLE_STARTED packets={packets} stopped=true persisted=false"
        );
    }
}
