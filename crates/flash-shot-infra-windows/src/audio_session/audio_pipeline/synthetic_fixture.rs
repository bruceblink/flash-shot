//! Test-only, paced deterministic PCM source. No COM or endpoint access.
use super::*;
use crate::{
    audio_pcm::LoopbackPcmPacket,
    audio_session::{
        CapturedLoopbackPacket,
        capture_worker::{CaptureWorkerConfig, PreparedSource, RunningSource, spawn_worker},
    },
};

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const FRAMES: u32 = 480;
const PERIOD: Duration = Duration::from_millis(10);
// Bounded to 12 seconds of fixture samples; no unbounded memory allocation.
const MAX_PACKETS: u32 = 1200;

struct Tone {
    format: LoopbackPcmFormat,
    next: Instant,
    packets: u32,
    read_failure: Option<Arc<AtomicBool>>,
    fail_start: bool,
}

impl PreparedSource for Tone {
    type Running = Self;
    fn format(&self) -> LoopbackPcmFormat {
        self.format
    }
    fn engine_frames(&self) -> u32 {
        FRAMES
    }
    fn start(mut self) -> io::Result<Self> {
        if self.fail_start {
            return Err(io::Error::other("synthetic injected PCM start failure"));
        }
        self.next = Instant::now();
        Ok(self)
    }
}

impl RunningSource for Tone {
    fn read_packet(&mut self) -> io::Result<Option<CapturedLoopbackPacket>> {
        if self
            .read_failure
            .as_ref()
            .is_some_and(|trigger| trigger.load(Ordering::Acquire))
        {
            return Err(io::Error::other("synthetic injected PCM read failure"));
        }
        if self.packets == MAX_PACKETS || Instant::now() < self.next {
            return Ok(None);
        }
        // 1 kHz square wave, amplitude 7000, exact integral period at 48 kHz.
        let mut data = [0_u8; FRAMES as usize * 2];
        for (i, sample) in data.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let amplitude: i16 = if i % 48 < 24 { 7000 } else { -7000 };
            sample.copy_from_slice(&amplitude.to_le_bytes());
        }
        self.packets += 1;
        self.next += PERIOD;
        let pcm = LoopbackPcmPacket::from_buffer(self.format, FRAMES, 0, Some(&data))?
            .try_into_owned()?;
        Ok(Some(CapturedLoopbackPacket {
            format: self.format,
            pcm,
            position: None,
        }))
    }
    fn stop(self) -> io::Result<()> {
        Ok(())
    }
}

impl AudioPipeline {
    /// Synthetic media-test only: exercises the actual capture worker, FIFO,
    /// private Windows named pipe, and join, without opening a device.
    #[doc(hidden)]
    pub fn spawn_synthetic_media_fixture() -> io::Result<Self> {
        Self::spawn_synthetic_media_fixture_inner(None, false)
    }

    /// Synthetic-only fault injection; the caller triggers a read error after
    /// it observes actual recording progress. No endpoint is opened.
    #[doc(hidden)]
    pub fn spawn_synthetic_media_fixture_with_read_failure(
        trigger: Arc<AtomicBool>,
    ) -> io::Result<Self> {
        Self::spawn_synthetic_media_fixture_inner(Some(trigger), false)
    }

    /// Fail Start after actual capture preparation; no physical device.
    #[doc(hidden)]
    pub fn spawn_synthetic_media_fixture_with_start_failure() -> io::Result<Self> {
        Self::spawn_synthetic_media_fixture_inner(None, true)
    }

    fn spawn_synthetic_media_fixture_inner(
        read_failure: Option<Arc<AtomicBool>>,
        fail_start: bool,
    ) -> io::Result<Self> {
        let config =
            CaptureWorkerConfig::new(256, 2, Duration::from_secs(10), Duration::from_secs(2))?;
        let format = LoopbackPcmFormat::parse_wave_format(&[
            1, 0, 1, 0, 128, 187, 0, 0, 0, 119, 1, 0, 2, 0, 16, 0, 0, 0,
        ])?;
        spawn_worker(config, move || {
            Ok(Tone {
                format,
                next: Instant::now(),
                packets: 0,
                read_failure,
                fail_start,
            })
        })
        .map(Self::new)
    }
}
