//! Single-packet acquisition and terminal capture lifecycle.
//! The private backend abstraction permits deterministic failure-path tests
//! without touching an audio endpoint. Native slices never leave the guard.

use super::{CapturedLoopbackPacket, LoopbackPacketPosition};
use crate::audio_pcm::{
    LoopbackPcmFormat, LoopbackPcmPacket, PACKET_DATA_DISCONTINUITY, PACKET_SILENT,
    PACKET_TIMESTAMP_ERROR,
};
use std::io;

#[derive(Clone, Copy, Debug)]
pub(super) struct Header {
    pub frames: u32,
    pub flags: u32,
    pub device_position: u64,
    pub qpc_100ns: u64,
}

/// Private acquisition protocol. A returned Some represents one acquisition
/// and obligates exactly one release attempt; None and Err acquire nothing.
/// data is called only while a packet is held. It must not return stale bytes.
pub(super) trait Backend {
    fn start(&mut self) -> io::Result<()>;
    fn stop(&mut self) -> io::Result<()>;
    fn next_size(&mut self) -> io::Result<u32>;
    fn acquire(&mut self) -> io::Result<Option<Header>>;
    fn data(&self, len: usize) -> io::Result<&[u8]>;
    fn release(&mut self, frames: u32) -> io::Result<()>;
}

pub(super) struct Started<B: Backend> {
    backend: B,
    format: LoopbackPcmFormat,
    engine_frames: u32,
    running: bool,
    poisoned: bool,
}

impl<B: Backend> Started<B> {
    pub(super) fn start(
        mut backend: B,
        format: LoopbackPcmFormat,
        engine_frames: u32,
    ) -> io::Result<Self> {
        super::validate_buffer_frames(format, engine_frames)?;
        backend.start()?;
        Ok(Self {
            backend,
            format,
            engine_frames,
            running: true,
            poisoned: false,
        })
    }

    pub(super) fn read(&mut self) -> io::Result<Option<CapturedLoopbackPacket>> {
        if self.poisoned || !self.running {
            return Err(io::Error::other(
                "loopback capture session is no longer readable",
            ));
        }
        // Poison before an operation, including an unwind caught by the caller.
        // Any read or release failure is terminal; no ambiguous retry.
        self.poisoned = true;
        let packet = read_one(&mut self.backend, self.format, self.engine_frames)?;
        self.poisoned = false;
        Ok(packet)
    }

    fn stop_once(&mut self) -> io::Result<()> {
        if !self.running {
            return Ok(());
        }
        // Never retry an ambiguous stop operation. Interfaces are still dropped
        // if the native Stop call reports an error.
        self.running = false;
        self.backend.stop()
    }

    pub(super) fn stop(mut self) -> io::Result<()> {
        self.stop_once()
    }
}

impl<B: Backend> Drop for Started<B> {
    fn drop(&mut self) {
        let _ = self.stop_once();
    }
}

struct Acquisition<'a, B: Backend> {
    backend: &'a mut B,
    header: Header,
    released: bool,
}

impl<B: Backend> Acquisition<'_, B> {
    fn release(mut self, frames: u32) -> io::Result<()> {
        // Mark before invoking the backend; even a failed release must not be
        // repeated. A failed explicit release poisons the session.
        self.released = true;
        self.backend.release(frames)
    }

    fn copy_packet(
        &self,
        format: LoopbackPcmFormat,
        engine_frames: u32,
        announced: u32,
    ) -> io::Result<CapturedLoopbackPacket> {
        let h = self.header;
        if h.frames != announced || h.frames > engine_frames {
            return Err(invalid(
                "acquired frame count differs from the bounded announced packet",
            ));
        }
        // Validate flags before accessing the native data pointer. Silent
        // packets never ask the backend for bytes, even if a pointer exists.
        if h.flags & !(PACKET_SILENT | PACKET_DATA_DISCONTINUITY | PACKET_TIMESTAMP_ERROR) != 0 {
            return Err(invalid("unknown native capture packet flags"));
        }
        let len = format.packet_byte_len(h.frames)?;
        let data = if h.flags & PACKET_SILENT != 0 {
            None
        } else {
            Some(self.backend.data(len)?)
        };
        let pcm =
            LoopbackPcmPacket::from_buffer(format, h.frames, h.flags, data)?.try_into_owned()?;
        let position = if pcm.has_timestamp_error() {
            None
        } else {
            Some(LoopbackPacketPosition {
                device_frames: h.device_position,
                qpc_100ns: h.qpc_100ns,
            })
        };
        Ok(CapturedLoopbackPacket {
            format,
            pcm,
            position,
        })
    }
}

impl<B: Backend> Drop for Acquisition<'_, B> {
    fn drop(&mut self) {
        if !self.released {
            self.released = true;
            // On unwind, no packet was delivered. Release zero frames to
            // relinquish the obtained buffer, then the poisoned session stops.
            let _ = self.backend.release(0);
        }
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn read_one<B: Backend>(
    backend: &mut B,
    format: LoopbackPcmFormat,
    engine_frames: u32,
) -> io::Result<Option<CapturedLoopbackPacket>> {
    let announced = backend.next_size()?;
    if announced == 0 {
        return Ok(None);
    }
    if announced > engine_frames {
        return Err(invalid("announced WASAPI packet exceeds engine buffer"));
    }
    format.packet_byte_len(announced)?;
    let Some(header) = backend.acquire()? else {
        // The native API may report an empty acquisition even after a positive
        // size probe. Nothing was acquired; no ReleaseBuffer call is allowed.
        return Ok(None);
    };
    let guard = Acquisition {
        backend,
        header,
        released: false,
    };
    let packet = guard.copy_packet(format, engine_frames, announced);
    // Consume the entire packet only when copying succeeds. On rejection,
    // release zero frames and stop rather than repeatedly retrying it.
    let released = guard.release(if packet.is_ok() { header.frames } else { 0 });
    match (packet, released) {
        (Ok(packet), Ok(())) => Ok(Some(packet)),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
        (Err(error), Err(release)) => Err(io::Error::other(format!(
            "capture packet rejected: {error}; ReleaseBuffer also failed: {release}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[derive(Clone, Copy, Default)]
    struct Fail {
        start: bool,
        probe: bool,
        acquire: bool,
        release: bool,
        stop: bool,
        data_panic: bool,
    }

    struct Mock {
        trace: Rc<RefCell<Vec<String>>>,
        announced: u32,
        packet: Option<Header>,
        bytes: Vec<u8>,
        fail: Fail,
    }

    impl Mock {
        fn log(&self, action: impl Into<String>) {
            self.trace.borrow_mut().push(action.into());
        }
    }

    fn failure(enabled: bool) -> io::Result<()> {
        if enabled {
            Err(io::Error::other("injected backend failure"))
        } else {
            Ok(())
        }
    }

    impl Backend for Mock {
        fn start(&mut self) -> io::Result<()> {
            self.log("start");
            failure(self.fail.start)
        }
        fn stop(&mut self) -> io::Result<()> {
            self.log("stop");
            failure(self.fail.stop)
        }
        fn next_size(&mut self) -> io::Result<u32> {
            self.log("next");
            failure(self.fail.probe)?;
            Ok(self.announced)
        }
        fn acquire(&mut self) -> io::Result<Option<Header>> {
            self.log("acquire");
            failure(self.fail.acquire)?;
            Ok(self.packet)
        }
        fn data(&self, _len: usize) -> io::Result<&[u8]> {
            self.log("data");
            assert!(!self.fail.data_panic, "injected panic");
            Ok(&self.bytes)
        }
        fn release(&mut self, frames: u32) -> io::Result<()> {
            self.log(format!("release:{frames}"));
            failure(self.fail.release)
        }
    }

    fn format() -> LoopbackPcmFormat {
        LoopbackPcmFormat::parse_wave_format(&[
            1, 0, 2, 0, 128, 187, 0, 0, 0, 238, 2, 0, 4, 0, 16, 0, 0, 0,
        ])
        .unwrap()
    }

    fn mock() -> (Mock, Rc<RefCell<Vec<String>>>) {
        let trace = Rc::new(RefCell::new(Vec::new()));
        (
            Mock {
                trace: trace.clone(),
                announced: 2,
                packet: Some(Header {
                    frames: 2,
                    flags: 0,
                    device_position: 42,
                    qpc_100ns: 1234,
                }),
                bytes: vec![1, 2, 3, 4, 5, 6, 7, 8],
                fail: Fail::default(),
            },
            trace,
        )
    }

    fn assert_trace(trace: &Rc<RefCell<Vec<String>>>, expected: &[&str]) {
        assert_eq!(trace.borrow().as_slice(), expected);
    }

    #[test]
    fn s2b_capture_start_read_stop_and_owned_packet_outlives_backend() {
        let (backend, trace) = mock();
        let mut session = Started::start(backend, format(), 4).unwrap();
        let packet = session.read().unwrap().unwrap();
        session.stop().unwrap();
        assert_eq!(packet.pcm().bytes(), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(packet.pcm().frames(), 2);
        assert_eq!(
            packet.position(),
            Some(LoopbackPacketPosition {
                device_frames: 42,
                qpc_100ns: 1234
            })
        );
        assert_trace(
            &trace,
            &["start", "next", "acquire", "data", "release:2", "stop"],
        );
    }

    #[test]
    fn s2b_capture_silence_preserves_flags_and_invalid_timestamp_never_reads_data() {
        let (mut backend, trace) = mock();
        backend.packet.as_mut().unwrap().flags =
            PACKET_SILENT | PACKET_TIMESTAMP_ERROR | PACKET_DATA_DISCONTINUITY;
        backend.fail.data_panic = true;
        let mut session = Started::start(backend, format(), 4).unwrap();
        let packet = session.read().unwrap().unwrap();
        assert_eq!(packet.pcm().bytes(), [0; 8]);
        assert!(packet.pcm().is_silent());
        assert!(packet.pcm().has_timestamp_error());
        assert!(packet.pcm().has_discontinuity());
        assert_eq!(packet.position(), None);
        drop(session);
        assert_trace(&trace, &["start", "next", "acquire", "release:2", "stop"]);
    }

    #[test]
    fn s2b_capture_empty_and_probe_or_acquire_failures_never_release() {
        for scenario in 0..4 {
            let (mut backend, trace) = mock();
            match scenario {
                0 => backend.announced = 0,
                1 => backend.packet = None,
                2 => backend.fail.probe = true,
                _ => backend.fail.acquire = true,
            }
            let mut session = Started::start(backend, format(), 4).unwrap();
            let result = session.read();
            if scenario < 2 {
                assert!(result.unwrap().is_none());
            } else {
                assert!(result.is_err());
                assert!(session.read().is_err());
            }
            drop(session);
            let expected: &[&str] = if scenario == 0 || scenario == 2 {
                &["start", "next", "stop"]
            } else {
                &["start", "next", "acquire", "stop"]
            };
            assert_trace(&trace, expected);
        }
    }

    #[test]
    fn s2b_capture_malformed_acquisitions_release_zero_and_poison() {
        for scenario in 0..5 {
            let (mut backend, trace) = mock();
            match scenario {
                0 => backend.announced = 5,
                1 => backend.packet.as_mut().unwrap().frames = 3,
                2 => backend.packet.as_mut().unwrap().frames = 5,
                3 => backend.packet.as_mut().unwrap().flags = 0x80,
                _ => backend.bytes.truncate(1),
            }
            let mut session = Started::start(backend, format(), 4).unwrap();
            assert_eq!(
                session.read().unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            assert!(session.read().is_err());
            session.stop().unwrap();
            let expected: &[&str] = match scenario {
                0 => &["start", "next", "stop"],
                4 => &["start", "next", "acquire", "data", "release:0", "stop"],
                _ => &["start", "next", "acquire", "release:0", "stop"],
            };
            assert_trace(&trace, expected);
        }
    }

    #[test]
    fn s2b_capture_release_stop_and_start_failures_do_not_retry() {
        let (mut backend, trace) = mock();
        backend.fail.start = true;
        assert!(Started::start(backend, format(), 4).is_err());
        assert_trace(&trace, &["start"]);

        let (mut backend, trace) = mock();
        backend.fail.release = true;
        backend.fail.stop = true;
        let mut session = Started::start(backend, format(), 4).unwrap();
        assert!(session.read().is_err());
        assert!(session.read().is_err());
        assert!(session.stop().is_err());
        assert_trace(
            &trace,
            &["start", "next", "acquire", "data", "release:2", "stop"],
        );

        let (mut backend, trace) = mock();
        backend.packet.as_mut().unwrap().flags = 0x80;
        backend.fail.release = true;
        let mut session = Started::start(backend, format(), 4).unwrap();
        let error = session.read().unwrap_err().to_string();
        assert!(error.contains("ReleaseBuffer also failed"));
        drop(session);
        assert_trace(&trace, &["start", "next", "acquire", "release:0", "stop"]);
    }

    #[test]
    fn s2b_capture_unwind_releases_zero_and_drop_stops_once() {
        let (mut backend, trace) = mock();
        backend.fail.data_panic = true;
        let mut session = Started::start(backend, format(), 4).unwrap();
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session.read())).is_err());
        assert!(session.read().is_err());
        drop(session);
        assert_trace(
            &trace,
            &["start", "next", "acquire", "data", "release:0", "stop"],
        );
    }
}
