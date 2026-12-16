//! Dedicated capture-thread lifecycle and owned FIFO producer.
//!
//! Device preparation and native start/stop stay on the worker thread.
//! This module does not open FFmpeg or establish an audio/video timeline.
use super::{
    CapturedLoopbackPacket,
    timeline::{PcmTimelineEvidence, TimelineTracker},
    transport::{
        MAX_QUEUED_PACKETS, MAX_QUEUED_SECONDS, PcmSendFailure, PcmTransportCancel,
        PcmTransportReceiver, PcmTransportSender, bounded_pcm_transport,
    },
};
use crate::audio_pcm::LoopbackPcmFormat;
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const WAITING: u8 = 0;
const START: u8 = 1;
const STOP: u8 = 2;
const CANCEL: u8 = 3;
const TERMINAL: u8 = 4;
const POLL: Duration = Duration::from_millis(5);
const MAX_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
pub struct CaptureWorkerConfig {
    queue_packets: usize,
    queue_seconds: u32,
    start_deadline: Duration,
    backpressure_deadline: Duration,
}

impl CaptureWorkerConfig {
    pub fn new(
        queue_packets: usize,
        queue_seconds: u32,
        start_deadline: Duration,
        backpressure_deadline: Duration,
    ) -> io::Result<Self> {
        if !(1..=MAX_QUEUED_PACKETS).contains(&queue_packets)
            || !(1..=MAX_QUEUED_SECONDS).contains(&queue_seconds)
            || start_deadline.is_zero()
            || start_deadline > MAX_WAIT
            || backpressure_deadline.is_zero()
            || backpressure_deadline > Duration::from_secs(2)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "capture worker limits outside supported bounds",
            ));
        }
        Ok(Self {
            queue_packets,
            queue_seconds,
            start_deadline,
            backpressure_deadline,
        })
    }
}

/// Prepared metadata and the sole PCM FIFO consumer. No capture has started
/// when this receipt is produced. The caller must explicitly request start.
pub struct PreparedCapture {
    pub format: LoopbackPcmFormat,
    pub engine_frames: u32,
    pub receiver: PcmTransportReceiver,
}

struct Ready {
    capture: PreparedCapture,
    cancel: PcmTransportCancel,
}

/// Normal stop receipt, counting only packets accepted by the FIFO. This does
/// not prove downstream processing, synchronized time, or native tail drain.
/// Timeline evidence is observational and includes missing/invalid positions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CaptureReceipt {
    pub packets: u64,
    pub frames: u64,
    pub bytes: u64,
    pub timeline: PcmTimelineEvidence,
}

#[must_use = "retain the capture worker until its join receipt is confirmed"]
pub struct CaptureWorker {
    state: Arc<AtomicU8>,
    ready: Receiver<Ready>,
    started: Receiver<()>,
    queue_cancel: Option<PcmTransportCancel>,
    prepared_taken: bool,
    started_taken: bool,
    worker: Option<JoinHandle<io::Result<CaptureReceipt>>>,
}

fn interrupted(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, message)
}

fn wait_bound(timeout: Duration) -> io::Result<()> {
    if timeout > MAX_WAIT {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "capture worker wait exceeds 30 seconds",
        ))
    } else {
        Ok(())
    }
}

fn receive<T>(channel: &Receiver<T>, timeout: Duration, message: &'static str) -> io::Result<T> {
    wait_bound(timeout)?;
    channel.recv_timeout(timeout).map_err(|e| match e {
        mpsc::RecvTimeoutError::Timeout => io::Error::new(io::ErrorKind::TimedOut, message),
        mpsc::RecvTimeoutError::Disconnected => io::Error::new(
            io::ErrorKind::BrokenPipe,
            "capture worker ended; join for the terminal result",
        ),
    })
}

impl CaptureWorker {
    /// A timeout does not destroy the worker or consume a later ready receipt.
    pub fn wait_prepared(&mut self, timeout: Duration) -> io::Result<PreparedCapture> {
        if self.prepared_taken {
            return Err(io::Error::other(
                "capture preparation receipt already consumed",
            ));
        }
        let ready = receive(
            &self.ready,
            timeout,
            "capture preparation deadline expired; worker not joined",
        )?;
        if self.state.load(Ordering::Acquire) != WAITING {
            return Err(interrupted("capture preparation is no longer startable"));
        }
        self.prepared_taken = true;
        self.queue_cancel = Some(ready.cancel);
        Ok(ready.capture)
    }

    /// Request native Start once, only after consuming prepared metadata.
    /// This is NOT confirmation of a successful native Start call.
    pub fn request_start(&self) -> io::Result<()> {
        if !self.prepared_taken {
            return Err(io::Error::other(
                "capture requires preparation receipt before start",
            ));
        }
        self.state
            .compare_exchange(WAITING, START, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| io::Error::other("capture worker cannot start in its current state"))
    }

    /// Confirms that the source's Start returned successfully.
    pub fn wait_started(&mut self, timeout: Duration) -> io::Result<()> {
        if !self.prepared_taken
            || self.started_taken
            || self.state.load(Ordering::Acquire) == WAITING
        {
            return Err(io::Error::other(
                "capture start receipt is unavailable or consumed",
            ));
        }
        receive(
            &self.started,
            timeout,
            "capture start deadline expired; worker not joined",
        )?;
        self.started_taken = true;
        Ok(())
    }

    /// Normal stop after the start request. No new reads after observing Stop;
    /// an already acquired packet may still be delivered within its deadline.
    pub fn request_stop(&self) -> bool {
        self.state
            .compare_exchange(START, STOP, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Abort, distinct from normal stop. Once the FIFO receiver was handed
    /// out, wake it immediately even if a native call has not returned.
    pub fn cancel(&self) -> bool {
        let changed = self
            .state
            .try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                if matches!(state, CANCEL | TERMINAL) {
                    None
                } else {
                    Some(CANCEL)
                }
            })
            .is_ok();
        if changed && let Some(cancel) = &self.queue_cancel {
            cancel.cancel();
        }
        changed
    }

    pub(super) fn is_finished(&self) -> bool {
        self.worker.as_ref().is_some_and(JoinHandle::is_finished)
    }

    /// A deadline expires without consuming the JoinHandle. Retain and retry
    /// this method after cancellation. Native COM calls cannot be forcibly
    /// interrupted by the application; only an actual join is a cleanup receipt.
    pub fn join_timeout(&mut self, timeout: Duration) -> io::Result<CaptureReceipt> {
        wait_bound(timeout)?;
        let start = Instant::now();
        loop {
            let worker = self
                .worker
                .as_ref()
                .ok_or_else(|| io::Error::other("capture worker already joined"))?;
            if worker.is_finished() {
                return self
                    .worker
                    .take()
                    .expect("worker exists")
                    .join()
                    .map_err(|_| {
                        io::Error::other("capture worker panicked; normal stop not confirmed")
                    })?;
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "capture worker still running; cleanup not confirmed",
                ));
            }
            thread::sleep(remaining.min(POLL));
        }
    }
}

impl Drop for CaptureWorker {
    fn drop(&mut self) {
        // Never block UI Drop on native COM; callers requiring confirmed
        // cleanup must explicitly join. Dropping an unjoined handle is not
        // a successful cleanup receipt.
        if self.worker.is_some() {
            self.cancel();
        }
    }
}

pub(super) trait PreparedSource {
    type Running: RunningSource;
    fn format(&self) -> LoopbackPcmFormat;
    fn engine_frames(&self) -> u32;
    fn start(self) -> io::Result<Self::Running>;
}

pub(super) trait RunningSource {
    fn read_packet(&mut self) -> io::Result<Option<CapturedLoopbackPacket>>;
    fn stop(self) -> io::Result<()>;
}

#[cfg(windows)]
impl PreparedSource for super::PreparedLoopbackSession {
    type Running = super::RunningLoopbackSession;
    fn format(&self) -> LoopbackPcmFormat {
        self.format()
    }
    fn engine_frames(&self) -> u32 {
        self.buffer_frames()
    }
    fn start(self) -> io::Result<Self::Running> {
        self.start()
    }
}

#[cfg(windows)]
impl RunningSource for super::RunningLoopbackSession {
    fn read_packet(&mut self) -> io::Result<Option<CapturedLoopbackPacket>> {
        self.read_packet()
    }
    fn stop(self) -> io::Result<()> {
        self.stop()
    }
}

/// Launch preparation of the exact authorized render endpoint on its own COM
/// MTA thread. Preparation does not start capture. No FFmpeg is opened.
#[cfg(windows)]
pub fn spawn_loopback_worker(
    endpoint_id: String,
    explicitly_authorized: bool,
    config: CaptureWorkerConfig,
) -> io::Result<CaptureWorker> {
    super::validate_request(&endpoint_id, explicitly_authorized)?;
    spawn_worker(config, move || {
        super::prepare_loopback_session(&endpoint_id, explicitly_authorized)
    })
}

pub(super) fn spawn_worker<P: PreparedSource>(
    config: CaptureWorkerConfig,
    prepare: impl FnOnce() -> io::Result<P> + Send + 'static,
) -> io::Result<CaptureWorker> {
    let state = Arc::new(AtomicU8::new(WAITING));
    let worker_state = state.clone();
    let (ready_tx, ready) = mpsc::sync_channel(1);
    let (started_tx, started) = mpsc::sync_channel(1);
    let worker = thread::Builder::new()
        .name("flash-shot-wasapi-capture".to_owned())
        .spawn(move || {
            struct Terminal(Arc<AtomicU8>);
            impl Drop for Terminal {
                fn drop(&mut self) {
                    self.0.store(TERMINAL, Ordering::Release);
                }
            }
            let _terminal = Terminal(worker_state.clone());
            worker_main(config, prepare, &worker_state, ready_tx, started_tx)
        })?;
    Ok(CaptureWorker {
        state,
        ready,
        started,
        queue_cancel: None,
        prepared_taken: false,
        started_taken: false,
        worker: Some(worker),
    })
}

fn await_start(state: &AtomicU8, deadline: Duration) -> io::Result<()> {
    let start = Instant::now();
    loop {
        let status = state.load(Ordering::Acquire);
        if !matches!(status, START | WAITING) {
            return Err(interrupted("capture cancelled before native start"));
        }
        let remaining = deadline.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "capture preparation expired before explicit start",
            ));
        }
        if status == START {
            return Ok(());
        }
        thread::sleep(remaining.min(POLL));
    }
}

fn worker_main<P: PreparedSource>(
    config: CaptureWorkerConfig,
    prepare: impl FnOnce() -> io::Result<P>,
    state: &AtomicU8,
    ready: SyncSender<Ready>,
    started: SyncSender<()>,
) -> io::Result<CaptureReceipt> {
    if state.load(Ordering::Acquire) != WAITING {
        return Err(interrupted("capture cancelled before preparation"));
    }
    let prepared = prepare()?;
    if state.load(Ordering::Acquire) != WAITING {
        return Err(interrupted("capture cancelled during preparation"));
    }
    let format = prepared.format();
    let engine_frames = super::validate_buffer_frames(format, prepared.engine_frames())?;
    let (mut sender, receiver, queue_cancel) = bounded_pcm_transport(
        format,
        config.queue_packets,
        format.sample_rate() * config.queue_seconds,
    )?;
    ready
        .send(Ready {
            capture: PreparedCapture {
                format,
                engine_frames,
                receiver,
            },
            cancel: queue_cancel.clone(),
        })
        .map_err(|_| interrupted("capture preparation owner dropped"))?;
    await_start(state, config.start_deadline)?;
    if state.load(Ordering::Acquire) != START {
        return Err(interrupted("capture cancelled before native start"));
    }
    sender.check_open().map_err(|reason| {
        io::Error::other(format!("PCM queue unavailable at start: {reason:?}"))
    })?;
    let mut source = prepared.start()?;
    // Source is now running. Stop is attempted exactly once even when
    // startup receipt, read or enqueue fails.
    let result = started
        .send(())
        .map_err(|_| interrupted("capture start owner dropped"))
        .and_then(|_| {
            capture_packets(
                &mut source,
                &mut sender,
                state,
                config.backpressure_deadline,
                format.sample_rate(),
            )
        });
    let stop = source.stop();
    if state.load(Ordering::Acquire) == CANCEL {
        queue_cancel.cancel();
    }
    let receipt = match (result, stop) {
        (Ok(r), Ok(())) => r,
        (Ok(_), Err(e)) | (Err(e), Ok(())) => return Err(e),
        (Err(primary), Err(cleanup)) => {
            return Err(io::Error::new(
                primary.kind(),
                format!("capture failed: {primary}; stop failed: {cleanup}"),
            ));
        }
    };
    // Linearize normal completion against cancellation after native Stop.
    if state
        .compare_exchange(STOP, TERMINAL, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        queue_cancel.cancel();
        return Err(interrupted("capture cancelled before normal FIFO finish"));
    }
    sender
        .finish()
        .map_err(|reason| io::Error::other(format!("PCM queue finish failed: {reason:?}")))?;
    Ok(receipt)
}

fn capture_packets(
    source: &mut impl RunningSource,
    sender: &mut PcmTransportSender,
    state: &AtomicU8,
    backpressure: Duration,
    sample_rate_hz: u32,
) -> io::Result<CaptureReceipt> {
    let mut timeline = TimelineTracker::new(sample_rate_hz);
    let mut receipt = CaptureReceipt {
        timeline: timeline.evidence(),
        ..CaptureReceipt::default()
    };
    loop {
        match state.load(Ordering::Acquire) {
            STOP => return Ok(receipt),
            START => {}
            _ => return Err(interrupted("capture cancelled")),
        }
        // Consumer drop must also end a currently silent/empty device.
        sender
            .check_open()
            .map_err(|reason| io::Error::other(format!("PCM queue unavailable: {reason:?}")))?;
        let Some(mut packet) = source.read_packet()? else {
            thread::sleep(POLL);
            continue;
        };
        let overflow = || io::Error::other("capture receipt overflow");
        let next_timeline = timeline.with_observation(
            packet.pcm().frames(),
            packet.position(),
            packet.pcm().has_discontinuity(),
            packet.pcm().has_timestamp_error(),
        )?;
        let next = CaptureReceipt {
            packets: receipt.packets.checked_add(1).ok_or_else(overflow)?,
            frames: receipt
                .frames
                .checked_add(u64::from(packet.pcm().frames()))
                .ok_or_else(overflow)?,
            bytes: receipt
                .bytes
                .checked_add(packet.pcm().bytes().len() as u64)
                .ok_or_else(overflow)?,
            timeline: next_timeline.evidence(),
        };
        let start = Instant::now();
        loop {
            if state.load(Ordering::Acquire) == CANCEL {
                return Err(interrupted("capture cancelled with packet pending"));
            }
            match sender.try_send(packet) {
                Ok(()) => {
                    receipt = next;
                    timeline = next_timeline;
                    break;
                }
                Err(e) if e.reason() == PcmSendFailure::Full => {
                    // Retain the exact owned packet. Do not acquire another
                    // while it is pending. A prolonged stall fails closed.
                    packet = e.into_packet();
                    let remaining = backpressure.saturating_sub(start.elapsed());
                    if remaining.is_zero() {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "capture FIFO backpressure deadline expired",
                        ));
                    }
                    thread::sleep(remaining.min(POLL));
                    if start.elapsed() >= backpressure {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "capture FIFO backpressure deadline expired",
                        ));
                    }
                }
                Err(e) => return Err(io::Error::other(e)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audio_pcm::LoopbackPcmPacket,
        audio_session::transport::{PcmAbortReason, PcmReceive},
    };
    use std::{collections::VecDeque, rc::Rc, sync::Mutex};
    const WAIT: Duration = Duration::from_secs(5);
    type Trace = Arc<Mutex<Vec<&'static str>>>;

    fn format() -> LoopbackPcmFormat {
        LoopbackPcmFormat::parse_wave_format(&[
            1, 0, 1, 0, 128, 187, 0, 0, 0, 119, 1, 0, 2, 0, 16, 0, 0, 0,
        ])
        .unwrap()
    }
    fn config(slots: usize) -> CaptureWorkerConfig {
        CaptureWorkerConfig::new(slots, 1, WAIT, Duration::from_millis(50)).unwrap()
    }
    #[derive(Default)]
    struct Plan {
        packets: VecDeque<u8>,
        positions: VecDeque<Option<crate::audio_session::LoopbackPacketPosition>>,
        prepare_fail: bool,
        start_fail: bool,
        read_fail: bool,
        stop_fail: bool,
        read_signal: Option<SyncSender<u8>>,
    }
    struct Prepared {
        trace: Trace,
        plan: Plan,
        thread: thread::ThreadId,
        _not_send: Rc<()>,
    }
    impl Prepared {
        fn mark(&self, s: &'static str) {
            assert_eq!(self.thread, thread::current().id());
            self.trace.lock().unwrap().push(s);
        }
    }
    impl Drop for Prepared {
        fn drop(&mut self) {
            self.mark("drop");
        }
    }
    impl PreparedSource for Prepared {
        type Running = Running;
        fn format(&self) -> LoopbackPcmFormat {
            format()
        }
        fn engine_frames(&self) -> u32 {
            480
        }
        fn start(self) -> io::Result<Running> {
            self.mark("start");
            if self.plan.start_fail {
                Err(io::Error::other("injected start failure"))
            } else {
                Ok(Running(self))
            }
        }
    }
    struct Running(Prepared);
    impl RunningSource for Running {
        fn read_packet(&mut self) -> io::Result<Option<CapturedLoopbackPacket>> {
            assert_eq!(self.0.thread, thread::current().id());
            if self.0.plan.read_fail {
                return Err(io::Error::other("injected read failure"));
            }
            let Some(byte) = self.0.plan.packets.pop_front() else {
                return Ok(None);
            };
            if let Some(signal) = &self.0.plan.read_signal {
                signal.try_send(byte).unwrap();
            }
            let data = [byte; 2];
            let pcm = LoopbackPcmPacket::from_buffer(format(), 1, 0, Some(&data))
                .unwrap()
                .try_into_owned()
                .unwrap();
            Ok(Some(CapturedLoopbackPacket {
                format: format(),
                pcm,
                position: self.0.plan.positions.pop_front().flatten(),
            }))
        }
        fn stop(self) -> io::Result<()> {
            self.0.mark("stop");
            if self.0.plan.stop_fail {
                Err(io::Error::other("injected stop failure"))
            } else {
                Ok(())
            }
        }
    }
    fn prepare(plan: Plan, trace: Trace) -> io::Result<Prepared> {
        trace.lock().unwrap().push("prepare");
        if plan.prepare_fail {
            return Err(io::Error::other("injected prepare failure"));
        }
        Ok(Prepared {
            trace,
            plan,
            thread: thread::current().id(),
            _not_send: Rc::new(()),
        })
    }
    fn launch(plan: Plan, cfg: CaptureWorkerConfig) -> (CaptureWorker, Trace) {
        let trace = Trace::default();
        let log = trace.clone();
        (
            spawn_worker(cfg, move || prepare(plan, log)).unwrap(),
            trace,
        )
    }
    fn start(worker: &mut CaptureWorker) -> PreparedCapture {
        let ready = worker.wait_prepared(WAIT).unwrap();
        worker.request_start().unwrap();
        worker.wait_started(WAIT).unwrap();
        ready
    }

    #[test]
    fn s2b_capture_worker_prepares_then_starts_stops_and_drains() {
        let (mut worker, trace) = launch(
            Plan {
                packets: [1, 2, 3].into(),
                ..Plan::default()
            },
            config(4),
        );
        assert!(worker.request_start().is_err());
        let mut ready = worker.wait_prepared(WAIT).unwrap();
        assert_eq!(ready.format, format());
        assert_eq!(ready.engine_frames, 480);
        assert_eq!(*trace.lock().unwrap(), ["prepare"]);
        assert!(matches!(
            ready.receiver.recv_timeout(Duration::ZERO),
            PcmReceive::Timeout
        ));
        worker.request_start().unwrap();
        assert!(worker.request_start().is_err());
        worker.wait_started(WAIT).unwrap();
        for value in [1, 2, 3] {
            let PcmReceive::Packet(packet) = ready.receiver.recv_timeout(WAIT) else {
                panic!("expected packet");
            };
            assert_eq!(packet.pcm().bytes(), [value; 2]);
        }
        assert!(worker.request_stop());
        assert_eq!(
            worker.join_timeout(WAIT).unwrap(),
            CaptureReceipt {
                packets: 3,
                frames: 3,
                bytes: 6,
                timeline: PcmTimelineEvidence {
                    sample_rate_hz: 48_000,
                    unpositioned_packets: 3,
                    ..PcmTimelineEvidence::default()
                },
            }
        );
        assert!(matches!(
            ready.receiver.recv_timeout(Duration::ZERO),
            PcmReceive::Finished
        ));
        assert_eq!(*trace.lock().unwrap(), ["prepare", "start", "stop", "drop"]);
        assert!(worker.join_timeout(Duration::ZERO).is_err());
    }

    #[test]
    fn s2b_capture_worker_cancel_before_start_never_opens_capture() {
        let (mut worker, trace) = launch(Plan::default(), config(1));
        let mut ready = worker.wait_prepared(WAIT).unwrap();
        assert!(worker.cancel());
        assert!(worker.request_start().is_err());
        assert!(matches!(
            ready.receiver.recv_timeout(Duration::ZERO),
            PcmReceive::Aborted(PcmAbortReason::Cancelled)
        ));
        assert_eq!(
            worker.join_timeout(WAIT).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(*trace.lock().unwrap(), ["prepare", "drop"]);
    }

    #[test]
    fn s2b_capture_worker_backpressure_and_consumer_loss_stop_capture() {
        let (mut worker, trace) = launch(
            Plan {
                packets: [1, 2].into(),
                ..Plan::default()
            },
            config(1),
        );
        let mut ready = start(&mut worker);
        assert_eq!(
            worker.join_timeout(WAIT).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert!(matches!(
            ready.receiver.recv_timeout(Duration::ZERO),
            PcmReceive::Aborted(PcmAbortReason::ProducerDropped)
        ));
        assert_eq!(*trace.lock().unwrap(), ["prepare", "start", "stop", "drop"]);
        let (mut worker, trace) = launch(Plan::default(), config(1));
        drop(start(&mut worker).receiver);
        assert!(worker.join_timeout(WAIT).is_err());
        assert_eq!(*trace.lock().unwrap(), ["prepare", "start", "stop", "drop"]);
    }

    #[test]
    fn s2b_capture_worker_pending_packet_survives_stop_and_backpressure() {
        let (signal, observed) = mpsc::sync_channel(2);
        let cfg = CaptureWorkerConfig::new(1, 1, WAIT, Duration::from_secs(2)).unwrap();
        let (mut worker, trace) = launch(
            Plan {
                packets: [5, 6].into(),
                positions: [
                    Some(crate::audio_session::LoopbackPacketPosition {
                        device_frames: 100,
                        qpc_100ns: 500,
                    }),
                    Some(crate::audio_session::LoopbackPacketPosition {
                        device_frames: 101,
                        qpc_100ns: 700,
                    }),
                ]
                .into(),
                read_signal: Some(signal),
                ..Plan::default()
            },
            cfg,
        );
        let mut ready = start(&mut worker);
        assert_eq!(observed.recv_timeout(WAIT).unwrap(), 5);
        // A second read cannot occur until the first packet filled the FIFO.
        assert_eq!(observed.recv_timeout(WAIT).unwrap(), 6);
        assert!(worker.request_stop());
        for value in [5, 6] {
            let PcmReceive::Packet(packet) = ready.receiver.recv_timeout(WAIT) else {
                panic!("expected pending packet");
            };
            assert_eq!(packet.pcm().bytes(), [value; 2]);
        }
        assert_eq!(
            worker.join_timeout(WAIT).unwrap(),
            CaptureReceipt {
                packets: 2,
                frames: 2,
                bytes: 4,
                timeline: PcmTimelineEvidence {
                    sample_rate_hz: 48_000,
                    positioned_packets: 2,
                    first_position: Some(crate::audio_session::LoopbackPacketPosition {
                        device_frames: 100,
                        qpc_100ns: 500
                    }),
                    last_position: Some(crate::audio_session::LoopbackPacketPosition {
                        device_frames: 101,
                        qpc_100ns: 700
                    }),
                    last_end_device_frame: Some(102),
                    ..PcmTimelineEvidence::default()
                },
            }
        );
        assert!(matches!(
            ready.receiver.recv_timeout(Duration::ZERO),
            PcmReceive::Finished
        ));
        assert_eq!(*trace.lock().unwrap(), ["prepare", "start", "stop", "drop"]);
    }

    #[test]
    fn s2b_capture_worker_errors_never_publish_normal_finish() {
        let (mut worker, trace) = launch(
            Plan {
                prepare_fail: true,
                ..Plan::default()
            },
            config(1),
        );
        assert!(worker.wait_prepared(WAIT).is_err());
        assert!(
            worker
                .join_timeout(WAIT)
                .unwrap_err()
                .to_string()
                .contains("prepare failure")
        );
        assert_eq!(*trace.lock().unwrap(), ["prepare"]);

        let (mut worker, trace) = launch(
            Plan {
                start_fail: true,
                ..Plan::default()
            },
            config(1),
        );
        let mut ready = worker.wait_prepared(WAIT).unwrap();
        worker.request_start().unwrap();
        assert!(worker.wait_started(WAIT).is_err());
        assert!(
            worker
                .join_timeout(WAIT)
                .unwrap_err()
                .to_string()
                .contains("start failure")
        );
        assert!(matches!(
            ready.receiver.recv_timeout(Duration::ZERO),
            PcmReceive::Aborted(PcmAbortReason::ProducerDropped)
        ));
        assert_eq!(*trace.lock().unwrap(), ["prepare", "start", "drop"]);

        let (mut worker, trace) = launch(
            Plan {
                read_fail: true,
                stop_fail: true,
                ..Plan::default()
            },
            config(1),
        );
        let mut ready = start(&mut worker);
        let error = worker.join_timeout(WAIT).unwrap_err().to_string();
        assert!(error.contains("read failure") && error.contains("stop failed"));
        assert!(matches!(
            ready.receiver.recv_timeout(Duration::ZERO),
            PcmReceive::Aborted(PcmAbortReason::ProducerDropped)
        ));
        assert_eq!(*trace.lock().unwrap(), ["prepare", "start", "stop", "drop"]);
    }

    #[test]
    fn s2b_capture_worker_timeout_keeps_join_handle_and_preparation_expires() {
        let (go, wait) = mpsc::sync_channel::<()>(0);
        let (entered, observed) = mpsc::sync_channel::<()>(1);
        let trace = Trace::default();
        let log = trace.clone();
        let mut worker = spawn_worker(config(1), move || {
            entered.send(()).unwrap();
            wait.recv().unwrap();
            prepare(Plan::default(), log)
        })
        .unwrap();
        observed.recv_timeout(WAIT).unwrap();
        assert_eq!(
            worker
                .wait_prepared(Duration::from_millis(10))
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(
            worker.join_timeout(Duration::ZERO).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert!(worker.cancel());
        go.send(()).unwrap();
        assert_eq!(
            worker.join_timeout(WAIT).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(!trace.lock().unwrap().contains(&"start"));
        let cfg =
            CaptureWorkerConfig::new(1, 1, Duration::from_millis(50), Duration::from_millis(50))
                .unwrap();
        let (mut worker, trace) = launch(Plan::default(), cfg);
        // Do not consume ready or authorize Start; preparation still expires.
        assert_eq!(
            worker.join_timeout(WAIT).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(*trace.lock().unwrap(), ["prepare", "drop"]);
        assert!(CaptureWorkerConfig::new(0, 1, WAIT, WAIT).is_err());
    }

    #[test]
    fn s2b_capture_worker_running_cancel_wakes_fifo_and_joins() {
        let (mut worker, trace) = launch(Plan::default(), config(1));
        let mut ready = start(&mut worker);
        assert!(worker.cancel());
        assert!(matches!(
            ready.receiver.recv_timeout(Duration::ZERO),
            PcmReceive::Aborted(PcmAbortReason::Cancelled)
        ));
        assert!(worker.join_timeout(WAIT).is_err());
        assert_eq!(*trace.lock().unwrap(), ["prepare", "start", "stop", "drop"]);
    }
}
