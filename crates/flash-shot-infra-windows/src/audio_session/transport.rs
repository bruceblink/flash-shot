//! Bounded single-producer/single-consumer owned PCM transport.
//!
//! The capture thread never waits for queue capacity and never transfers a
//! borrowed native buffer. The consumer waits with a deadline and can be
//! woken by finish, abort, or cancellation. No OS pipe or FFmpeg is opened here.

use super::CapturedLoopbackPacket;
use crate::audio_pcm::LoopbackPcmFormat;
use std::{
    collections::VecDeque,
    fmt, io,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// Hard guardrails for this initial transport (independent of caller limits).
pub const MAX_QUEUED_PACKETS: usize = 256;
pub const MAX_QUEUED_SECONDS: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PcmAbortReason {
    Cancelled,
    ProducerDropped,
    ConsumerDropped,
    SynchronizationPoisoned,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PcmSendFailure {
    Full,
    PacketTooLarge,
    FormatMismatch,
    InvalidPacket,
    Finished,
    Aborted(PcmAbortReason),
}

/// Failed enqueue retains ownership of the original packet. Full is retryable
/// after downstream progress; no other failure may be retried on this queue
/// without changing the invalid packet or replacing the terminated transport.
pub struct PcmSendError {
    reason: PcmSendFailure,
    packet: CapturedLoopbackPacket,
}

impl PcmSendError {
    pub fn reason(&self) -> PcmSendFailure {
        self.reason
    }

    pub fn into_packet(self) -> CapturedLoopbackPacket {
        self.packet
    }
}

impl fmt::Debug for PcmSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never log PCM payload bytes through an enqueue error.
        f.debug_struct("PcmSendError")
            .field("reason", &self.reason)
            .field("frames", &self.packet.pcm().frames())
            .finish()
    }
}

impl fmt::Display for PcmSendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PCM enqueue failed: {:?}", self.reason)
    }
}

impl std::error::Error for PcmSendError {}

pub enum PcmReceive {
    Packet(CapturedLoopbackPacket),
    Timeout,
    Finished,
    Aborted(PcmAbortReason),
}

/// Queue contents only, excluding the one packet each producer/consumer may
/// own outside the queue, allocator overhead, and native engine buffers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PcmQueueUsage {
    pub packets: usize,
    pub frames: u32,
    pub payload_bytes: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Status {
    Open,
    Finished,
    Aborted(PcmAbortReason),
}

struct State {
    queue: VecDeque<CapturedLoopbackPacket>,
    frames: u32,
    status: Status,
}

impl State {
    fn abort(&mut self, reason: PcmAbortReason) -> bool {
        if matches!(self.status, Status::Aborted(_))
            || (self.status == Status::Finished && self.queue.is_empty())
        {
            return false;
        }
        self.status = Status::Aborted(reason);
        self.queue.clear();
        self.frames = 0;
        true
    }

    fn poison(&mut self) {
        // A poisoned mutex never permits further reading/writing, even if the
        // old state happened to record graceful completion.
        if !matches!(self.status, Status::Aborted(_)) {
            self.status = Status::Aborted(PcmAbortReason::SynchronizationPoisoned);
        }
        self.queue.clear();
        self.frames = 0;
    }
}

struct Shared {
    format: LoopbackPcmFormat,
    max_packets: usize,
    max_frames: u32,
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        match self.state.lock() {
            Ok(state) => state,
            Err(error) => {
                let mut state = error.into_inner();
                state.poison();
                self.changed.notify_all();
                state
            }
        }
    }

    fn abort(&self, reason: PcmAbortReason) -> bool {
        let changed = self.lock().abort(reason);
        if changed {
            self.changed.notify_all();
        }
        changed
    }
}

/// Non-cloneable producer. Drop without explicit finish aborts the stream.
pub struct PcmTransportSender {
    shared: Arc<Shared>,
}

/// Non-cloneable consumer. Drop before drain aborts the stream.
pub struct PcmTransportReceiver {
    shared: Arc<Shared>,
}

/// Cloneable external cancellation handle, safe to use from another thread.
#[derive(Clone)]
pub struct PcmTransportCancel {
    shared: Arc<Shared>,
}

/// A single producer and consumer with independently bounded packet count
/// and cumulative sample frames. Format equality includes rate, encoding,
/// channels and alignment. Payload bound is max_frames * block_align.
pub fn bounded_pcm_transport(
    format: LoopbackPcmFormat,
    max_packets: usize,
    max_frames: u32,
) -> io::Result<(PcmTransportSender, PcmTransportReceiver, PcmTransportCancel)> {
    if max_packets == 0
        || max_packets > MAX_QUEUED_PACKETS
        || max_frames == 0
        || max_frames > format.sample_rate() * MAX_QUEUED_SECONDS
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "PCM transport limits are outside the supported bounds",
        ));
    }
    // Reserve the queue slots once, before a capture thread begins sending.
    let mut queue = VecDeque::new();
    queue
        .try_reserve_exact(max_packets)
        .map_err(io::Error::other)?;
    let shared = Arc::new(Shared {
        format,
        max_packets,
        max_frames,
        state: Mutex::new(State {
            queue,
            frames: 0,
            status: Status::Open,
        }),
        changed: Condvar::new(),
    });
    Ok((
        PcmTransportSender {
            shared: shared.clone(),
        },
        PcmTransportReceiver {
            shared: shared.clone(),
        },
        PcmTransportCancel { shared },
    ))
}

impl PcmTransportSender {
    pub fn format(&self) -> LoopbackPcmFormat {
        self.shared.format
    }

    /// Observe closure without acquiring a new packet (including empty-device polls).
    pub fn check_open(&self) -> Result<(), PcmSendFailure> {
        match self.shared.lock().status {
            Status::Open => Ok(()),
            Status::Finished => Err(PcmSendFailure::Finished),
            Status::Aborted(reason) => Err(PcmSendFailure::Aborted(reason)),
        }
    }

    pub fn usage(&self) -> PcmQueueUsage {
        let state = self.shared.lock();
        PcmQueueUsage {
            packets: state.queue.len(),
            frames: state.frames,
            payload_bytes: state.frames as usize * usize::from(self.format().block_align()),
        }
    }

    /// Enqueue without waiting for capacity (a short mutex section is used).
    /// A failed enqueue returns the exact packet, never drops/overwrites it.
    pub fn try_send(&mut self, packet: CapturedLoopbackPacket) -> Result<(), PcmSendError> {
        let mut state = self.shared.lock();
        let frames = packet.pcm().frames();
        let failure = match state.status {
            Status::Finished => Some(PcmSendFailure::Finished),
            Status::Aborted(reason) => Some(PcmSendFailure::Aborted(reason)),
            Status::Open if packet.format() != self.shared.format => {
                Some(PcmSendFailure::FormatMismatch)
            }
            Status::Open
                if self.shared.format.packet_byte_len(frames).ok()
                    != Some(packet.pcm().bytes().len()) =>
            {
                Some(PcmSendFailure::InvalidPacket)
            }
            Status::Open if frames > self.shared.max_frames => Some(PcmSendFailure::PacketTooLarge),
            Status::Open
                if state.queue.len() >= self.shared.max_packets
                    || frames > self.shared.max_frames - state.frames =>
            {
                Some(PcmSendFailure::Full)
            }
            Status::Open => None,
        };
        if let Some(reason) = failure {
            return Err(PcmSendError { reason, packet });
        }
        state.queue.push_back(packet);
        state.frames += frames;
        drop(state);
        self.shared.changed.notify_one();
        Ok(())
    }

    /// Normal terminal producer close. Already queued packets remain available
    /// in FIFO order. Consume the sender so it cannot accept more samples.
    pub fn finish(self) -> Result<(), PcmAbortReason> {
        let mut state = self.shared.lock();
        match state.status {
            Status::Aborted(reason) => return Err(reason),
            Status::Open => state.status = Status::Finished,
            Status::Finished => {}
        }
        drop(state);
        self.shared.changed.notify_all();
        Ok(())
    }
}

impl Drop for PcmTransportSender {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        let changed = state.status == Status::Open && state.abort(PcmAbortReason::ProducerDropped);
        drop(state);
        if changed {
            self.shared.changed.notify_all();
        }
    }
}

impl PcmTransportReceiver {
    pub fn format(&self) -> LoopbackPcmFormat {
        self.shared.format
    }

    /// Wait for one packet, completion, cancellation, or the caller's deadline.
    /// A zero timeout performs a poll. The native capture thread never waits
    /// here; the downstream worker owns this endpoint.
    pub fn recv_timeout(&mut self, timeout: Duration) -> PcmReceive {
        let started = Instant::now();
        let mut state = self.shared.lock();
        loop {
            if let Status::Aborted(reason) = state.status {
                return PcmReceive::Aborted(reason);
            }
            if let Some(packet) = state.queue.pop_front() {
                state.frames -= packet.pcm().frames();
                return PcmReceive::Packet(packet);
            }
            if state.status == Status::Finished {
                return PcmReceive::Finished;
            }
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return PcmReceive::Timeout;
            }
            // Bound each native wait; the monotonic elapsed time keeps the
            // overall caller deadline even after spurious wakeups.
            state = match self
                .shared
                .changed
                .wait_timeout(state, remaining.min(Duration::from_secs(60)))
            {
                Ok((state, _)) => state,
                Err(error) => {
                    let (mut state, _) = error.into_inner();
                    state.poison();
                    self.shared.changed.notify_all();
                    state
                }
            };
        }
    }
}

impl Drop for PcmTransportReceiver {
    fn drop(&mut self) {
        self.shared.abort(PcmAbortReason::ConsumerDropped);
    }
}

impl PcmTransportCancel {
    /// Discard queued data and wake a waiting consumer. First abort reason
    /// wins; a completely drained graceful stream cannot be cancelled.
    pub fn cancel(&self) -> bool {
        self.shared.abort(PcmAbortReason::Cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audio_pcm::{
            LoopbackPcmPacket, PACKET_DATA_DISCONTINUITY, PACKET_SILENT, PACKET_TIMESTAMP_ERROR,
        },
        audio_session::LoopbackPacketPosition,
    };

    fn format(rate: u32) -> LoopbackPcmFormat {
        let mut bytes = [1, 0, 2, 0, 128, 187, 0, 0, 0, 238, 2, 0, 4, 0, 16, 0, 0, 0];
        bytes[4..8].copy_from_slice(&rate.to_le_bytes());
        bytes[8..12].copy_from_slice(&(rate * 4).to_le_bytes());
        LoopbackPcmFormat::parse_wave_format(&bytes).unwrap()
    }

    fn packet(
        format: LoopbackPcmFormat,
        frames: u32,
        flags: u32,
        value: u8,
    ) -> CapturedLoopbackPacket {
        let bytes = vec![value; format.packet_byte_len(frames).unwrap()];
        let data = (flags & PACKET_SILENT == 0).then_some(bytes.as_slice());
        let pcm = LoopbackPcmPacket::from_buffer(format, frames, flags, data)
            .unwrap()
            .try_into_owned()
            .unwrap();
        let position = (!pcm.has_timestamp_error()).then_some(LoopbackPacketPosition {
            device_frames: u64::from(value),
            qpc_100ns: u64::from(value) * 1_000,
        });
        CapturedLoopbackPacket {
            format,
            pcm,
            position,
        }
    }

    fn take(rx: &mut PcmTransportReceiver) -> CapturedLoopbackPacket {
        match rx.recv_timeout(Duration::ZERO) {
            PcmReceive::Packet(packet) => packet,
            _ => panic!("expected packet"),
        }
    }

    #[test]
    fn s2b_pcm_transport_limits_and_format_are_exact() {
        let f = format(48_000);
        for (packets, frames) in [
            (0, 1),
            (MAX_QUEUED_PACKETS + 1, 1),
            (1, 0),
            (1, 96_001),
            (usize::MAX, u32::MAX),
        ] {
            assert!(bounded_pcm_transport(f, packets, frames).is_err());
        }
        assert!(bounded_pcm_transport(f, MAX_QUEUED_PACKETS, 96_000).is_ok());
        let (mut tx, mut rx, _) = bounded_pcm_transport(f, 2, 4).unwrap();
        assert_eq!(tx.format(), f);
        assert_eq!(rx.format(), f);
        // Same channels and block alignment, different sample rate.
        let e = tx.try_send(packet(format(44_100), 2, 0, 7)).unwrap_err();
        assert_eq!(e.reason(), PcmSendFailure::FormatMismatch);
        assert_eq!(e.into_packet().format(), format(44_100));
        let e = tx.try_send(packet(f, 5, 0, 8)).unwrap_err();
        assert_eq!(e.reason(), PcmSendFailure::PacketTooLarge);
        assert_eq!(e.into_packet().pcm().frames(), 5);
        // A malformed internal packet is refused, even though the public
        // capture contract cannot construct it.
        let mono = LoopbackPcmFormat::parse_wave_format(&[
            1, 0, 1, 0, 128, 187, 0, 0, 0, 119, 1, 0, 2, 0, 16, 0, 0, 0,
        ])
        .unwrap();
        let mut mismatch = packet(f, 1, 0, 9);
        mismatch.pcm = LoopbackPcmPacket::from_buffer(mono, 1, 0, Some(&[0; 2]))
            .unwrap()
            .try_into_owned()
            .unwrap();
        let e = tx.try_send(mismatch).unwrap_err();
        assert_eq!(e.reason(), PcmSendFailure::InvalidPacket);
        assert_eq!(e.into_packet().pcm().bytes(), [0; 2]);
        assert!(matches!(
            rx.recv_timeout(Duration::ZERO),
            PcmReceive::Timeout
        ));
        assert_eq!(
            tx.usage(),
            PcmQueueUsage {
                packets: 0,
                frames: 0,
                payload_bytes: 0
            }
        );
    }

    #[test]
    fn s2b_pcm_transport_fifo_backpressure_preserves_rejected_packet() {
        let f = format(48_000);
        let (mut tx, mut rx, _) = bounded_pcm_transport(f, 3, 4).unwrap();
        tx.try_send(packet(f, 3, 0, 1)).unwrap();
        let e = tx.try_send(packet(f, 2, 0, 2)).unwrap_err();
        assert_eq!(e.reason(), PcmSendFailure::Full);
        assert_eq!(
            tx.usage(),
            PcmQueueUsage {
                packets: 1,
                frames: 3,
                payload_bytes: 12
            }
        );
        assert_eq!(take(&mut rx).pcm().bytes(), [1; 12]);
        tx.try_send(e.into_packet()).unwrap();
        tx.try_send(packet(f, 1, 0, 3)).unwrap();
        tx.try_send(packet(
            f,
            1,
            PACKET_SILENT | PACKET_DATA_DISCONTINUITY | PACKET_TIMESTAMP_ERROR,
            4,
        ))
        .unwrap();
        assert_eq!(
            tx.usage(),
            PcmQueueUsage {
                packets: 3,
                frames: 4,
                payload_bytes: 16
            }
        );
        let e = tx.try_send(packet(f, 1, 0, 5)).unwrap_err();
        assert_eq!(e.reason(), PcmSendFailure::Full);
        let first = take(&mut rx);
        assert_eq!(first.pcm().bytes(), [2; 8]);
        assert_eq!(first.position().unwrap().device_frames, 2);
        tx.try_send(e.into_packet()).unwrap();
        assert_eq!(take(&mut rx).pcm().bytes(), [3; 4]);
        let silent = take(&mut rx);
        assert_eq!(silent.pcm().bytes(), [0; 4]);
        assert!(
            silent.pcm().is_silent()
                && silent.pcm().has_discontinuity()
                && silent.pcm().has_timestamp_error()
        );
        assert_eq!(silent.position(), None);
        assert_eq!(take(&mut rx).pcm().bytes(), [5; 4]);
        assert!(matches!(
            rx.recv_timeout(Duration::ZERO),
            PcmReceive::Timeout
        ));

        let (mut tx, mut rx, _) = bounded_pcm_transport(f, 1, 100).unwrap();
        tx.try_send(packet(f, 1, 0, 1)).unwrap();
        assert_eq!(
            tx.try_send(packet(f, 1, 0, 2)).unwrap_err().reason(),
            PcmSendFailure::Full
        );
        assert_eq!(take(&mut rx).pcm().bytes(), [1; 4]);
    }

    #[test]
    fn s2b_pcm_transport_finish_drains_and_cancel_after_drain_is_noop() {
        let f = format(48_000);
        let (mut tx, mut rx, cancel) = bounded_pcm_transport(f, 2, 8).unwrap();
        tx.try_send(packet(f, 1, 0, 3)).unwrap();
        tx.try_send(packet(f, 2, 0, 6)).unwrap();
        tx.finish().unwrap();
        assert_eq!(take(&mut rx).pcm().bytes(), [3; 4]);
        assert_eq!(take(&mut rx).pcm().bytes(), [6; 8]);
        assert!(matches!(
            rx.recv_timeout(Duration::ZERO),
            PcmReceive::Finished
        ));
        assert!(!cancel.cancel());
        assert!(matches!(
            rx.recv_timeout(Duration::ZERO),
            PcmReceive::Finished
        ));
    }

    #[test]
    fn s2b_pcm_transport_cancel_discards_and_wakes_receiver() {
        let f = format(48_000);
        let (mut tx, mut rx, cancel) = bounded_pcm_transport(f, 2, 8).unwrap();
        tx.try_send(packet(f, 1, 0, 3)).unwrap();
        assert!(cancel.cancel());
        assert!(!cancel.cancel());
        assert_eq!(tx.usage().packets, 0);
        assert_eq!(tx.usage().frames, 0);
        assert!(matches!(
            rx.recv_timeout(Duration::ZERO),
            PcmReceive::Aborted(PcmAbortReason::Cancelled)
        ));
        let e = tx.try_send(packet(f, 2, 0, 9)).unwrap_err();
        assert_eq!(
            e.reason(),
            PcmSendFailure::Aborted(PcmAbortReason::Cancelled)
        );
        assert_eq!(e.into_packet().pcm().bytes(), [9; 8]);
        assert_eq!(tx.finish(), Err(PcmAbortReason::Cancelled));

        let (_tx, mut rx, cancel) = bounded_pcm_transport(f, 2, 8).unwrap();
        let (ready, wait) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            ready.send(()).unwrap();
            matches!(
                rx.recv_timeout(Duration::from_secs(3)),
                PcmReceive::Aborted(PcmAbortReason::Cancelled)
            )
        });
        wait.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(cancel.cancel());
        assert!(worker.join().unwrap());

        let (mut tx, mut rx, cancel) = bounded_pcm_transport(f, 2, 8).unwrap();
        tx.try_send(packet(f, 1, 0, 3)).unwrap();
        tx.finish().unwrap();
        assert!(cancel.cancel()); // cancel during drain, not after it.
        assert!(matches!(
            rx.recv_timeout(Duration::ZERO),
            PcmReceive::Aborted(PcmAbortReason::Cancelled)
        ));
    }

    #[test]
    fn s2b_pcm_transport_endpoint_drop_is_terminal_not_graceful() {
        let f = format(48_000);
        let (mut tx, mut rx, cancel) = bounded_pcm_transport(f, 2, 8).unwrap();
        tx.try_send(packet(f, 1, 0, 3)).unwrap();
        drop(tx);
        assert!(matches!(
            rx.recv_timeout(Duration::ZERO),
            PcmReceive::Aborted(PcmAbortReason::ProducerDropped)
        ));
        assert!(!cancel.cancel());

        let (mut tx, rx, cancel) = bounded_pcm_transport(f, 2, 8).unwrap();
        tx.try_send(packet(f, 1, 0, 3)).unwrap();
        drop(rx);
        assert_eq!(tx.usage().payload_bytes, 0);
        assert_eq!(
            tx.try_send(packet(f, 1, 0, 4)).unwrap_err().reason(),
            PcmSendFailure::Aborted(PcmAbortReason::ConsumerDropped)
        );
        assert!(!cancel.cancel());
    }

    #[test]
    fn s2b_pcm_transport_cross_thread_transfer_finish_and_timeout() {
        let f = format(48_000);
        let (mut tx, mut rx, _) = bounded_pcm_transport(f, 4, 20).unwrap();
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(1)),
            PcmReceive::Timeout
        ));
        let producer = std::thread::spawn(move || {
            for value in 1..=4 {
                tx.try_send(packet(f, u32::from(value), 0, value)).unwrap();
            }
            tx.finish().unwrap();
        });
        for value in 1..=4 {
            let PcmReceive::Packet(packet) = rx.recv_timeout(Duration::from_secs(3)) else {
                panic!("expected queued packet")
            };
            assert_eq!(packet.pcm().frames(), u32::from(value));
            assert!(packet.pcm().bytes().iter().all(|&byte| byte == value));
        }
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(3)),
            PcmReceive::Finished
        ));
        producer.join().unwrap();
    }

    #[test]
    fn s2b_pcm_transport_repeated_backpressure_preserves_every_sequence() {
        const N: u64 = 600;
        let f = format(48_000);
        let (mut tx, mut rx, _) = bounded_pcm_transport(f, 3, 5).unwrap();
        let (ready, wait) = std::sync::mpsc::channel();
        let producer = std::thread::spawn(move || {
            let mut signaled = false;
            let mut full_count = 0;
            for seq in 0..N {
                let mut p = packet(f, 1, 0, (seq % 251) as u8);
                p.position.as_mut().unwrap().device_frames = seq;
                let started = Instant::now();
                loop {
                    match tx.try_send(p) {
                        Ok(()) => break,
                        Err(e) => {
                            assert_eq!(e.reason(), PcmSendFailure::Full);
                            full_count += 1;
                            if !signaled {
                                ready.send(()).unwrap();
                                signaled = true;
                            }
                            p = e.into_packet();
                            assert!(
                                started.elapsed() < Duration::from_secs(5),
                                "consumer did not progress"
                            );
                            std::thread::yield_now();
                        }
                    }
                }
                let used = tx.usage();
                assert!(used.packets <= 3 && used.frames <= 5 && used.payload_bytes <= 20);
            }
            tx.finish().unwrap();
            full_count
        });
        // Force the first full result before allowing the consumer to drain.
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        for seq in 0..N {
            let PcmReceive::Packet(packet) = rx.recv_timeout(Duration::from_secs(5)) else {
                panic!("sequence missing");
            };
            assert_eq!(packet.position().unwrap().device_frames, seq);
            assert_eq!(packet.pcm().bytes(), [(seq % 251) as u8; 4]);
        }
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)),
            PcmReceive::Finished
        ));
        assert!(producer.join().unwrap() > 0);
    }

    #[test]
    fn s2b_pcm_transport_mutex_poison_fails_closed() {
        let f = format(48_000);
        let (mut tx, mut rx, _) = bounded_pcm_transport(f, 2, 8).unwrap();
        tx.try_send(packet(f, 1, 0, 3)).unwrap();
        let shared = tx.shared.clone();
        let worker = std::thread::spawn(move || {
            let _guard = shared.state.lock().unwrap();
            panic!("injected internal synchronization failure");
        });
        assert!(worker.join().is_err());
        assert!(matches!(
            rx.recv_timeout(Duration::ZERO),
            PcmReceive::Aborted(PcmAbortReason::SynchronizationPoisoned)
        ));
        assert_eq!(tx.usage().frames, 0);
        assert_eq!(
            tx.try_send(packet(f, 1, 0, 4)).unwrap_err().reason(),
            PcmSendFailure::Aborted(PcmAbortReason::SynchronizationPoisoned)
        );
    }
}
