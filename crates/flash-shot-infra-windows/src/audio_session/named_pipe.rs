//! One-shot, local Windows PCM byte-stream pipe. No capture device or FFmpeg
//! process is opened here. PIPE_NOWAIT is used only on the server handle.
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub const MAX_PIPE_OPERATION: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(5);

#[derive(Clone, Default)]
pub struct PipeCancel(Arc<AtomicBool>);

impl PipeCancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub(super) fn check(&self) -> io::Result<()> {
        if self.0.load(Ordering::Acquire) {
            Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "PCM pipe cancelled",
            ))
        } else {
            Ok(())
        }
    }
}

struct Operation<'a> {
    start: Instant,
    timeout: Duration,
    cancel: &'a PipeCancel,
}

impl<'a> Operation<'a> {
    fn new(timeout: Duration, cancel: &'a PipeCancel) -> io::Result<Self> {
        if timeout.is_zero() || timeout > MAX_PIPE_OPERATION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "PCM pipe deadline outside 0–30 seconds",
            ));
        }
        Ok(Self {
            start: Instant::now(),
            timeout,
            cancel,
        })
    }

    fn remaining(&self) -> io::Result<Duration> {
        self.cancel.check()?;
        let remaining = self.timeout.saturating_sub(self.start.elapsed());
        if remaining.is_zero() {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "PCM pipe deadline expired",
            ))
        } else {
            Ok(remaining)
        }
    }

    fn wait(&self) -> io::Result<()> {
        std::thread::sleep(self.remaining()?.min(POLL_INTERVAL));
        Ok(())
    }
}

fn write_exact(
    bytes: &[u8],
    op: &Operation<'_>,
    mut write: impl FnMut(&[u8]) -> io::Result<usize>,
) -> io::Result<()> {
    let mut offset = 0;
    loop {
        op.remaining()?;
        if offset == bytes.len() {
            return Ok(());
        }
        // Bound individual OS calls; a partial write can end mid-frame.
        // Advance by exact bytes, never by rounded-down frames.
        let chunk = &bytes[offset..bytes.len().min(offset + 16 * 1024)];
        let count = write(chunk)?;
        if count > chunk.len() {
            return Err(io::Error::other("PCM pipe returned invalid write count"));
        }
        if count == 0 {
            op.wait()?;
        } else {
            offset += count;
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::{audio_pcm::LoopbackPcmFormat, audio_session::CapturedLoopbackPacket};
    use std::{
        ffi::c_void,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_INSUFFICIENT_BUFFER, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING,
            INVALID_HANDLE_VALUE, LocalFree,
        },
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
                SDDL_REVISION_1,
            },
            Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
            GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_OUTBOUND, WriteFile},
        System::{
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, PIPE_NOWAIT, PIPE_READMODE_BYTE,
                PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
            },
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
    };

    const BUFFER_BYTES: u32 = 64 * 1024;

    struct LocalAllocation(*mut c_void);
    impl Drop for LocalAllocation {
        fn drop(&mut self) {
            // SAFETY: only successful LocalAlloc-family results are wrapped.
            unsafe {
                LocalFree(self.0);
            }
        }
    }

    fn user_only_descriptor() -> io::Result<LocalAllocation> {
        let mut token = ptr::null_mut();
        // SAFETY: current process pseudo-handle is valid; token is an out parameter.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: OpenProcessToken returned a new owned handle.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut size = 0;
        // SAFETY: null/zero queries the required allocation length.
        let ok = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                ptr::null_mut(),
                0,
                &mut size,
            )
        };
        if ok != 0
            || io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
            || size < std::mem::size_of::<TOKEN_USER>() as u32
            || size > 4096
        {
            return Err(io::Error::other("invalid PCM pipe token user size"));
        }
        // TOKEN_USER includes pointers; allocate with pointer alignment.
        let mut storage = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        // SAFETY: storage is aligned and contains at least size writable bytes.
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                storage.as_mut_ptr().cast(),
                size,
                &mut size,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: successful TokenUser query initialized the TOKEN_USER and SID
        // in live, suitably aligned storage. No pointer outlives that storage.
        let sid = unsafe { (*storage.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        let mut sid_string = ptr::null_mut();
        // SAFETY: SID is provided by the OS; out pointer is valid.
        if unsafe { ConvertSidToStringSidW(sid, &mut sid_string) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let _sid_allocation = LocalAllocation(sid_string.cast());
        let mut len = 0;
        // SAFETY: API returns a NUL-terminated UTF-16 string.
        while unsafe { *sid_string.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: len is the length of the live string, excluding NUL.
        let sid = String::from_utf16(unsafe { std::slice::from_raw_parts(sid_string, len) })
            .map_err(io::Error::other)?;
        // Protected DACL; only the process token user receives pipe access.
        // FFmpeg must run under that same user. No inheritable handle.
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;{sid})")
            .encode_utf16()
            .chain([0])
            .collect();
        let mut descriptor = ptr::null_mut();
        // SAFETY: NUL-terminated SDDL and valid out pointer.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(LocalAllocation(descriptor))
    }

    /// Owns an unconnected one-instance pipe. The path is created before a
    /// client is launched; drop or failed connect closes the server handle.
    pub struct PcmPipeListener {
        name: String,
        format: LoopbackPcmFormat,
        handle: OwnedHandle,
    }

    impl PcmPipeListener {
        pub fn create(format: LoopbackPcmFormat) -> io::Result<Self> {
            let mut nonce = [0u8; 16];
            // SAFETY: the OS writes only the supplied 16-byte buffer.
            let status = unsafe {
                BCryptGenRandom(
                    ptr::null_mut(),
                    nonce.as_mut_ptr(),
                    nonce.len() as u32,
                    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                )
            };
            if status < 0 {
                return Err(io::Error::other(format!(
                    "PCM pipe random name failed: {status:#x}"
                )));
            }
            let nonce = u128::from_le_bytes(nonce);
            let name = format!(
                r"\\.\pipe\flash-shot-pcm-{}-{nonce:032x}",
                std::process::id()
            );
            let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
            let sd = user_only_descriptor()?;
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: 0,
            };
            // SAFETY: path and descriptor are live for the call. No overlapped
            // flag is used: PIPE_NOWAIT makes connection and byte writes pollable.
            let handle = unsafe {
                CreateNamedPipeW(
                    wide.as_ptr(),
                    PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    1,
                    BUFFER_BYTES,
                    0,
                    0,
                    &sa,
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a successful CreateNamedPipeW returned an owned handle.
            let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
            Ok(Self {
                name,
                format,
                handle,
            })
        }

        pub fn name(&self) -> &str {
            &self.name
        }

        pub fn format(&self) -> LoopbackPcmFormat {
            self.format
        }

        pub fn connect(self, timeout: Duration, cancel: &PipeCancel) -> io::Result<PcmPipeWriter> {
            let op = Operation::new(timeout, cancel)?;
            loop {
                op.remaining()?;
                // SAFETY: synchronous, nonblocking server owned by self.
                let ok = unsafe { ConnectNamedPipe(self.handle.as_raw_handle(), ptr::null_mut()) };
                if ok != 0 {
                    // In PIPE_NOWAIT a nonzero result means listening, not connected.
                    op.wait()?;
                    continue;
                }
                let error = io::Error::last_os_error();
                match error.raw_os_error().map(|code| code as u32) {
                    Some(ERROR_PIPE_CONNECTED) => break, // client won the race
                    Some(ERROR_PIPE_LISTENING) => op.wait()?,
                    _ => return Err(error),
                }
            }
            op.remaining()?;
            Ok(PcmPipeWriter {
                format: self.format,
                handle: Some(self.handle),
            })
        }
    }

    /// Single writer. One operation at a time. A failed write aborts the
    /// stream (a prefix may already be visible); never retry the whole packet.
    pub struct PcmPipeWriter {
        format: LoopbackPcmFormat,
        handle: Option<OwnedHandle>,
    }

    impl PcmPipeWriter {
        pub fn write_packet(
            &mut self,
            packet: &CapturedLoopbackPacket,
            timeout: Duration,
            cancel: &PipeCancel,
        ) -> io::Result<()> {
            let bytes = packet.pcm().bytes();
            if packet.format() != self.format
                || self.format.packet_byte_len(packet.pcm().frames()).ok() != Some(bytes.len())
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "PCM pipe packet format or length mismatch",
                ));
            }
            let op = Operation::new(timeout, cancel)?;
            let result = match &self.handle {
                Some(handle) => write_exact(bytes, &op, |chunk| {
                    let mut count = 0;
                    // SAFETY: valid synchronous server handle, live immutable
                    // buffer, bounded byte count and valid output pointer.
                    let ok = unsafe {
                        WriteFile(
                            handle.as_raw_handle(),
                            chunk.as_ptr(),
                            chunk.len() as u32,
                            &mut count,
                            ptr::null_mut(),
                        )
                    };
                    if ok == 0 {
                        Err(io::Error::last_os_error())
                    } else {
                        Ok(count as usize)
                    }
                }),
                None => Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "PCM pipe already aborted",
                )),
            };
            if result.is_err() {
                self.handle.take(); // close; cannot retry an uncertain prefix
            }
            result
        }

        /// Close the server handle. No blocking FlushFileBuffers is performed.
        /// Success means the handle was still open, not that a client decoded
        /// the accepted bytes. Verify peer byte receipt separately.
        pub fn finish(mut self) -> io::Result<()> {
            self.handle.take().map(drop).ok_or_else(|| {
                io::Error::new(io::ErrorKind::BrokenPipe, "PCM pipe already aborted")
            })
        }
    }
}

#[cfg(windows)]
pub use platform::{PcmPipeListener, PcmPipeWriter};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s2b_pcm_pipe_partial_and_zero_writes_preserve_exact_bytes() {
        let cancel = PipeCancel::default();
        let op = Operation::new(Duration::from_secs(1), &cancel).unwrap();
        let data: Vec<u8> = (0..40_000).map(|i| (i % 251) as u8).collect();
        let mut sink = Vec::new();
        let mut calls = 0;
        write_exact(&data, &op, |chunk| {
            calls += 1;
            assert!(chunk.len() <= 16 * 1024);
            if calls % 3 == 0 {
                return Ok(0);
            }
            let count = chunk.len().min(3333);
            sink.extend_from_slice(&chunk[..count]);
            Ok(count)
        })
        .unwrap();
        assert_eq!(sink, data);
    }

    #[test]
    fn s2b_pcm_pipe_deadline_and_cancel_are_terminal() {
        let cancel = PipeCancel::default();
        assert!(Operation::new(Duration::ZERO, &cancel).is_err());
        assert!(Operation::new(Duration::from_secs(31), &cancel).is_err());
        let op = Operation::new(Duration::from_millis(20), &cancel).unwrap();
        assert_eq!(
            write_exact(&[1], &op, |_| Ok(0)).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        let op = Operation::new(Duration::from_secs(1), &cancel).unwrap();
        let signal = cancel.clone();
        let mut calls = 0;
        assert_eq!(
            write_exact(&[1, 2], &op, |_| {
                calls += 1;
                signal.cancel();
                Ok(1)
            })
            .unwrap_err()
            .kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(calls, 1);
        assert_eq!(
            write_exact(&[1], &op, |_| panic!("cancelled write"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn s2b_pcm_pipe_failure_does_not_retry_or_round_partial_prefix() {
        let cancel = PipeCancel::default();
        let op = Operation::new(Duration::from_secs(1), &cancel).unwrap();
        let mut calls = 0;
        let error = write_exact(&[1, 2, 3, 4], &op, |chunk| {
            calls += 1;
            match calls {
                1 => {
                    assert_eq!(chunk, [1, 2, 3, 4]);
                    Ok(1)
                }
                2 => {
                    assert_eq!(chunk, [2, 3, 4]);
                    Err(io::ErrorKind::BrokenPipe.into())
                }
                _ => panic!("unexpected retry"),
            }
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(calls, 2);
        assert!(write_exact(&[1], &op, |_| Ok(2)).is_err());
    }

    #[cfg(windows)]
    mod native {
        use super::*;
        use crate::{
            audio_pcm::{LoopbackPcmFormat, LoopbackPcmPacket},
            audio_session::CapturedLoopbackPacket,
        };
        use std::{fs::File, io::Read, thread};
        const DEADLINE: Duration = Duration::from_secs(5);

        fn format() -> LoopbackPcmFormat {
            LoopbackPcmFormat::parse_wave_format(&[
                1, 0, 2, 0, 0, 238, 2, 0, 0, 184, 11, 0, 4, 0, 16, 0, 0, 0,
            ])
            .unwrap()
        }

        fn packet(data: &[u8]) -> CapturedLoopbackPacket {
            let format = format();
            let pcm =
                LoopbackPcmPacket::from_buffer(format, (data.len() / 4) as u32, 0, Some(data))
                    .unwrap()
                    .try_into_owned()
                    .unwrap();
            CapturedLoopbackPacket {
                format,
                pcm,
                position: None,
            }
        }

        #[test]
        fn s2b_pcm_pipe_native_early_client_roundtrip_and_eof() {
            let cancel = PipeCancel::default();
            let pipe = PcmPipeListener::create(format()).unwrap();
            let name = pipe.name().to_owned();
            let other = PcmPipeListener::create(format()).unwrap();
            assert_ne!(other.name(), name);
            let mut client = File::open(&name).unwrap(); // before ConnectNamedPipe
            let mut writer = pipe.connect(DEADLINE, &cancel).unwrap();
            let data: Vec<u8> = (0..384_000).map(|i| (i % 251) as u8).collect();
            let p = packet(&data);
            let (done, receipt) = std::sync::mpsc::channel();
            let (eof, eof_receipt) = std::sync::mpsc::channel();
            let worker = thread::spawn(move || {
                let mut actual = vec![0; data.len()];
                client.read_exact(&mut actual).unwrap();
                assert_eq!(actual, data);
                done.send(()).unwrap();
                // Server closes only after receipt; no unbounded flush.
                let mut tail = [0; 1];
                assert_eq!(client.read(&mut tail).unwrap(), 0);
                eof.send(()).unwrap();
            });
            writer.write_packet(&p, DEADLINE, &cancel).unwrap();
            receipt.recv_timeout(DEADLINE).unwrap();
            writer.finish().unwrap();
            eof_receipt.recv_timeout(DEADLINE).unwrap();
            worker.join().unwrap();
            assert!(File::open(name).is_err());
        }

        #[test]
        fn s2b_pcm_pipe_native_connect_timeout_cancel_and_peer_loss() {
            let pipe = PcmPipeListener::create(format()).unwrap();
            let name = pipe.name().to_owned();
            let cancel = PipeCancel::default();
            assert!(
                matches!(pipe.connect(Duration::from_millis(50), &cancel), Err(e) if e.kind() == io::ErrorKind::TimedOut)
            );
            assert!(File::open(name).is_err());
            let pipe = PcmPipeListener::create(format()).unwrap();
            let signal = cancel.clone();
            let worker =
                thread::spawn(move || pipe.connect(DEADLINE, &signal).err().unwrap().kind());
            cancel.cancel();
            assert_eq!(worker.join().unwrap(), io::ErrorKind::Interrupted);

            let cancel = PipeCancel::default();
            let pipe = PcmPipeListener::create(format()).unwrap();
            let client = File::open(pipe.name()).unwrap();
            let mut writer = pipe.connect(DEADLINE, &cancel).unwrap();
            drop(client);
            let p = packet(&[1, 2, 3, 4]);
            assert!(writer.write_packet(&p, DEADLINE, &cancel).is_err());
            assert_eq!(
                writer
                    .write_packet(&p, DEADLINE, &cancel)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::BrokenPipe
            );
            assert!(writer.finish().is_err());
        }

        #[test]
        fn s2b_pcm_pipe_native_late_client_and_cancelled_write() {
            let cancel = PipeCancel::default();
            let pipe = PcmPipeListener::create(format()).unwrap();
            let name = pipe.name().to_owned();
            let signal = cancel.clone();
            let (ready, wait) = std::sync::mpsc::channel();
            let worker = thread::spawn(move || {
                ready.send(()).unwrap();
                pipe.connect(DEADLINE, &signal).unwrap()
            });
            wait.recv_timeout(DEADLINE).unwrap();
            thread::sleep(Duration::from_millis(25));
            let _client = File::open(name).unwrap();
            let mut writer = worker.join().unwrap();
            let p = packet(&[1, 2, 3, 4]);
            cancel.cancel();
            assert_eq!(
                writer
                    .write_packet(&p, DEADLINE, &cancel)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::Interrupted
            );
            assert!(writer.finish().is_err());
        }

        #[test]
        fn s2b_pcm_pipe_native_stalled_reader_has_bounded_failure() {
            let cancel = PipeCancel::default();
            let pipe = PcmPipeListener::create(format()).unwrap();
            let _client = File::open(pipe.name()).unwrap();
            let mut writer = pipe.connect(DEADLINE, &cancel).unwrap();
            let p = packet(&vec![3; 384_000]);
            let error = writer
                .write_packet(&p, Duration::from_millis(100), &cancel)
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
            assert!(writer.finish().is_err());
        }
    }
}
