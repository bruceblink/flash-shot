//! Owns capture and pipe workers as a single, fail-closed audio resource.
use super::{
    capture_worker::{CaptureReceipt, CaptureWorker},
    named_pipe::PipeCancel,
    pipe_stream::{PcmPipeLimits, PcmPipeReceipt},
    transport::PcmTransportReceiver,
};
use crate::audio_pcm::LoopbackPcmFormat;
use std::{
    io,
    task::Poll,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(5);
const MAX_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PipeInput {
    name: String,
    format: LoopbackPcmFormat,
}

impl PipeInput {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn format(&self) -> LoopbackPcmFormat {
        self.format
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioPipelineReceipt {
    pub capture: CaptureReceipt,
    pub pipe: PcmPipeReceipt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    Preparing,
    Prepared,
    StartRequested,
    Running,
    Stopping,
    Aborting,
    Joined,
}

type PipeJob = JoinHandle<io::Result<PcmPipeReceipt>>;

/// The production process owner must keep this object until both threads
/// join. A successful audio receipt is not proof of FFmpeg exit or A/V sync.
/// Prepare before spawning the child; start only after successful child
/// spawn. For normal stop keep the child reading until both workers join.
#[must_use = "retain the audio pipeline until both worker joins are confirmed"]
pub struct AudioPipeline {
    capture: CaptureWorker,
    pipe: Option<PipeJob>,
    pipe_cancel: PipeCancel,
    capture_receipt: Option<CaptureReceipt>,
    pipe_receipt: Option<PcmPipeReceipt>,
    capture_joined: bool,
    phase: Phase,
    failure: Option<String>,
}

fn phase_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "invalid audio pipeline transition",
    )
}

impl AudioPipeline {
    /// Start only authorized, exact-endpoint preparation on the capture thread.
    #[cfg(windows)]
    pub fn spawn_loopback(
        endpoint_id: String,
        explicitly_authorized: bool,
        config: super::capture_worker::CaptureWorkerConfig,
    ) -> io::Result<Self> {
        super::capture_worker::spawn_loopback_worker(endpoint_id, explicitly_authorized, config)
            .map(Self::new)
    }

    fn new(capture: CaptureWorker) -> Self {
        Self {
            capture,
            pipe: None,
            pipe_cancel: PipeCancel::default(),
            capture_receipt: None,
            pipe_receipt: None,
            capture_joined: false,
            phase: Phase::Preparing,
            failure: None,
        }
    }

    /// Create the private pipe before returning its exact format and name.
    /// The pipe worker can wait for a reader without starting native capture.
    #[cfg(windows)]
    pub fn prepare_pipe(
        &mut self,
        timeout: Duration,
        limits: PcmPipeLimits,
    ) -> io::Result<PipeInput> {
        self.prepare_with(timeout, limits, |format| {
            let listener = super::named_pipe::PcmPipeListener::create(format)?;
            let name = listener.name().to_owned();
            Ok((name, move |receiver, limits, cancel: PipeCancel| {
                super::pipe_stream::pump_pcm_pipe(listener, receiver, limits, &cancel)
            }))
        })
    }

    fn prepare_with<F, P>(
        &mut self,
        timeout: Duration,
        limits: PcmPipeLimits,
        create: F,
    ) -> io::Result<PipeInput>
    where
        F: FnOnce(LoopbackPcmFormat) -> io::Result<(String, P)>,
        P: FnOnce(PcmTransportReceiver, PcmPipeLimits, PipeCancel) -> io::Result<PcmPipeReceipt>
            + Send
            + 'static,
    {
        if self.phase != Phase::Preparing {
            return Err(phase_error());
        }
        let result = (|| {
            let ready = self.capture.wait_prepared(timeout)?;
            let (name, pump) = create(ready.format)?;
            let cancel = self.pipe_cancel.clone();
            let format = ready.format;
            self.pipe = Some(
                thread::Builder::new()
                    .name("flash-shot-audio-pipe".into())
                    .spawn(move || pump(ready.receiver, limits, cancel))?,
            );
            self.phase = Phase::Prepared;
            Ok(PipeInput { name, format })
        })();
        self.abort_on_error(result)
    }

    /// Explicit child-spawn acknowledgement. Do not wait for FFmpeg
    /// progress before starting capture: FFmpeg may need samples to probe.
    pub fn request_start(&mut self) -> io::Result<()> {
        if self.phase != Phase::Prepared {
            return Err(phase_error());
        }
        self.check_active()?;
        let result = self.capture.request_start();
        self.abort_on_error(result)?;
        self.phase = Phase::StartRequested;
        Ok(())
    }

    pub fn wait_started(&mut self, timeout: Duration) -> io::Result<()> {
        if self.phase != Phase::StartRequested {
            return Err(phase_error());
        }
        let result = self.capture.wait_started(timeout);
        self.abort_on_error(result)?;
        self.phase = Phase::Running;
        self.check_active()
    }

    /// Called by the process supervisor on each poll. A worker ending before
    /// normal stop is a recording failure, even if its return value was Ok.
    pub fn check_active(&mut self) -> io::Result<()> {
        if !matches!(
            self.phase,
            Phase::Prepared | Phase::StartRequested | Phase::Running
        ) {
            return Err(phase_error());
        }
        if self.capture.is_finished() || self.pipe.as_ref().is_some_and(JoinHandle::is_finished) {
            self.abort("audio worker ended before normal stop");
            return Err(io::Error::other("audio worker ended before normal stop"));
        }
        Ok(())
    }

    /// Request native stop while the process remains alive to consume EOF.
    /// Calling stop before Start is confirmed is not a normal finish.
    pub fn request_stop(&mut self) -> io::Result<()> {
        if self.phase != Phase::Running {
            self.abort("normal audio stop requires confirmed start");
            return Err(phase_error());
        }
        self.check_active()?;
        if !self.capture.request_stop() {
            self.abort("native capture stop request rejected");
            return Err(io::Error::other("native capture stop request rejected"));
        }
        self.phase = Phase::Stopping;
        Ok(())
    }

    /// Called on child spawn/exit failures, user cancellation or any error.
    /// It wakes both sides but does not certify that they have exited.
    pub fn abort(&mut self, reason: &str) {
        if self.phase == Phase::Joined {
            return;
        }
        if self.failure.is_none() {
            self.failure = Some(reason.to_owned());
        }
        self.phase = Phase::Aborting;
        self.pipe_cancel.cancel();
        self.capture.cancel();
    }

    fn abort_on_error<T>(&mut self, result: io::Result<T>) -> io::Result<T> {
        if let Err(error) = &result {
            self.abort(&error.to_string());
        }
        result
    }

    /// True only when the audio capture and any launched pipe thread
    /// have actually joined. Does not certify native Stop or child exit.
    pub fn joins_confirmed(&self) -> bool {
        self.capture_joined && self.pipe.is_none()
    }

    fn worker_failed(&mut self, message: String) {
        if let Some(primary) = &mut self.failure {
            primary.push_str("; ");
            primary.push_str(&message);
        }
        self.abort(&message);
    }

    fn collect_finished(&mut self) {
        if !self.capture_joined && self.capture.is_finished() {
            let result = self.capture.join_timeout(Duration::ZERO);
            self.capture_joined = true;
            match result {
                Ok(receipt) => self.capture_receipt = Some(receipt),
                Err(error) => self.worker_failed(format!("capture worker: {error}")),
            }
        }
        if self.pipe.as_ref().is_some_and(JoinHandle::is_finished) {
            let result = self
                .pipe
                .take()
                .expect("finished pipe")
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("pipe worker panicked")));
            match result {
                Ok(receipt) => self.pipe_receipt = Some(receipt),
                Err(error) => self.worker_failed(format!("pipe worker: {error}")),
            }
        }
    }

    /// Poll both joins without cancelling a pending drain. The caller must
    /// enforce a monotonic overall deadline while continuing to supervise
    /// the child; Ready is a one-shot terminal receipt.
    pub fn poll_join(&mut self) -> Poll<io::Result<AudioPipelineReceipt>> {
        if !matches!(self.phase, Phase::Stopping | Phase::Aborting) {
            return Poll::Ready(Err(phase_error()));
        }
        self.collect_finished();
        if !self.joins_confirmed() {
            return Poll::Pending;
        }
        self.phase = Phase::Joined;
        let result = (|| {
            if let Some(error) = &self.failure {
                return Err(io::Error::other(error.clone()));
            }
            let (Some(capture), Some(pipe)) = (self.capture_receipt, self.pipe_receipt) else {
                return Err(io::Error::other("audio pipeline missing normal receipts"));
            };
            if capture.packets == 0
                || capture.frames == 0
                || capture.bytes == 0
                || (capture.packets, capture.frames, capture.bytes)
                    != (pipe.packets, pipe.frames, pipe.bytes)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "audio pipeline receipts empty or unequal",
                ));
            }
            Ok(AudioPipelineReceipt { capture, pipe })
        })();
        Poll::Ready(result)
    }

    /// Shared deadline for both joins. On expiration abort both workers
    /// and retain unfinished handles for a later cleanup retry. No success
    /// can follow a timeout or cancellation. Even equal receipts are only
    /// producer/pipe acceptance, not proof that the child decoded audio.
    pub fn join_timeout(&mut self, timeout: Duration) -> io::Result<AudioPipelineReceipt> {
        if timeout > MAX_WAIT || !matches!(self.phase, Phase::Stopping | Phase::Aborting) {
            return Err(phase_error());
        }
        let start = Instant::now();
        loop {
            if let Poll::Ready(result) = self.poll_join() {
                return result;
            }
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                self.abort("audio join deadline expired; cleanup not confirmed");
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "audio join deadline expired; cleanup not confirmed",
                ));
            }
            thread::sleep(remaining.min(POLL));
        }
    }
}

impl Drop for AudioPipeline {
    fn drop(&mut self) {
        if !self.joins_confirmed() {
            self.abort("audio pipeline dropped without confirmed joins");
        }
    }
}

#[cfg(all(windows, feature = "synthetic-audio-fixture"))]
mod synthetic_fixture;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audio_pcm::LoopbackPcmPacket,
        audio_session::{
            CapturedLoopbackPacket,
            capture_worker::{CaptureWorkerConfig, PreparedSource, RunningSource, spawn_worker},
        },
    };
    use std::{
        collections::VecDeque,
        rc::Rc,
        sync::{Arc, Mutex, mpsc},
    };

    const WAIT: Duration = Duration::from_secs(5);
    type Trace = Arc<Mutex<Vec<&'static str>>>;
    fn format() -> LoopbackPcmFormat {
        LoopbackPcmFormat::parse_wave_format(&[
            1, 0, 1, 0, 128, 187, 0, 0, 0, 119, 1, 0, 2, 0, 16, 0, 0, 0,
        ])
        .unwrap()
    }
    fn limits() -> PcmPipeLimits {
        PcmPipeLimits::new(WAIT, WAIT, WAIT).unwrap()
    }

    #[derive(Default)]
    struct Plan {
        bytes: VecDeque<u8>,
        read_fail: bool,
        stop_fail: bool,
        block_read: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
    }

    struct Mock {
        plan: Plan,
        trace: Trace,
        _same_thread: Rc<()>,
    }
    impl PreparedSource for Mock {
        type Running = Self;
        fn format(&self) -> LoopbackPcmFormat {
            format()
        }
        fn engine_frames(&self) -> u32 {
            480
        }
        fn start(self) -> io::Result<Self> {
            self.trace.lock().unwrap().push("start");
            Ok(self)
        }
    }
    impl RunningSource for Mock {
        fn read_packet(&mut self) -> io::Result<Option<CapturedLoopbackPacket>> {
            if let Some((entered, release)) = self.plan.block_read.take() {
                entered.send(()).unwrap();
                release.recv_timeout(WAIT).unwrap();
            }
            if self.plan.read_fail {
                return Err(io::Error::other("injected capture failure"));
            }
            Ok(self.plan.bytes.pop_front().map(|b| CapturedLoopbackPacket {
                format: format(),
                pcm: LoopbackPcmPacket::from_buffer(format(), 1, 0, Some(&[b; 2]))
                    .unwrap()
                    .try_into_owned()
                    .unwrap(),
                position: None,
            }))
        }
        fn stop(self) -> io::Result<()> {
            self.trace.lock().unwrap().push("stop");
            if self.plan.stop_fail {
                Err(io::Error::other("injected stop failure"))
            } else {
                Ok(())
            }
        }
    }
    impl Drop for Mock {
        fn drop(&mut self) {
            self.trace.lock().unwrap().push("drop");
        }
    }
    fn launch(plan: Plan) -> (AudioPipeline, Trace) {
        let trace = Trace::default();
        let log = trace.clone();
        let config =
            CaptureWorkerConfig::new(4, 1, WAIT, WAIT.min(Duration::from_secs(2))).unwrap();
        let capture = spawn_worker(config, move || {
            log.lock().unwrap().push("prepare");
            Ok(Mock {
                plan,
                trace: log,
                _same_thread: Rc::new(()),
            })
        })
        .unwrap();
        (AudioPipeline::new(capture), trace)
    }

    fn prepare_sink(
        p: &mut AudioPipeline,
        output: mpsc::Sender<Vec<u8>>,
        corrupt_receipt: bool,
    ) -> PipeInput {
        p.prepare_with(WAIT, limits(), |_| {
            Ok((
                "test-pipe".into(),
                move |receiver, limits, cancel: PipeCancel| {
                    let mut receipt = super::super::pipe_stream::pump_packets(
                        receiver,
                        limits,
                        &cancel,
                        |packet, _, _| {
                            output.send(packet.pcm().bytes().to_vec()).unwrap();
                            Ok(())
                        },
                    )?;
                    if corrupt_receipt {
                        receipt.bytes += 1;
                    }
                    Ok(receipt)
                },
            ))
        })
        .unwrap()
    }
    fn start(p: &mut AudioPipeline) {
        p.request_start().unwrap();
        p.wait_started(WAIT).unwrap();
    }
    fn wait_failure(p: &mut AudioPipeline) {
        let start = Instant::now();
        while p.check_active().is_ok() {
            assert!(start.elapsed() < WAIT, "expected audio failure");
            thread::sleep(POLL);
        }
    }

    #[test]
    fn s2b_audio_pipeline_prepares_before_start_and_drains_exact_receipts() {
        let (mut p, trace) = launch(Plan {
            bytes: [1, 2, 3].into(),
            ..Plan::default()
        });
        let (tx, rx) = mpsc::channel();
        assert!(p.request_start().is_err());
        let input = prepare_sink(&mut p, tx, false);
        assert_eq!(input.format(), format());
        assert_eq!(input.name(), "test-pipe");
        assert_eq!(*trace.lock().unwrap(), ["prepare"]);
        assert!(rx.try_recv().is_err());
        start(&mut p);
        for b in [1, 2, 3] {
            assert_eq!(rx.recv_timeout(WAIT).unwrap(), [b; 2]);
        }
        p.request_stop().unwrap();
        let receipt = p.join_timeout(WAIT).unwrap();
        assert_eq!(
            (
                receipt.capture.packets,
                receipt.pipe.frames,
                receipt.pipe.bytes
            ),
            (3, 3, 6)
        );
        assert_eq!(
            receipt.capture.timeline.sample_rate_hz,
            format().sample_rate()
        );
        assert_eq!(receipt.capture.timeline.unpositioned_packets, 3);
        assert_eq!(receipt.capture.timeline.positioned_packets, 0);
        assert!(p.joins_confirmed());
        assert_eq!(*trace.lock().unwrap(), ["prepare", "start", "stop", "drop"]);
        assert!(p.join_timeout(Duration::ZERO).is_err());
    }

    #[test]
    fn s2b_audio_pipeline_setup_or_child_spawn_failure_never_starts_capture() {
        let (mut p, trace) = launch(Plan::default());
        let result = p.prepare_with::<_, fn(
            PcmTransportReceiver,
            PcmPipeLimits,
            PipeCancel,
        ) -> io::Result<PcmPipeReceipt>>(WAIT, limits(), |_| {
            Err(io::Error::other("injected pipe create failure"))
        });
        assert!(result.is_err());
        assert!(p.join_timeout(WAIT).is_err());
        assert!(p.joins_confirmed());
        assert_eq!(*trace.lock().unwrap(), ["prepare", "drop"]);

        let (mut p, trace) = launch(Plan::default());
        let (tx, _rx) = mpsc::channel();
        prepare_sink(&mut p, tx, false);
        p.abort("child spawn failed");
        assert!(p.request_start().is_err());
        assert!(p.join_timeout(WAIT).is_err());
        assert!(p.joins_confirmed());
        assert_eq!(*trace.lock().unwrap(), ["prepare", "drop"]);
    }

    #[test]
    fn s2b_audio_pipeline_early_pipe_exit_cancels_capture() {
        let (mut p, trace) = launch(Plan::default());
        let (tx, rx) = mpsc::channel::<()>();
        let (done_tx, done_rx) = mpsc::channel();
        p.prepare_with(WAIT, limits(), |_| {
            Ok(("test-pipe".into(), move |_, _, _: PipeCancel| {
                rx.recv_timeout(WAIT).unwrap();
                done_tx.send(()).unwrap();
                Err(io::Error::other("peer exited"))
            }))
        })
        .unwrap();
        start(&mut p);
        tx.send(()).unwrap();
        done_rx.recv_timeout(WAIT).unwrap();
        wait_failure(&mut p);
        assert!(p.join_timeout(WAIT).is_err());
        assert!(p.joins_confirmed());
        assert_eq!(*trace.lock().unwrap(), ["prepare", "start", "stop", "drop"]);
    }

    #[test]
    fn s2b_audio_pipeline_capture_or_stop_error_never_publishes_receipt() {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (mut p, _) = launch(Plan {
            read_fail: true,
            block_read: Some((entered_tx, release_rx)),
            ..Plan::default()
        });
        let (tx, _rx) = mpsc::channel();
        prepare_sink(&mut p, tx, false);
        start(&mut p);
        entered_rx.recv_timeout(WAIT).unwrap();
        release_tx.send(()).unwrap();
        wait_failure(&mut p);
        assert!(p.join_timeout(WAIT).is_err());
        assert!(p.joins_confirmed());

        let (mut p, _) = launch(Plan {
            bytes: [1].into(),
            stop_fail: true,
            ..Plan::default()
        });
        let (tx, rx) = mpsc::channel();
        prepare_sink(&mut p, tx, false);
        start(&mut p);
        rx.recv_timeout(WAIT).unwrap();
        p.request_stop().unwrap();
        assert!(p.join_timeout(WAIT).is_err());
        assert!(p.joins_confirmed());
    }

    #[test]
    fn s2b_audio_pipeline_rejects_empty_or_unequal_receipts() {
        for (bytes, corrupt) in [(VecDeque::new(), false), ([1].into(), true)] {
            let has_packet = !bytes.is_empty();
            let (mut p, _) = launch(Plan {
                bytes,
                ..Plan::default()
            });
            let (tx, rx) = mpsc::channel();
            prepare_sink(&mut p, tx, corrupt);
            start(&mut p);
            if has_packet {
                rx.recv_timeout(WAIT).unwrap();
            }
            p.request_stop().unwrap();
            assert_eq!(
                p.join_timeout(WAIT).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            assert!(p.joins_confirmed());
        }
    }

    #[test]
    fn s2b_audio_pipeline_join_timeout_retains_unfinished_capture() {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (mut p, trace) = launch(Plan {
            block_read: Some((entered_tx, release_rx)),
            ..Plan::default()
        });
        let (tx, _rx) = mpsc::channel();
        prepare_sink(&mut p, tx, false);
        start(&mut p);
        entered_rx.recv_timeout(WAIT).unwrap();
        p.request_stop().unwrap();
        assert!(matches!(p.poll_join(), Poll::Pending));
        assert!(matches!(p.poll_join(), Poll::Pending));
        assert!(!p.joins_confirmed());
        assert_eq!(
            p.join_timeout(Duration::from_millis(10))
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert!(!p.joins_confirmed());
        release_tx.send(()).unwrap();
        assert!(p.join_timeout(WAIT).is_err());
        assert!(p.joins_confirmed());
        assert_eq!(*trace.lock().unwrap(), ["prepare", "start", "stop", "drop"]);
    }

    #[test]
    fn s2b_audio_pipeline_poll_join_pending_preserves_normal_finish() {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (mut p, _) = launch(Plan {
            bytes: [7].into(),
            block_read: Some((entered_tx, release_rx)),
            ..Plan::default()
        });
        let (tx, rx) = mpsc::channel();
        prepare_sink(&mut p, tx, false);
        start(&mut p);
        entered_rx.recv_timeout(WAIT).unwrap();
        p.request_stop().unwrap();
        assert!(matches!(p.poll_join(), Poll::Pending));
        assert!(!p.joins_confirmed());
        release_tx.send(()).unwrap();
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), [7, 7]);
        assert_eq!(p.join_timeout(WAIT).unwrap().capture.bytes, 2);
        assert!(p.joins_confirmed());
    }

    #[cfg(windows)]
    #[test]
    fn s2b_audio_pipeline_native_pipe_exact_bytes_and_eof() {
        use std::{fs::File, io::Read};
        let (mut p, _) = launch(Plan {
            bytes: [1, 2, 3].into(),
            ..Plan::default()
        });
        let input = p.prepare_pipe(WAIT, limits()).unwrap();
        let mut client = File::open(input.name()).unwrap();
        let (tx, rx) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut bytes = [0; 6];
            client.read_exact(&mut bytes).unwrap();
            tx.send(bytes).unwrap();
            let mut tail = [0; 1];
            assert_eq!(client.read(&mut tail).unwrap(), 0);
            tx.send([0; 6]).unwrap();
        });
        start(&mut p);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), [1, 1, 2, 2, 3, 3]);
        p.request_stop().unwrap();
        assert_eq!(p.join_timeout(WAIT).unwrap().pipe.bytes, 6);
        assert_eq!(rx.recv_timeout(WAIT).unwrap(), [0; 6]);
        reader.join().unwrap();
        assert!(File::open(input.name()).is_err());
        assert!(p.joins_confirmed());
    }
}
