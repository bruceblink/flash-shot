//! Isolated FFmpeg discovery and capture capability probing.
//!
//! This module deliberately owns only executable discovery and read-only probing. Recording
//! sessions will build on these stable data types without leaking process details into the UI.

use std::{
    env,
    ffi::{OsStr, OsString},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Output, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::bounded_probe::{self, Limits, PipeRead, ProbeKind, pipes};
pub(crate) use crate::bounded_probe::{ProbeCancellation, ProbeCancellationSource};
use crate::domain::geometry::PhysicalRect;
use crate::platform::process_group::ProcessGroup;
use crate::platform::process_pause::set_paused;

#[path = "recording/exit_gate.rs"]
mod exit_gate;
#[cfg(any(windows, test))]
#[path = "recording/native_audio.rs"]
mod native_audio;
#[cfg(windows)]
pub use native_audio::start_native_loopback_recording;

pub(crate) use exit_gate::{
    RECORDING_QUIT_WAIT, RecordingExitGate, RecordingProbeKind, RecordingStartPermit,
};

const FFMPEG_PATH_ENV: &str = "FLASH_SHOT_FFMPEG";
const MICROPHONE_DEVICE_ENV: &str = "FLASH_SHOT_RECORDING_MICROPHONE";
const SYSTEM_AUDIO_DEVICE_ENV: &str = "FLASH_SHOT_RECORDING_SYSTEM_AUDIO";
#[cfg(feature = "dev-tools")]
const RECORDING_START_FAILURE_ONCE_ENV: &str = "FLASH_SHOT_RECORDING_START_FAILURE_ONCE";
const VERSION_ARGUMENTS: &[&str] = &["-hide_banner", "-version"];
const FORMAT_ARGUMENTS: &[&str] = &["-hide_banner", "-formats"];
const DEVICE_ARGUMENTS: &[&str] = &["-hide_banner", "-devices"];
const DSHOW_AUDIO_DEVICE_ARGUMENTS: &[&str] = &[
    "-hide_banner",
    "-list_devices",
    "true",
    "-f",
    "dshow",
    "-i",
    "dummy",
];

/// Maximum time a recording process gets to finalize its container after receiving `q`.
pub const GRACEFUL_STOP_TIMEOUT: Duration = Duration::from_secs(10);
const FFMPEG_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const FFMPEG_PROBE_LIMITS: Limits = Limits {
    stdout: 4 * 1024 * 1024,
    stderr: 4 * 1024 * 1024,
};
const MAX_DIAGNOSTIC_BYTES: usize = 64 * 1024;
const MAX_PROGRESS_PENDING_BYTES: usize = 64 * 1024;
const RECORDING_DRAIN_CHUNK: usize = 16 * 1024;
const RECORDING_DRAIN_TURNS: usize = 16;
const RECORDING_EOF_TIMEOUT: Duration = Duration::from_millis(500);
const RECORDING_REAP_TIMEOUT: Duration = Duration::from_secs(2);

#[cfg(feature = "dev-tools")]
static RECORDING_START_FAILURE_ONCE_CONSUMED: AtomicBool = AtomicBool::new(false);

/// Read-only capabilities exposed by an installed FFmpeg executable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FfmpegCapabilities {
    executable: PathBuf,
    version: String,
    input_formats: Vec<String>,
}

impl FfmpegCapabilities {
    pub fn executable(&self) -> &std::path::Path {
        &self.executable
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    /// Returns a compact one-line version label for fixed-width settings and status surfaces.
    ///
    /// FFmpeg's raw banner may include a copyright suffix or line breaks; those details remain
    /// available through [`Self::version`] for reports, while this label keeps UI feedback readable.
    pub fn version_label(&self) -> String {
        compact_version_label(&self.version)
    }

    pub fn input_formats(&self) -> &[String] {
        &self.input_formats
    }

    /// Desktop Duplication is preferred; GDI capture is a compatible Windows fallback.
    pub fn supports_display_capture(&self) -> bool {
        self.supports_input("ddagrab") || self.supports_input("gdigrab")
    }

    /// A window is captured from the visible physical desktop bounds resolved by the overlay.
    pub fn supports_window_capture(&self) -> bool {
        self.supports_display_capture()
    }

    pub fn supports_region_capture(&self) -> bool {
        self.supports_display_capture()
    }

    pub fn supports_microphone_capture(&self) -> bool {
        self.supports_input("dshow")
    }

    pub fn supports_system_audio_capture(&self) -> bool {
        self.supports_input("wasapi")
    }

    pub fn supports_input(&self, name: &str) -> bool {
        self.input_formats.iter().any(|input| input == name)
    }
}

const MAX_VERSION_LABEL_CHARS: usize = 32;

/// Removes banner noise and bounds the version text before it reaches a fixed-width UI row.
fn compact_version_label(version: &str) -> String {
    let first_line = version.lines().next().unwrap_or_default().trim();
    let label = first_line
        .split("Copyright")
        .next()
        .unwrap_or(first_line)
        .trim();
    if label.is_empty() {
        return "unknown".to_owned();
    }
    let mut compact = label
        .chars()
        .take(MAX_VERSION_LABEL_CHARS)
        .collect::<String>();
    if label.chars().count() > MAX_VERSION_LABEL_CHARS {
        compact.push_str("...");
    }
    compact
}

/// A physical-pixel video source selected before an FFmpeg process is started.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecordingTarget {
    /// A complete display represented by its physical desktop bounds.
    Display { bounds: PhysicalRect },
    /// A visible top-level Windows window identified by title and captured through its desktop
    /// bounds. Keeping the bounds avoids black frames from title-based GDI capture of GPU-backed
    /// windows while retaining a stable label for lifecycle feedback.
    Window { title: String, bounds: PhysicalRect },
    /// A user-selected physical-pixel rectangle in virtual desktop coordinates.
    Region { bounds: PhysicalRect },
}

/// An explicitly selected local audio input for a recording.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AudioSource {
    /// A DirectShow microphone device name as reported by FFmpeg.
    Microphone { device: String },
    /// A WASAPI loopback or output device name as reported by FFmpeg.
    SystemAudio { device: String },
}

pub const MIN_RECORDING_AUDIO_GAIN_DB: i8 = -24;
pub const MAX_RECORDING_AUDIO_GAIN_DB: i8 = 24;

/// Clamps persisted or user-provided audio gain to the supported recording range.
pub fn normalize_audio_gain_db(gain_db: i8) -> i8 {
    gain_db.clamp(MIN_RECORDING_AUDIO_GAIN_DB, MAX_RECORDING_AUDIO_GAIN_DB)
}

/// Lists local audio inputs that can be selected without opening a recording session.
///
/// FFmpeg reports DirectShow devices on stderr and exits unsuccessfully after listing them,
/// so this intentionally does not use the normal successful-probe path.
pub fn discover_audio_sources() -> io::Result<Vec<AudioSource>> {
    discover_audio_sources_cancellable(&ProbeCancellation::default())
}

pub(crate) fn discover_audio_sources_cancellable(
    cancellation: &ProbeCancellation,
) -> io::Result<Vec<AudioSource>> {
    let capabilities = discover_cancellable(cancellation)?;
    Ok(discover_audio_inventory(&capabilities, cancellation)?.sources)
}

/// A read-only list of candidates, not evidence that any device can be opened.
struct AudioInventory {
    sources: Vec<AudioSource>,
    #[cfg(all(test, windows))]
    dshow_listing: Option<String>,
}

fn discover_audio_inventory(
    capabilities: &FfmpegCapabilities,
    cancellation: &ProbeCancellation,
) -> io::Result<AudioInventory> {
    let dshow_listing = if capabilities.supports_microphone_capture() {
        Some(run_listing_probe(
            capabilities.executable(),
            DSHOW_AUDIO_DEVICE_ARGUMENTS,
            cancellation,
        )?)
    } else {
        None
    };
    let mut sources = dshow_listing
        .as_deref()
        .into_iter()
        .flat_map(parse_dshow_audio_devices)
        .map(|device| AudioSource::Microphone { device })
        .collect::<Vec<_>>();
    if capabilities.supports_system_audio_capture() {
        // This is a backend capability and default endpoint candidate only.
        // FFmpeg has not opened or verified the endpoint.
        sources.push(AudioSource::SystemAudio {
            device: "default".to_owned(),
        });
    }
    cancellation.check()?;
    Ok(AudioInventory {
        sources,
        #[cfg(all(test, windows))]
        dshow_listing,
    })
}

/// Explicit local audio selection loaded without probing or opening a device.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordingAudioConfig {
    source: Option<AudioSource>,
}

impl RecordingAudioConfig {
    /// Reads one optional audio source. Configuring both inputs is rejected instead of mixing
    /// unrelated capture backends without an explicit product decision.
    pub fn from_environment() -> io::Result<Self> {
        let microphone = non_empty_environment(MICROPHONE_DEVICE_ENV);
        let system_audio = non_empty_environment(SYSTEM_AUDIO_DEVICE_ENV);
        let source = audio_source_from_config(microphone, system_audio)?;
        Ok(Self { source })
    }

    pub fn source(&self) -> Option<&AudioSource> {
        self.source.as_ref()
    }
}

/// A validated first-pass MP4 recording request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordingRequest {
    pub target: RecordingTarget,
    pub audio: Option<AudioSource>,
    /// Gain applied to the selected audio track; -24..=24 dB, or zero without an audio source.
    pub audio_gain_db: i8,
    pub frame_rate: u16,
    pub output: PathBuf,
}

/// An argument-vector command ready to launch without a shell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FfmpegCommand {
    executable: PathBuf,
    arguments: Vec<OsString>,
}

/// Observable lifecycle for one FFmpeg recording process.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RecordingState {
    #[default]
    Idle,
    Starting,
    Recording,
    Paused,
    Stopping,
    Failed,
}

/// Process-independent recording lifecycle with legal transition checks.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RecordingSession {
    state: RecordingState,
    request: Option<RecordingRequest>,
    failure: Option<String>,
}

impl RecordingSession {
    pub const fn state(&self) -> RecordingState {
        self.state
    }

    pub fn request(&self) -> Option<&RecordingRequest> {
        self.request.as_ref()
    }

    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Starts a session before the external process has confirmed that capture is live.
    pub fn begin(&mut self, request: RecordingRequest) -> io::Result<()> {
        self.require(RecordingState::Idle, "begin")?;
        validate_request(&request)?;
        self.request = Some(request);
        self.failure = None;
        self.state = RecordingState::Starting;
        Ok(())
    }

    /// Marks the process as producing a recording after FFmpeg starts successfully.
    pub fn mark_recording(&mut self) -> io::Result<()> {
        self.require(RecordingState::Starting, "mark recording")?;
        self.state = RecordingState::Recording;
        Ok(())
    }

    pub fn pause(&mut self) -> io::Result<()> {
        self.require(RecordingState::Recording, "pause")?;
        self.state = RecordingState::Paused;
        Ok(())
    }

    pub fn resume(&mut self) -> io::Result<()> {
        self.require(RecordingState::Paused, "resume")?;
        self.state = RecordingState::Recording;
        Ok(())
    }

    /// Enters the finalization state. The process owner should write [`graceful_stop_input`].
    pub fn request_stop(&mut self) -> io::Result<()> {
        if !matches!(
            self.state,
            RecordingState::Recording | RecordingState::Paused
        ) {
            return Err(invalid_recording_transition(self.state, "request stop"));
        }
        self.state = RecordingState::Stopping;
        Ok(())
    }

    /// Finalizes a normally stopped process and releases its request data.
    pub fn finish(&mut self) -> io::Result<()> {
        self.require(RecordingState::Stopping, "finish")?;
        *self = Self::default();
        Ok(())
    }

    /// Records a recoverable process failure without panicking the application.
    pub fn fail(&mut self, error: impl std::fmt::Display) -> io::Result<()> {
        if matches!(self.state, RecordingState::Idle | RecordingState::Failed) {
            return Err(invalid_recording_transition(self.state, "fail"));
        }
        self.failure = Some(error.to_string());
        self.state = RecordingState::Failed;
        Ok(())
    }

    /// Clears a completed failure before a new recording is started.
    pub fn reset(&mut self) -> io::Result<()> {
        self.require(RecordingState::Failed, "reset")?;
        *self = Self::default();
        Ok(())
    }

    fn require(&self, expected: RecordingState, operation: &'static str) -> io::Result<()> {
        if self.state == expected {
            Ok(())
        } else {
            Err(invalid_recording_transition(self.state, operation))
        }
    }
}

/// FFmpeg's documented interactive command for a normal, container-safe stop.
pub const fn graceful_stop_input() -> &'static [u8] {
    b"q\n"
}

impl FfmpegCommand {
    pub fn executable(&self) -> &Path {
        &self.executable
    }

    pub fn arguments(&self) -> &[OsString] {
        &self.arguments
    }

    pub fn into_command(self) -> Command {
        let mut command = Command::new(self.executable);
        command.args(self.arguments);
        command
    }
}

/// Completion data retained after an FFmpeg process has exited.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RecordingExit {
    pub success: bool,
    pub diagnostic: String,
}

/// Events emitted by a live recording worker for a UI or other caller to observe.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecordingEvent {
    Started,
    Paused,
    Resumed,
    Progress(RecordingProgress),
    Finished { output: PathBuf },
    Failed { message: String },
}

/// Authoritative result of a recording worker, independent of UI event delivery.
///
/// A failed result reports whether cleanup of the current staging file was
/// confirmed. A missing completion is never treated as a successful recording.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecordingCompletion {
    Published {
        output: PathBuf,
    },
    Abandoned {
        message: String,
        staging: PathBuf,
        staging_removed: bool,
        resources_released: bool,
    },
}

/// Monotonic worker-observation offsets from entry into the native session,
/// after the audio pipeline has been created. These are not capture/PTS clocks.
/// Equal offsets are valid; the observations do not imply a media timestamp.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeRecordingPhaseEvidence {
    pub input_prepared: Duration,
    pub child_spawned: Duration,
    pub audio_started: Duration,
    pub started_event_sent: Duration,
    /// First positive video-frame progress snapshot read by the worker.
    pub first_video_progress_observed: Duration,
    /// Worker observed the stop flag, not the caller's request timestamp.
    pub stop_observed: Duration,
    /// The stop request returned, not a native device-stop acknowledgement.
    pub audio_stop_request_returned: Duration,
    /// Both capture and pipe worker joins confirmed.
    pub audio_join_confirmed: Duration,
    /// Historical q observation; always None on the native EOF policy.
    pub graceful_stop_started: Option<Duration>,
    /// Direct child and owned output resources confirmed released. May precede audio join.
    pub child_exit_confirmed: Duration,
    pub final_progress_observed: Duration,
}

/// Observations from the explicitly authorized native audio path only.
/// Raw PCM and FFmpeg progress retain separate clock domains. These values
/// do not establish synchronized media timestamps.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeAudioRecordingEvidence {
    pub pcm_packets: u64,
    pub pcm_frames: u64,
    pub pcm_bytes: u64,
    pub pcm_timeline: flash_shot_infra_windows::audio_session::timeline::PcmTimelineEvidence,
    pub phase_timing: NativeRecordingPhaseEvidence,
    /// Last reported FFmpeg global progress when the stop flag was observed.
    /// It may be empty or stale; it is not a synchronized per-track timestamp.
    pub progress_at_stop: RecordingProgress,
    pub final_progress: RecordingProgress,
}

/// Handle for an isolated recording worker. Dropping it requests a normal FFmpeg stop.
pub struct RecordingControl {
    commands: Arc<RecordingCommands>,
    events: async_channel::Receiver<RecordingEvent>,
    target: RecordingTarget,
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl RecordingControl {
    pub fn request_stop(&self) -> io::Result<()> {
        self.commands.request_stop()
    }

    pub fn set_paused(&self, paused: bool) -> io::Result<()> {
        self.commands.set_paused(paused)
    }

    pub fn events(&self) -> async_channel::Receiver<RecordingEvent> {
        self.events.clone()
    }

    pub(crate) fn ui_events(&self) -> RecordingUiEvents {
        RecordingUiEvents {
            events: self.events(),
            wait: self.wait_handle(),
        }
    }

    #[cfg(feature = "dev-tools")]
    pub(crate) fn is_running_for_acceptance(&self) -> bool {
        self.commands.running.load(Ordering::Acquire)
    }

    /// Shares only the worker-completion capability, not the UI receiver.
    fn wait_handle(&self) -> RecordingWaitHandle {
        RecordingWaitHandle {
            commands: Arc::clone(&self.commands),
            worker: Arc::clone(&self.worker),
        }
    }

    /// Waits for the terminal result and actual thread exit, without consuming UI events.
    pub fn wait_for_completion(&mut self, timeout: Duration) -> io::Result<RecordingCompletion> {
        self.wait_handle().wait_for_completion(timeout)
    }

    /// Idempotently requests ordinary graceful Stop and waits for its result.
    /// A caller timing out must not assume the worker has stopped.
    pub fn stop_and_wait(&mut self, timeout: Duration) -> io::Result<RecordingCompletion> {
        self.commands.stop_requested.store(true, Ordering::Release);
        self.wait_for_completion(timeout)
    }

    /// Observations are available only after confirmed worker join and successful
    /// publication. Legacy recording, abandoned and in-flight sessions have none.
    #[cfg(any(windows, test))]
    pub fn native_audio_evidence(&self) -> io::Result<Option<NativeAudioRecordingEvidence>> {
        if !self.commands.worker_join_confirmed.load(Ordering::Acquire) {
            return Ok(None);
        }
        let completion = self
            .commands
            .completion
            .lock()
            .map_err(|_| io::Error::other("recording completion lock poisoned"))?;
        if !matches!(*completion, Some(RecordingCompletion::Published { .. })) {
            return Ok(None);
        }
        self.commands
            .native_audio_evidence
            .lock()
            .map(|evidence| *evidence)
            .map_err(|_| io::Error::other("native audio evidence lock poisoned"))
    }

    /// The immutable capture target accepted when this worker was started.
    pub const fn target(&self) -> &RecordingTarget {
        &self.target
    }
}

/// The shutdown coordinator can retain this handle even after the UI drops
/// a stale or completed RecordingControl. There is still only one join.
#[derive(Clone)]
struct RecordingWaitHandle {
    commands: Arc<RecordingCommands>,
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl RecordingWaitHandle {
    fn request_stop(&self) {
        self.commands.stop_requested.store(true, Ordering::Release);
    }

    fn wait_for_completion(&self, timeout: Duration) -> io::Result<RecordingCompletion> {
        let deadline = Instant::now().checked_add(timeout).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid recording completion deadline",
            )
        })?;
        let completion = self.commands.wait_for_completion(timeout)?;
        loop {
            {
                let mut worker = self
                    .worker
                    .lock()
                    .map_err(|_| io::Error::other("recording join lock poisoned"))?;
                match worker.as_ref() {
                    None => return Ok(completion),
                    Some(handle) if handle.is_finished() => {
                        // The thread has exited; join cannot wait for recording
                        // work. Serialize join so another waiter cannot race it.
                        worker
                            .take()
                            .expect("finished handle exists")
                            .join()
                            .map_err(|_| {
                                io::Error::other("recording worker panicked; cleanup not verified")
                            })?;
                        #[cfg(any(windows, test))]
                        self.commands
                            .worker_join_confirmed
                            .store(true, Ordering::Release);
                        return Ok(completion);
                    }
                    Some(_) => {}
                }
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(recording_completion_timeout());
            }
            thread::sleep(remaining.min(Duration::from_millis(2)));
        }
    }
}

/// The UI consumes only nonterminal updates from the lossy bounded queue.
/// Its terminal state is derived exactly once from the independent worker
/// receipt, even if a legacy terminal event was never enqueued.
pub(crate) struct RecordingUiEvents {
    events: async_channel::Receiver<RecordingEvent>,
    wait: RecordingWaitHandle,
}

impl RecordingUiEvents {
    pub(crate) fn belongs_to(&self, control: &RecordingControl) -> bool {
        Arc::ptr_eq(&self.wait.commands, &control.commands)
    }

    pub(crate) async fn next_update(&self) -> Option<RecordingEvent> {
        match self.events.recv().await {
            Ok(RecordingEvent::Finished { .. } | RecordingEvent::Failed { .. }) => None,
            Ok(event) => Some(event),
            Err(_) => {
                // A receiver can close while a worker is still recording.
                // Stop gracefully rather than lose control of a live worker.
                // If the worker already completed this is a harmless no-op.
                let _ = self.wait.commands.request_stop();
                None
            }
        }
    }

    /// Invoke only on a background executor after the lossy stream ends.
    /// Reuse the B6 completion cell and the existing overall observation
    /// budget; a missing receipt or thread exit becomes a visible failure.
    pub(crate) fn terminal_waiter(&self) -> impl FnOnce() -> RecordingEvent + Send + 'static {
        let wait = self.wait.clone();
        move || terminal_event_with_timeout(&wait, RECORDING_QUIT_WAIT)
    }
}

fn terminal_event_with_timeout(wait: &RecordingWaitHandle, timeout: Duration) -> RecordingEvent {
    match wait.wait_for_completion(timeout) {
        Ok(completion) => completion_event(&completion),
        Err(error) => RecordingEvent::Failed {
            message: error.to_string(),
        },
    }
}

fn completion_event(completion: &RecordingCompletion) -> RecordingEvent {
    match completion {
        RecordingCompletion::Published { output } => RecordingEvent::Finished {
            output: output.clone(),
        },
        RecordingCompletion::Abandoned { message, .. } => RecordingEvent::Failed {
            message: message.clone(),
        },
    }
}

impl Drop for RecordingControl {
    fn drop(&mut self) {
        let _ = self.commands.request_stop();
    }
}

const PAUSE_UNCHANGED: u8 = 0;
const PAUSE_RESUME: u8 = 1;
const PAUSE_PAUSE: u8 = 2;

/// Coalesces UI control changes into bounded shared state while keeping stop permanently visible.
struct RecordingCommands {
    running: AtomicBool,
    stop_requested: AtomicBool,
    pause_request: AtomicU8,
    pause_supported: bool,
    completion: Mutex<Option<RecordingCompletion>>,
    #[cfg(any(windows, test))]
    native_audio_evidence: Mutex<Option<NativeAudioRecordingEvidence>>,
    #[cfg(any(windows, test))]
    worker_join_confirmed: AtomicBool,
    completed: Condvar,
}

impl RecordingCommands {
    fn new() -> Self {
        Self {
            running: AtomicBool::new(true),
            stop_requested: AtomicBool::new(false),
            pause_request: AtomicU8::new(PAUSE_UNCHANGED),
            pause_supported: true,
            completion: Mutex::new(None),
            #[cfg(any(windows, test))]
            native_audio_evidence: Mutex::new(None),
            #[cfg(any(windows, test))]
            worker_join_confirmed: AtomicBool::new(false),
            completed: Condvar::new(),
        }
    }

    fn request_stop(&self) -> io::Result<()> {
        self.require_running()?;
        self.stop_requested.store(true, Ordering::Release);
        Ok(())
    }

    fn set_paused(&self, paused: bool) -> io::Result<()> {
        self.require_running()?;
        if !self.pause_supported {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "native audio recording pause requires timeline policy",
            ));
        }
        self.pause_request.store(
            if paused { PAUSE_PAUSE } else { PAUSE_RESUME },
            Ordering::Release,
        );
        Ok(())
    }

    fn stop_requested(&self) -> bool {
        self.stop_requested.load(Ordering::Acquire)
    }

    fn take_pause_request(&self) -> Option<bool> {
        match self.pause_request.swap(PAUSE_UNCHANGED, Ordering::AcqRel) {
            PAUSE_PAUSE => Some(true),
            PAUSE_RESUME => Some(false),
            _ => None,
        }
    }

    fn publish_completion(&self, outcome: RecordingCompletion) {
        let mut completion = self
            .completion
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if completion.is_none() {
            *completion = Some(outcome);
        }
        self.running.store(false, Ordering::Release);
        self.completed.notify_all();
    }

    fn wait_for_completion(&self, timeout: Duration) -> io::Result<RecordingCompletion> {
        let completion = self
            .completion
            .lock()
            .map_err(|_| io::Error::other("recording completion lock poisoned"))?;
        let (completion, _) = self
            .completed
            .wait_timeout_while(completion, timeout, |value| value.is_none())
            .map_err(|_| io::Error::other("recording completion lock poisoned"))?;
        completion.clone().ok_or_else(recording_completion_timeout)
    }

    fn require_running(&self) -> io::Result<()> {
        if self.running.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "recording worker is no longer running",
            ))
        }
    }
}

fn recording_completion_timeout() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "recording completion deadline exceeded; cleanup not yet confirmed",
    )
}

struct RecordingWorkerLifecycle {
    commands: Arc<RecordingCommands>,
    staging: PathBuf,
    reported: bool,
}

impl RecordingWorkerLifecycle {
    fn finish(mut self, completion: RecordingCompletion) {
        self.commands.publish_completion(completion);
        self.reported = true;
    }
}

impl Drop for RecordingWorkerLifecycle {
    fn drop(&mut self) {
        if !self.reported {
            // A panic or unexpected early exit must not masquerade as a
            // successful publication or confirmed cleanup.
            self.commands
                .publish_completion(RecordingCompletion::Abandoned {
                    message: "recording worker ended before reporting verified cleanup".to_owned(),
                    staging: self.staging.clone(),
                    staging_removed: false,
                    resources_released: false,
                });
        }
    }
}

/// Launches the FFmpeg process on a dedicated worker and returns non-blocking lifecycle events.
pub fn start_recording(
    capabilities: FfmpegCapabilities,
    mut request: RecordingRequest,
) -> io::Result<RecordingControl> {
    let output = request.output.clone();
    let staging_output = staging_recording_output_path(&output);
    request.output = staging_output.clone();
    let command = build_recording_command(&capabilities, &request)?;
    let target = request.target.clone();
    launch_recording_worker(command, output, staging_output, target)
}

fn launch_recording_worker(
    command: FfmpegCommand,
    output: PathBuf,
    staging_output: PathBuf,
    target: RecordingTarget,
) -> io::Result<RecordingControl> {
    let commands = Arc::new(RecordingCommands::new());
    let (event_tx, event_rx) = async_channel::bounded(32);
    let worker_commands = Arc::clone(&commands);
    let worker = std::thread::Builder::new()
        .name("flash-shot-recording".to_owned())
        .spawn(move || {
            recording_worker(
                command,
                output,
                staging_output,
                worker_commands,
                event_tx,
                GRACEFUL_STOP_TIMEOUT,
            )
        })
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("could not start recording worker: {error}"),
            )
        })?;
    Ok(RecordingControl {
        commands,
        events: event_rx,
        target,
        worker: Arc::new(Mutex::new(Some(worker))),
    })
}

/// Runs one recording process, turning process lifecycle changes into bounded UI events.
///
/// The worker owns all blocking waits and reports every terminal process outcome so the caller
/// can return to a retryable state without relying on a worker panic.
fn recording_worker(
    command: FfmpegCommand,
    output: PathBuf,
    staging_output: PathBuf,
    commands: Arc<RecordingCommands>,
    events: async_channel::Sender<RecordingEvent>,
    stop_timeout: Duration,
) {
    let lifecycle = RecordingWorkerLifecycle {
        commands: Arc::clone(&commands),
        staging: staging_output.clone(),
        reported: false,
    };
    let completion = record_to_completion(
        command,
        output,
        &staging_output,
        commands,
        &events,
        stop_timeout,
    );
    // Preserve the public best-effort event stream for non-UI callers.
    // The application UI consumes the independent authoritative receipt.
    #[cfg(feature = "dev-tools")]
    if std::env::var("FLASH_SHOT_DEV_TOOL").as_deref() == Ok("overlay-interaction-acceptance")
        && std::env::var("FLASH_SHOT_B7_DROP_LEGACY_TERMINAL").as_deref() == Ok("1")
    {
        let outcome = match &completion {
            RecordingCompletion::Published { .. } => "published",
            RecordingCompletion::Abandoned { .. } => "abandoned",
        };
        println!("B7_LEGACY_TERMINAL_SUPPRESSED outcome={outcome}");
        lifecycle.finish(completion);
        return;
    }
    let _ = events.try_send(completion_event(&completion));
    lifecycle.finish(completion);
}

fn record_to_completion(
    command: FfmpegCommand,
    output: PathBuf,
    staging_output: &Path,
    commands: Arc<RecordingCommands>,
    events: &async_channel::Sender<RecordingEvent>,
    stop_timeout: Duration,
) -> RecordingCompletion {
    if commands.stop_requested() {
        return abandon_recording(
            staging_output,
            "recording cancelled before process startup".to_owned(),
        );
    }
    #[cfg(feature = "dev-tools")]
    if consume_recording_start_failure_injection() {
        return abandon_recording(
            staging_output,
            "acceptance-injected recording startup failure".to_owned(),
        );
    }
    // The cleanup receipt survives all startup/worker Drop paths. Never
    // publish or remove staging while owned process resources are unconfirmed.
    let resources = Arc::new(AtomicBool::new(true));
    let process = match RecordingProcess::start_tracked(command, Arc::clone(&resources)) {
        Ok(process) => process,
        Err(error) => {
            return abandon_after_resources(staging_output, error.to_string(), &resources);
        }
    };
    if events.try_send(RecordingEvent::Started).is_err() {
        drop(process);
        return abandon_after_resources(
            staging_output,
            "recording start event could not be delivered".to_owned(),
            &resources,
        );
    }
    let outcome = run_recording_process(process, commands, events, stop_timeout);
    if !resources.load(Ordering::Acquire) {
        let message = match outcome {
            RecordingWorkerOutcome::Completed => {
                "recording completed but owned resources are unconfirmed".to_owned()
            }
            RecordingWorkerOutcome::Failed(message) => message,
        };
        return abandon_after_resources(staging_output, message, &resources);
    }
    match outcome {
        RecordingWorkerOutcome::Completed => {
            match publish_recording_output(staging_output, &output) {
                Ok(()) => RecordingCompletion::Published { output },
                Err(error) => abandon_recording(
                    staging_output,
                    format!("could not finalize recording output: {error}"),
                ),
            }
        }
        RecordingWorkerOutcome::Failed(message) => abandon_recording(staging_output, message),
    }
}

#[cfg(feature = "dev-tools")]
/// Consumes the opt-in one-shot fault used by the real recording retry acceptance scenario.
fn consume_recording_start_failure_injection() -> bool {
    std::env::var_os(RECORDING_START_FAILURE_ONCE_ENV).is_some()
        && !RECORDING_START_FAILURE_ONCE_CONSUMED.swap(true, Ordering::AcqRel)
}

/// The worker owns both pipes and the child. Drop performs bounded cleanup;
/// the caller checks the separate resource receipt before touching staging.
fn run_recording_process(
    mut process: RecordingProcess,
    commands: Arc<RecordingCommands>,
    events: &async_channel::Sender<RecordingEvent>,
    stop_timeout: Duration,
) -> RecordingWorkerOutcome {
    let mut last_progress = RecordingProgress::default();
    let mut paused = false;
    loop {
        if commands.stop_requested() {
            // A suspended FFmpeg cannot consume q or finalize the container.
            if paused && let Err(error) = process.set_paused(false) {
                return RecordingWorkerOutcome::Failed(format!(
                    "could not resume recording before stop: {error}"
                ));
            }
            match process.stop_gracefully(stop_timeout) {
                Ok(exit) if exit.success => {
                    if let Err(error) = emit_final_progress(&process, &mut last_progress, events) {
                        return RecordingWorkerOutcome::Failed(error.to_string());
                    }
                    return RecordingWorkerOutcome::Completed;
                }
                Ok(_) => {
                    unreachable!("successful recording exits are represented by RecordingExit")
                }
                Err(error) => {
                    return RecordingWorkerOutcome::Failed(error.to_string());
                }
            }
        }
        if let Some(requested_pause) = commands.take_pause_request()
            && requested_pause != paused
        {
            match process.set_paused(requested_pause) {
                Ok(()) => {
                    paused = requested_pause;
                    let _ = events.try_send(if paused {
                        RecordingEvent::Paused
                    } else {
                        RecordingEvent::Resumed
                    });
                }
                Err(error) => {
                    return RecordingWorkerOutcome::Failed(error.to_string());
                }
            }
        }
        match process.try_wait_for_exit() {
            Ok(Some(exit)) if exit.success => {
                if let Err(error) = emit_final_progress(&process, &mut last_progress, events) {
                    return RecordingWorkerOutcome::Failed(error.to_string());
                }
                return RecordingWorkerOutcome::Completed;
            }
            Ok(Some(exit)) => {
                let message = if exit.diagnostic.is_empty() {
                    "FFmpeg exited unsuccessfully".to_owned()
                } else {
                    format!("FFmpeg exited unsuccessfully: {}", exit.diagnostic)
                };
                return RecordingWorkerOutcome::Failed(message);
            }
            Err(error) => {
                return RecordingWorkerOutcome::Failed(error.to_string());
            }
            Ok(None) => {}
        }
        match process.progress() {
            Ok(progress) if progress != last_progress => {
                last_progress = progress;
                let _ = events.try_send(RecordingEvent::Progress(progress));
            }
            Ok(_) => {}
            Err(error) => {
                return RecordingWorkerOutcome::Failed(error.to_string());
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[derive(Debug)]
enum RecordingWorkerOutcome {
    Completed,
    Failed(String),
}

/// Uses a separate MP4 staging path so a failed FFmpeg process can never leave a partial final
/// recording or cause cleanup to remove a pre-existing user file.
fn staging_recording_output_path(output: &Path) -> PathBuf {
    let file_name = output
        .file_name()
        .unwrap_or_else(|| OsStr::new("recording.mp4"));
    let mut staging_name = OsString::from(".");
    staging_name.push(file_name);
    staging_name.push(".part-");
    staging_name.push(uuid::Uuid::now_v7().to_string());
    staging_name.push(".mp4");
    output.with_file_name(staging_name)
}

/// Publishes a completed staging file without replacing a file that appeared at the requested
/// final path while FFmpeg was running.
fn publish_recording_output(staging: &Path, output: &Path) -> io::Result<()> {
    if output.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("recording output already exists: {}", output.display()),
        ));
    }
    std::fs::rename(staging, output)
}

/// Removes only the current recording's staging file; a missing file means FFmpeg never wrote it.
fn cleanup_partial_recording_output(staging: &Path) -> io::Result<()> {
    match std::fs::remove_file(staging) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// Preserve the staging path if the child/owned group is not confirmed gone.
fn abandon_after_resources(
    staging: &Path,
    message: String,
    resources: &AtomicBool,
) -> RecordingCompletion {
    if resources.load(Ordering::Acquire) {
        return abandon_recording(staging, message);
    }
    RecordingCompletion::Abandoned {
        message: format!("{message}; recording process cleanup unconfirmed; staging retained"),
        staging: staging.to_owned(),
        staging_removed: false,
        resources_released: false,
    }
}

/// Cleans only the current staging file and retains the cleanup result.
fn abandon_recording(staging: &Path, message: String) -> RecordingCompletion {
    let (message, staging_removed) = match cleanup_partial_recording_output(staging) {
        Ok(()) => (message, true),
        Err(error) => {
            log::warn!(target: "flash_shot::recording",
                "recording output cleanup failed: path={} error={error}", staging.display());
            (
                format!("{message}; partial recording cleanup failed: {error}"),
                false,
            )
        }
    };
    RecordingCompletion::Abandoned {
        message,
        staging: staging.to_owned(),
        staging_removed,
        resources_released: true,
    }
}

/// Publishes the last FFmpeg progress snapshot after the child has been fully reaped.
fn emit_final_progress(
    process: &RecordingProcess,
    last_progress: &mut RecordingProgress,
    events: &async_channel::Sender<RecordingEvent>,
) -> io::Result<()> {
    let progress = process.progress()?;
    if progress != *last_progress {
        *last_progress = progress;
        let _ = events.try_send(RecordingEvent::Progress(progress));
    }
    Ok(())
}

/// The latest machine-readable progress information emitted by FFmpeg's `-progress` pipe.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RecordingProgress {
    /// Encoded output timestamp in microseconds, when FFmpeg has reported one.
    pub output_time_us: Option<u64>,
    /// Total encoded video frames, when reported by FFmpeg.
    pub frame: Option<u64>,
    /// `true` only after FFmpeg emits `progress=end`.
    pub finished: bool,
}

/// Incrementally consumes line-oriented FFmpeg `-progress pipe:1` output.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProgressParser {
    pending: String,
    progress: RecordingProgress,
}

impl ProgressParser {
    pub fn progress(&self) -> RecordingProgress {
        self.progress
    }

    /// Pushes any bytes received from stdout and returns a snapshot when a progress block ends.
    pub fn push(&mut self, bytes: &[u8]) -> Option<RecordingProgress> {
        self.pending.push_str(&String::from_utf8_lossy(bytes));
        let mut completed = None;
        while let Some(newline) = self.pending.find('\n') {
            let line = self.pending[..newline].trim_end_matches('\r').to_owned();
            self.pending.drain(..=newline);
            if let Some(progress) = self.consume_line(&line) {
                completed = Some(progress);
            }
        }
        completed
    }

    /// Treats any partial final line as a complete line after stdout closes.
    pub fn finish(&mut self) -> Option<RecordingProgress> {
        if self.pending.is_empty() {
            return None;
        }
        let line = std::mem::take(&mut self.pending);
        self.consume_line(line.trim_end_matches('\r'))
    }

    fn consume_line(&mut self, line: &str) -> Option<RecordingProgress> {
        let (key, value) = line.split_once('=')?;
        let key = key.trim();
        let value = value.trim();
        match key {
            "out_time_us" => self.progress.output_time_us = value.parse().ok(),
            "frame" => self.progress.frame = value.parse().ok(),
            "progress" if value == "end" => {
                self.progress.finished = true;
                return Some(self.progress);
            }
            "progress" if value == "continue" => return Some(self.progress),
            _ => {}
        }
        None
    }
}

/// Owns a single FFmpeg child and both output pipes on the recording worker.
/// There are no detached reader threads, nor a join that waits on inherited
/// pipe handles after the direct child exits.
pub struct RecordingProcess {
    child: Option<Child>,
    process_group: ProcessGroup,
    stdin: Option<ChildStdin>,
    stdout: Option<ChildStdout>,
    stderr: Option<ChildStderr>,
    parser: ProgressParser,
    progress: RecordingProgress,
    diagnostics: Vec<u8>,
    resources: Arc<AtomicBool>,
    released: bool,
}

/// Bound polling after requesting termination, and confirm the owned Job
/// Object has no active processes. On non-Windows the existing platform
/// stub tracks only the direct child (device-free tests).
fn terminate_recording_child(child: &mut Option<Child>, group: &ProcessGroup) -> io::Result<()> {
    let deadline = Instant::now() + RECORDING_REAP_TIMEOUT;
    let _ = group.terminate();
    if let Some(process) = child.as_mut() {
        let _ = process.kill();
        loop {
            if process.try_wait()?.is_some() {
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "recording child reap deadline exceeded",
                ));
            }
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
        child.take();
    }
    group.wait_for_empty(deadline.saturating_duration_since(Instant::now()))
}

fn note_unconfirmed_cleanup(resources: &AtomicBool, error: &io::Error) {
    resources.store(false, Ordering::Release);
    log::error!(target: "flash_shot::recording", "recording_resource_cleanup_unconfirmed error={error}");
}

/// Owns the child and Job Object while startup is still fallible.
struct StartupChildCleanup {
    child: Option<Child>,
    process_group: Option<ProcessGroup>,
    resources: Arc<AtomicBool>,
}

impl StartupChildCleanup {
    fn new(child: Child, process_group: ProcessGroup, resources: Arc<AtomicBool>) -> Self {
        Self {
            child: Some(child),
            process_group: Some(process_group),
            resources,
        }
    }

    fn assign(&self) -> io::Result<()> {
        let process_group = self.process_group.as_ref().ok_or_else(|| {
            io::Error::other("recording Job Object is unavailable during startup")
        })?;
        let child = self
            .child
            .as_ref()
            .ok_or_else(|| io::Error::other("recording child is unavailable during startup"))?;
        process_group.assign(child)
    }

    fn child_mut(&mut self) -> &mut Child {
        self.child
            .as_mut()
            .expect("startup cleanup guard must own its child")
    }

    fn into_parts(mut self) -> (Child, ProcessGroup) {
        (
            self.child
                .take()
                .expect("startup cleanup guard must own its child"),
            self.process_group
                .take()
                .expect("startup cleanup guard must own its Job Object"),
        )
    }
}

impl Drop for StartupChildCleanup {
    fn drop(&mut self) {
        if self.child.is_some()
            && let Some(group) = self.process_group.as_ref()
            && let Err(error) = terminate_recording_child(&mut self.child, group)
        {
            note_unconfirmed_cleanup(&self.resources, &error);
        }
    }
}

impl RecordingProcess {
    /// Starts FFmpeg with exclusively owned, pollable output pipes.
    pub fn start(command: FfmpegCommand) -> io::Result<Self> {
        Self::start_tracked(command, Arc::new(AtomicBool::new(true)))
    }

    fn start_tracked(command: FfmpegCommand, resources: Arc<AtomicBool>) -> io::Result<Self> {
        Self::start_command(command.into_command(), resources)
    }

    fn start_command(mut command: Command, resources: Arc<AtomicBool>) -> io::Result<Self> {
        let process_group = ProcessGroup::create()?;
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                io::Error::new(error.kind(), format!("could not start FFmpeg: {error}"))
            })?;
        let mut startup = StartupChildCleanup::new(child, process_group, Arc::clone(&resources));
        startup.assign()?;
        let stdin = startup.child_mut().stdin.take().ok_or_else(|| {
            io::Error::other("FFmpeg control input pipe was not available after startup")
        })?;
        let stdout = startup.child_mut().stdout.take().ok_or_else(|| {
            io::Error::other("FFmpeg progress output pipe was not available after startup")
        })?;
        let stderr = startup.child_mut().stderr.take().ok_or_else(|| {
            io::Error::other("FFmpeg diagnostic pipe was not available after startup")
        })?;
        pipes::prepare(&stdout)?;
        pipes::prepare(&stderr)?;
        let (child, process_group) = startup.into_parts();
        Ok(Self {
            child: Some(child),
            process_group,
            stdin: Some(stdin),
            stdout: Some(stdout),
            stderr: Some(stderr),
            parser: ProgressParser::default(),
            progress: RecordingProgress::default(),
            diagnostics: Vec::new(),
            resources,
            released: false,
        })
    }

    /// One fair, bounded drain batch. A continuously productive stream
    /// cannot prevent the worker from checking process/control state.
    fn drain_batch(&mut self) -> io::Result<()> {
        let mut buffer = [0_u8; RECORDING_DRAIN_CHUNK];
        for _ in 0..RECORDING_DRAIN_TURNS {
            let mut progressed = false;
            if let Some(stdout) = self.stdout.as_mut() {
                match pipes::read(stdout, &mut buffer)? {
                    PipeRead::Pending => {}
                    PipeRead::Closed => {
                        self.stdout.take();
                        self.parser.finish();
                        self.progress = self.parser.progress();
                        progressed = true;
                    }
                    PipeRead::Bytes(n) => {
                        if let Some(snapshot) = self.parser.push(&buffer[..n]) {
                            self.progress = snapshot;
                        }
                        if self.parser.pending.len() > MAX_PROGRESS_PENDING_BYTES {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "FFmpeg progress line exceeded retention limit",
                            ));
                        }
                        progressed = true;
                    }
                }
            }
            if let Some(stderr) = self.stderr.as_mut() {
                match pipes::read(stderr, &mut buffer)? {
                    PipeRead::Pending => {}
                    PipeRead::Closed => {
                        self.stderr.take();
                        progressed = true;
                    }
                    PipeRead::Bytes(n) => {
                        retain_diagnostics(&mut self.diagnostics, &buffer[..n]);
                        progressed = true;
                    }
                }
            }
            if !progressed {
                break;
            }
        }
        Ok(())
    }

    /// Return the last completed progress snapshot from this worker's drain.
    pub fn progress(&self) -> io::Result<RecordingProgress> {
        Ok(self.progress)
    }

    pub fn set_paused(&self, paused: bool) -> io::Result<()> {
        let child = self
            .child
            .as_ref()
            .ok_or_else(|| io::Error::other("recording process has already been reaped"))?;
        set_paused(child.id(), paused)
    }

    /// Natural recording duration is caller-controlled. Always drain both
    /// streams while waiting; final EOF observation is independently bounded.
    pub fn wait_for_exit(&mut self) -> io::Result<RecordingExit> {
        loop {
            if let Some(exit) = self.try_wait_for_exit()? {
                return Ok(exit);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn try_wait_for_exit(&mut self) -> io::Result<Option<RecordingExit>> {
        self.drain_batch()?;
        let child = self
            .child
            .as_mut()
            .ok_or_else(|| io::Error::other("recording process has already been reaped"))?;
        let Some(status) = child.try_wait()? else {
            return Ok(None);
        };
        self.child.take();
        self.stdin.take();
        self.complete(status).map(Some)
    }

    /// Request graceful FFmpeg finalization. A timeout does not masquerade
    /// as a clean exit: perform bounded forced cleanup and retain its result.
    pub fn stop_gracefully(&mut self, timeout: Duration) -> io::Result<RecordingExit> {
        let deadline = Instant::now().checked_add(timeout).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid recording stop deadline",
            )
        })?;
        let stdin = self
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("recording process control input is unavailable"))?;
        write_graceful_stop(stdin)?;
        loop {
            if let Some(exit) = self.try_wait_for_exit()? {
                return Ok(exit);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.force_cleanup()?;
                let diagnostic = String::from_utf8_lossy(&self.diagnostics);
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!(
                        "FFmpeg did not stop within {} ms and was terminated{}",
                        timeout.as_millis(),
                        diagnostic_suffix(&diagnostic)
                    ),
                ));
            }
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    }

    fn complete(&mut self, status: ExitStatus) -> io::Result<RecordingExit> {
        // Reaping the direct child does not prove the pipe writers or owned
        // descendants are gone. Never wait unboundedly for their EOF.
        let deadline = Instant::now() + RECORDING_EOF_TIMEOUT;
        while self.stdout.is_some() || self.stderr.is_some() {
            self.drain_batch()?;
            if self.stdout.is_none() && self.stderr.is_none() {
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.force_cleanup()?;
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "FFmpeg exited but output pipes did not reach EOF; recording abandoned",
                ));
            }
            thread::sleep(remaining.min(Duration::from_millis(2)));
        }
        if let Err(error) = self
            .process_group
            .wait_for_empty(deadline.saturating_duration_since(Instant::now()))
        {
            self.force_cleanup()?;
            return Err(io::Error::other(format!(
                "FFmpeg exited but its owned process group was not empty: {error}"
            )));
        }
        self.released = true;
        let diagnostic = String::from_utf8_lossy(&self.diagnostics).trim().to_owned();
        if status.success() {
            Ok(RecordingExit {
                success: true,
                diagnostic,
            })
        } else {
            Err(io::Error::other(format!(
                "FFmpeg exited with {status}{}",
                diagnostic_suffix(&diagnostic)
            )))
        }
    }

    fn force_cleanup(&mut self) -> io::Result<()> {
        self.stdin.take();
        self.stdout.take();
        self.stderr.take();
        if self.released {
            return Ok(());
        }
        // One bounded attempt, even if the caller later drops this process.
        // A failed receipt stays unconfirmed; do not add another hidden wait.
        self.released = true;
        match terminate_recording_child(&mut self.child, &self.process_group) {
            Ok(()) => Ok(()),
            Err(error) => {
                note_unconfirmed_cleanup(&self.resources, &error);
                Err(error)
            }
        }
    }
}

impl Drop for RecordingProcess {
    fn drop(&mut self) {
        let _ = self.force_cleanup();
    }
}

fn write_graceful_stop(mut stdin: ChildStdin) -> io::Result<()> {
    stdin.write_all(graceful_stop_input())?;
    stdin.flush()
}

fn retain_diagnostics(retained: &mut Vec<u8>, bytes: &[u8]) {
    if bytes.len() >= MAX_DIAGNOSTIC_BYTES {
        retained.clear();
        retained.extend_from_slice(&bytes[bytes.len() - MAX_DIAGNOSTIC_BYTES..]);
        return;
    }
    let overflow = retained
        .len()
        .saturating_add(bytes.len())
        .saturating_sub(MAX_DIAGNOSTIC_BYTES);
    if overflow > 0 {
        retained.drain(..overflow);
    }
    retained.extend_from_slice(bytes);
}

#[cfg(test)]
fn read_bounded_diagnostics(mut stderr: impl std::io::Read) -> io::Result<Vec<u8>> {
    let mut retained = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let read = stderr.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        retain_diagnostics(&mut retained, &buffer[..read]);
    }
    Ok(retained)
}

fn diagnostic_suffix(diagnostic: &str) -> String {
    last_diagnostic_line(diagnostic)
        .map(|line| format!(": {line}"))
        .unwrap_or_default()
}

/// Builds a shell-free FFmpeg command for a display, window, or region recording.
///
/// This only validates intent and arguments. Process lifecycle, audio selection, progress, and
/// cleanup stay in the upcoming recording-session boundary.
pub fn build_recording_command(
    capabilities: &FfmpegCapabilities,
    request: &RecordingRequest,
) -> io::Result<FfmpegCommand> {
    build_recording_command_with_native_input(capabilities, request, None)
}

fn build_recording_command_with_native_input(
    capabilities: &FfmpegCapabilities,
    request: &RecordingRequest,
    native_input: Option<Vec<OsString>>,
) -> io::Result<FfmpegCommand> {
    validate_request(request)?;
    let using_native = native_input.is_some();
    if using_native
        && (!matches!(request.audio, Some(AudioSource::SystemAudio { .. }))
            || request.audio_gain_db != 0)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "native PCM input requires explicit zero-gain system audio",
        ));
    }
    let bounds = match &request.target {
        RecordingTarget::Display { bounds }
        | RecordingTarget::Window { bounds, .. }
        | RecordingTarget::Region { bounds } => *bounds,
    };
    let mut arguments = vec![
        OsString::from("-hide_banner"),
        OsString::from("-n"),
        OsString::from("-nostats"),
        OsString::from("-progress"),
        OsString::from("pipe:1"),
    ];
    match &request.target {
        RecordingTarget::Display { bounds } | RecordingTarget::Region { bounds } => {
            let input = desktop_input(capabilities, *bounds, request.frame_rate)?;
            arguments.extend(input);
        }
        RecordingTarget::Window { bounds, .. } => {
            let input = desktop_input(capabilities, *bounds, request.frame_rate)?;
            arguments.extend(input);
        }
    }
    let has_audio = if let Some(input) = native_input {
        arguments.extend(input);
        arguments.extend(["-map", "0:v:0", "-map", "1:a:0"].map(OsString::from));
        true
    } else if let Some(audio) = &request.audio {
        arguments.extend(audio_input(capabilities, audio)?);
        true
    } else {
        false
    };
    if has_audio && request.audio_gain_db != 0 {
        arguments.extend([
            OsString::from("-af"),
            OsString::from(format!("volume={}dB", request.audio_gain_db)),
        ]);
    }
    if h264_padding_required(bounds) {
        arguments.extend([
            OsString::from("-vf"),
            OsString::from("pad=ceil(iw/2)*2:ceil(ih/2)*2"),
        ]);
    }
    arguments.extend([
        OsString::from("-c:v"),
        OsString::from("libx264"),
        OsString::from("-pix_fmt"),
        OsString::from("yuv420p"),
        OsString::from("-movflags"),
        OsString::from("+faststart"),
    ]);
    if has_audio {
        arguments.extend([OsString::from("-c:a"), OsString::from("aac")]);
    }
    if using_native {
        // Only the explicitly authorized raw PCM route terminates on audio EOF.
        // Disable x264 buffering and interactive stdin: no immediate q fallback.
        arguments.extend(["-tune", "zerolatency", "-shortest", "-nostdin"].map(OsString::from));
    }
    arguments.push(request.output.as_os_str().to_owned());
    Ok(FfmpegCommand {
        executable: capabilities.executable.clone(),
        arguments,
    })
}

fn audio_input(
    capabilities: &FfmpegCapabilities,
    audio: &AudioSource,
) -> io::Result<Vec<OsString>> {
    match audio {
        AudioSource::Microphone { device } => {
            if !capabilities.supports_microphone_capture() {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "FFmpeg does not support microphone capture (dshow unavailable)",
                ));
            }
            Ok(vec![
                OsString::from("-f"),
                OsString::from("dshow"),
                OsString::from("-i"),
                OsString::from(format!("audio={device}")),
            ])
        }
        AudioSource::SystemAudio { device } => {
            if !capabilities.supports_system_audio_capture() {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "FFmpeg does not support Windows system audio capture (wasapi unavailable)",
                ));
            }
            Ok(vec![
                OsString::from("-f"),
                OsString::from("wasapi"),
                OsString::from("-i"),
                OsString::from(device),
            ])
        }
    }
}

fn desktop_input(
    capabilities: &FfmpegCapabilities,
    bounds: PhysicalRect,
    frame_rate: u16,
) -> io::Result<Vec<OsString>> {
    validate_capture_bounds(bounds)?;
    let input = if capabilities.supports_input("ddagrab") {
        "ddagrab"
    } else if capabilities.supports_input("gdigrab") {
        "gdigrab"
    } else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "FFmpeg does not support Windows display capture (ddagrab or gdigrab unavailable)",
        ));
    };
    Ok(vec![
        OsString::from("-f"),
        OsString::from(input),
        OsString::from("-framerate"),
        OsString::from(frame_rate.to_string()),
        OsString::from("-offset_x"),
        OsString::from(bounds.left.to_string()),
        OsString::from("-offset_y"),
        OsString::from(bounds.top.to_string()),
        OsString::from("-video_size"),
        OsString::from(format!("{}x{}", bounds.width(), bounds.height())),
        OsString::from("-i"),
        OsString::from("desktop"),
    ])
}

/// Rejects invalid desktop rectangles before their signed coordinates reach FFmpeg arguments.
fn validate_capture_bounds(bounds: PhysicalRect) -> io::Result<()> {
    let width = i64::from(bounds.right) - i64::from(bounds.left);
    let height = i64::from(bounds.bottom) - i64::from(bounds.top);
    if width < 2 || height < 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "recording bounds must use increasing coordinates and be at least 2x2 physical pixels",
        ));
    }
    Ok(())
}

/// Pads odd desktop extents instead of dropping the user's final row or column for yuv420p.
fn h264_padding_required(bounds: PhysicalRect) -> bool {
    let width = i64::from(bounds.right) - i64::from(bounds.left);
    let height = i64::from(bounds.bottom) - i64::from(bounds.top);
    width % 2 != 0 || height % 2 != 0
}

fn validate_request(request: &RecordingRequest) -> io::Result<()> {
    if !(1..=240).contains(&request.frame_rate) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "recording frame rate must be between 1 and 240",
        ));
    }
    if request
        .output
        .extension()
        .is_none_or(|extension| !extension.eq_ignore_ascii_case("mp4"))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "recording output must use an .mp4 extension",
        ));
    }
    if !(MIN_RECORDING_AUDIO_GAIN_DB..=MAX_RECORDING_AUDIO_GAIN_DB).contains(&request.audio_gain_db)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "recording audio gain must be between -24 and +24 dB",
        ));
    }
    if request.audio.is_none() && request.audio_gain_db != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "recording audio gain requires an audio source",
        ));
    }
    match &request.target {
        RecordingTarget::Display { bounds }
        | RecordingTarget::Region { bounds }
        | RecordingTarget::Window { bounds, .. } => {
            validate_capture_bounds(*bounds)?;
        }
    }
    if let RecordingTarget::Window { title, .. } = &request.target
        && title.trim().is_empty()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "recording window title must not be empty",
        ));
    }
    if request
        .audio
        .as_ref()
        .is_some_and(|audio| audio_device_name(audio).trim().is_empty())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "recording audio device name must not be empty",
        ));
    }
    Ok(())
}

fn audio_device_name(audio: &AudioSource) -> &str {
    match audio {
        AudioSource::Microphone { device } | AudioSource::SystemAudio { device } => device,
    }
}

fn invalid_recording_transition(state: RecordingState, operation: &'static str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("cannot {operation} recording while session is {state:?}"),
    )
}

/// Locates FFmpeg from an explicit environment override or the process PATH, then probes it.
pub fn discover() -> io::Result<FfmpegCapabilities> {
    discover_cancellable(&ProbeCancellation::default())
}

pub(crate) fn discover_cancellable(
    cancellation: &ProbeCancellation,
) -> io::Result<FfmpegCapabilities> {
    let executable = executable_from(env::var_os(FFMPEG_PATH_ENV));
    let version_output = run_probe(&executable, VERSION_ARGUMENTS, cancellation)?;
    let format_output = run_probe(&executable, FORMAT_ARGUMENTS, cancellation)?;
    let device_output = run_probe(&executable, DEVICE_ARGUMENTS, cancellation)?;
    cancellation.check()?;

    let version = parse_version(&combined_output(&version_output)).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "FFmpeg did not report a recognizable version",
        )
    })?;
    let mut input_formats = parse_input_formats(&combined_output(&format_output));
    for device in parse_input_formats(&combined_output(&device_output)) {
        if !input_formats.contains(&device) {
            input_formats.push(device);
        }
    }
    input_formats.sort_unstable();

    Ok(FfmpegCapabilities {
        executable: PathBuf::from(executable),
        version,
        input_formats,
    })
}

fn executable_from(configured: Option<OsString>) -> OsString {
    configured
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| OsString::from("ffmpeg"))
}

fn non_empty_environment(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.trim().is_empty())
}

fn audio_source_from_config(
    microphone: Option<String>,
    system_audio: Option<String>,
) -> io::Result<Option<AudioSource>> {
    match (microphone, system_audio) {
        (Some(_), Some(_)) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "configure either a recording microphone or system audio device, not both",
        )),
        (Some(device), None) => Ok(Some(AudioSource::Microphone { device })),
        (None, Some(device)) => Ok(Some(AudioSource::SystemAudio { device })),
        (None, None) => Ok(None),
    }
}

fn run_probe(
    executable: &OsStr,
    arguments: &[&str],
    cancellation: &ProbeCancellation,
) -> io::Result<Output> {
    require_probe_success(
        run_probe_output(executable, arguments, cancellation)?,
        arguments,
    )
}

fn require_probe_success(output: Output, arguments: &[&str]) -> io::Result<Output> {
    if output.status.success() {
        return Ok(output);
    }

    Err(io::Error::other(format!(
        "FFmpeg probe {} exited with {}{}",
        arguments.join(" "),
        output.status,
        first_diagnostic_line(&combined_output(&output))
            .map(|line| format!(": {line}"))
            .unwrap_or_default(),
    )))
}

fn run_listing_probe(
    executable: &Path,
    arguments: &[&str],
    cancellation: &ProbeCancellation,
) -> io::Result<String> {
    // DirectShow may return nonzero after a successful read-only listing.
    // Preserve the complete stdout/stderr; do not discard the listing.
    Ok(combined_output(&run_probe_output(
        executable.as_os_str(),
        arguments,
        cancellation,
    )?))
}

fn run_probe_output(
    executable: &OsStr,
    arguments: &[&str],
    cancellation: &ProbeCancellation,
) -> io::Result<Output> {
    let mut command = Command::new(executable);
    command.args(arguments);
    #[cfg(all(windows, feature = "dev-tools"))]
    if match bounded_probe::native_probe_quit_phase().as_deref() {
        Some("support") => arguments == VERSION_ARGUMENTS,
        Some("audio") => arguments == DSHOW_AUDIO_DEVICE_ARGUMENTS,
        _ => false,
    } {
        // Keep a real FFmpeg child in the production bounded executor long
        // enough to observe cancellation deterministically. No screen/audio
        // device or output file is opened. The existing command deadline
        // still applies. The audio path first discovers actual capabilities.
        command = Command::new(executable);
        command.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-re",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=16x16:rate=1",
            "-t",
            "60",
            "-an",
            "-f",
            "null",
            "-",
        ]);
    }
    run_probe_command(&mut command, FFMPEG_PROBE_TIMEOUT, cancellation).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            io::Error::new(
                error.kind(),
                format!(
                    "could not start FFmpeg '{}': {error}",
                    executable.to_string_lossy()
                ),
            )
        } else {
            error
        }
    })
}

fn run_probe_command(
    command: &mut Command,
    timeout: Duration,
    cancellation: &ProbeCancellation,
) -> io::Result<Output> {
    bounded_probe::run_limited(
        ProbeKind::Ffmpeg,
        command,
        timeout,
        FFMPEG_PROBE_LIMITS,
        cancellation,
    )
}

fn combined_output(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !text.is_empty() && !text.ends_with('\n') && !output.stderr.is_empty() {
        text.push('\n');
    }
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text
}

fn parse_version(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("ffmpeg version "))
        .map(str::to_owned)
        .filter(|version| !version.is_empty())
}

fn parse_input_formats(output: &str) -> Vec<String> {
    let mut inputs = Vec::new();
    for line in output.lines() {
        let mut fields = line.split_whitespace();
        let Some(flags) = fields.next() else {
            continue;
        };
        if !flags.contains('D') {
            continue;
        }
        let Some(name) = fields.next() else {
            continue;
        };
        for input in name
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty() && *name != "=")
        {
            let input = input.to_ascii_lowercase();
            if !inputs.contains(&input) {
                inputs.push(input);
            }
        }
    }
    inputs
}

fn parse_dshow_audio_devices(output: &str) -> Vec<String> {
    let mut devices = Vec::new();
    let mut in_audio_section = false;
    for line in output.lines() {
        // Accept only DirectShow diagnostics, never a quoted device name in
        // another component's error message.
        let Some((prefix, message)) = line.trim().split_once(']') else {
            continue;
        };
        // The dedicated command opens only the DirectShow input listing.
        // New FFmpeg builds can label diagnostics with the first input context.
        // Require an explicit type tag for that context (no legacy inheritance).
        let directshow = prefix.starts_with("[dshow @ ");
        if !directshow && !prefix.starts_with("[in#0 @ ") {
            continue;
        }
        let message = message.trim();
        if directshow && message.starts_with("DirectShow audio devices") {
            in_audio_section = true;
            continue;
        }
        if directshow && message.starts_with("DirectShow video devices") {
            in_audio_section = false;
            continue;
        }
        // Older FFmpeg lists quoted names under a section. Newer versions
        // tag each entry explicitly. An explicit type overrides section state.
        // Alternative names and other diagnostic lines do not start with a quote.
        let Some(quoted) = message.strip_prefix('"') else {
            continue;
        };
        let Some((name, suffix)) = quoted.rsplit_once('"') else {
            continue;
        };
        let is_audio = match suffix.trim() {
            "(audio)" => true,
            "" => directshow && in_audio_section,
            _ => false,
        };
        if is_audio && !name.trim().is_empty() && !devices.iter().any(|device| device == name) {
            devices.push(name.to_owned());
        }
    }
    devices
}

fn first_diagnostic_line(output: &str) -> Option<&str> {
    output.lines().map(str::trim).find(|line| !line.is_empty())
}

/// Selects the final non-empty FFmpeg line, where encoder and output failures are reported.
fn last_diagnostic_line(output: &str) -> Option<&str> {
    output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{
        AudioSource, DEVICE_ARGUMENTS, FFMPEG_PROBE_TIMEOUT, FORMAT_ARGUMENTS, FfmpegCapabilities,
        FfmpegCommand, GRACEFUL_STOP_TIMEOUT, MAX_DIAGNOSTIC_BYTES, ProgressParser,
        RecordingAudioConfig, RecordingCommands, RecordingEvent, RecordingRequest,
        RecordingSession, RecordingState, RecordingTarget, VERSION_ARGUMENTS,
        audio_source_from_config, build_recording_command, cleanup_partial_recording_output,
        diagnostic_suffix, executable_from, first_diagnostic_line, graceful_stop_input,
        last_diagnostic_line, parse_dshow_audio_devices, parse_input_formats, parse_version,
        publish_recording_output, read_bounded_diagnostics, recording_worker,
        staging_recording_output_path,
    };
    #[cfg(windows)]
    use super::{RecordingProcess, RecordingProgress, StartupChildCleanup};
    use crate::domain::geometry::PhysicalRect;
    use std::{ffi::OsString, io::Cursor, path::PathBuf, sync::Arc, time::Duration};

    #[cfg(windows)]
    use std::process::{Command, Stdio};

    const FORMATS: &str = "\
 File formats:\n\
  D  =                 Demuxing supported\n\
  D  ddagrab          Windows Desktop Duplication API\n\
  D  gdigrab          GDI API Windows frame grabber\n\
  D  dshow            DirectShow capture\n\
 DE png_pipe          PNG pipe\n\
";

    const DSHOW_DEVICES: &str = "\
[dshow @ 000001] DirectShow video devices (some header)\n\
[dshow @ 000001]  \"Camera\"\n\
[dshow @ 000001] DirectShow audio devices\n\
[dshow @ 000001]  \"Microphone (USB Audio)\"\n\
[dshow @ 000001]     Alternative name \"@device_cm_{abc}\"\n\
[dshow @ 000001]  \"Microphone (USB Audio)\"\n\
[dshow @ 000001]  \"Line In\"\n\
";

    #[test]
    fn ffmpeg_probes_have_a_bounded_timeout() {
        assert_eq!(FFMPEG_PROBE_TIMEOUT, Duration::from_secs(10));
    }

    #[test]
    fn probe_arguments_are_read_only_and_hide_banner_noise() {
        assert_eq!(VERSION_ARGUMENTS, ["-hide_banner", "-version"]);
        assert_eq!(FORMAT_ARGUMENTS, ["-hide_banner", "-formats"]);
        assert_eq!(DEVICE_ARGUMENTS, ["-hide_banner", "-devices"]);
    }

    #[test]
    fn recording_controls_coalesce_pause_changes_without_losing_stop() {
        let commands = RecordingCommands::new();

        commands.set_paused(true).unwrap();
        commands.set_paused(false).unwrap();
        commands.request_stop().unwrap();

        assert_eq!(commands.take_pause_request(), Some(false));
        assert_eq!(commands.take_pause_request(), None);
        assert!(commands.stop_requested());
    }

    #[test]
    fn recording_controls_reject_changes_after_the_worker_finishes() {
        let commands = RecordingCommands::new();
        commands
            .running
            .store(false, std::sync::atomic::Ordering::Release);

        assert_eq!(
            commands.request_stop().unwrap_err().kind(),
            std::io::ErrorKind::BrokenPipe
        );
        assert_eq!(
            commands.set_paused(true).unwrap_err().kind(),
            std::io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn configured_executable_overrides_path_lookup() {
        assert_eq!(
            executable_from(Some(OsString::from(r"C:\\tools\\ffmpeg.exe"))),
            OsString::from(r"C:\\tools\\ffmpeg.exe")
        );
        assert_eq!(
            executable_from(Some(OsString::new())),
            OsString::from("ffmpeg")
        );
    }

    #[test]
    fn parser_keeps_only_demotion_input_formats_and_deduplicates() {
        assert_eq!(
            parse_input_formats(FORMATS),
            ["ddagrab", "gdigrab", "dshow", "png_pipe"]
        );
    }

    #[test]
    fn parser_extracts_unique_audio_device_names_from_dshow_listing() {
        assert_eq!(
            parse_dshow_audio_devices(DSHOW_DEVICES),
            ["Microphone (USB Audio)", "Line In"]
        );
    }

    #[test]
    fn s2a_native_probe_fixture_matches_directshow_parser_contract() {
        let listing = include_str!("recording/fixtures/s2a-directshow-listing.txt");
        assert_eq!(
            parse_dshow_audio_devices(listing),
            ["S2a fixture microphone"]
        );
        assert!(
            parse_dshow_audio_devices("DirectShow audio devices\n \"S2a fixture microphone\"")
                .is_empty()
        );
    }

    #[test]
    fn s2b_dshow_tagged_audio_listing_preserves_names_and_rejects_non_audio() {
        let listing = r#"
[dshow @ 000001] "Integrated Camera" (video)
[dshow @ 000001]   Alternative name "@device_pnp_camera"
[dshow @ 000001] "麦克风 (USB Audio)" (audio)
[dshow @ 000001]   Alternative name "@device_cm_audio"
[dshow @ 000001] "  Line In  " (audio)
[dshow @ 000001] "麦克风 (USB Audio)" (audio)
[dshow @ 000001] "" (audio)
[dshow @ 000001] " " (audio)
[dshow @ 000001] "Unknown" (none)
[dshow @ 000001] "Unclassified"
[other @ 000001] "Not DirectShow" (audio)
[dshow @ 000001] Could not open audio device "Not a candidate" (audio)
"#;
        assert_eq!(
            parse_dshow_audio_devices(listing),
            ["麦克风 (USB Audio)", "  Line In  "]
        );
        assert!(parse_dshow_audio_devices("[dshow @ 000001] no devices").is_empty());
    }

    #[test]
    fn s2b_dshow_input_context_requires_explicit_audio_type() {
        let listing = r#"
[dshow @ 000001] DirectShow audio devices
[in#0 @ 000001] "Modern microphone" (audio)
[in#0 @ 000001] "Camera" (video)
[in#0 @ 000001] "Unclassified"
[in#0 @ 000001] Could not enumerate audio only devices (or none found).
[in#1 @ 000001] "Unrelated input" (audio)
[other @ 000001] "Unrelated component" (audio)
"#;
        assert_eq!(parse_dshow_audio_devices(listing), ["Modern microphone"]);
    }

    #[test]
    fn s2b_dshow_explicit_type_overrides_legacy_section() {
        let listing = r#"
[dshow @ 000001] DirectShow audio devices
[dshow @ 000001] "Legacy microphone"
[dshow @ 000001] "Camera" (video)
[dshow @ 000001] "Unknown" (none)
[dshow @ 000001] Failed to open "Unrelated"
[other @ 000001] "Not DirectShow"
[dshow @ 000001] DirectShow video devices
[dshow @ 000001] "Legacy camera"
[dshow @ 000001] "Tagged microphone" (audio)
"#;
        assert_eq!(
            parse_dshow_audio_devices(listing),
            ["Legacy microphone", "Tagged microphone"]
        );
    }

    #[test]
    fn version_and_diagnostics_are_bounded_to_useful_output() {
        assert_eq!(
            parse_version("ffmpeg version 7.1-full_build Copyright"),
            Some("7.1-full_build Copyright".to_owned())
        );
        assert_eq!(
            first_diagnostic_line("\n  access denied\ntrace"),
            Some("access denied")
        );
        assert_eq!(
            last_diagnostic_line("capturing desktop\n  encoder failed\n"),
            Some("encoder failed")
        );
    }

    #[test]
    fn version_label_removes_banner_suffix_and_limits_width() {
        let capabilities = FfmpegCapabilities {
            executable: PathBuf::from("ffmpeg"),
            version: "9.0-full_build-www.gyan.dev Copyright (c) 2000-2026 the FFmpeg developers\nmore diagnostics".to_owned(),
            input_formats: Vec::new(),
        };

        assert_eq!(capabilities.version_label(), "9.0-full_build-www.gyan.dev");

        let long = FfmpegCapabilities {
            executable: PathBuf::from("ffmpeg"),
            version: "123456789012345678901234567890123456".to_owned(),
            input_formats: Vec::new(),
        };
        assert_eq!(long.version_label(), "12345678901234567890123456789012...");

        let empty = FfmpegCapabilities {
            executable: PathBuf::from("ffmpeg"),
            version: "\nCopyright only".to_owned(),
            input_formats: Vec::new(),
        };
        assert_eq!(empty.version_label(), "unknown");
    }

    #[test]
    fn windows_capture_capabilities_are_derived_from_detected_inputs() {
        let capabilities = FfmpegCapabilities {
            executable: PathBuf::from("ffmpeg"),
            version: "7.1".to_owned(),
            input_formats: parse_input_formats(FORMATS),
        };

        assert!(capabilities.supports_display_capture());
        assert!(capabilities.supports_window_capture());
        assert!(capabilities.supports_region_capture());
        assert!(capabilities.supports_microphone_capture());
        assert!(!capabilities.supports_system_audio_capture());
        assert!(!capabilities.supports_input("avfoundation"));
    }

    #[test]
    fn command_uses_desktop_duplication_for_a_negative_coordinate_display() {
        let command = build_recording_command(
            &capabilities(),
            &RecordingRequest {
                target: RecordingTarget::Display {
                    bounds: PhysicalRect {
                        left: -1920,
                        top: 40,
                        right: 0,
                        bottom: 1120,
                    },
                },
                audio: None,
                audio_gain_db: 0,
                frame_rate: 60,
                output: PathBuf::from("recording.mp4"),
            },
        )
        .unwrap();

        assert_eq!(command.executable(), PathBuf::from("ffmpeg"));
        assert_eq!(
            command.arguments(),
            [
                "-hide_banner",
                "-n",
                "-nostats",
                "-progress",
                "pipe:1",
                "-f",
                "ddagrab",
                "-framerate",
                "60",
                "-offset_x",
                "-1920",
                "-offset_y",
                "40",
                "-video_size",
                "1920x1080",
                "-i",
                "desktop",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
                "recording.mp4",
            ]
            .map(OsString::from)
        );
    }

    #[test]
    fn recording_command_never_overwrites_an_existing_output_file() {
        let command = build_recording_command(&capabilities(), &region_request()).unwrap();

        assert!(command.arguments().contains(&OsString::from("-n")));
        assert!(!command.arguments().contains(&OsString::from("-y")));
    }

    #[test]
    fn window_recording_uses_visible_desktop_bounds_without_a_shell() {
        let command = build_recording_command(
            &capabilities(),
            &RecordingRequest {
                target: RecordingTarget::Window {
                    title: "Editor & terminal".to_owned(),
                    bounds: PhysicalRect {
                        left: 40,
                        top: 80,
                        right: 1640,
                        bottom: 980,
                    },
                },
                audio: None,
                audio_gain_db: 0,
                frame_rate: 30,
                output: PathBuf::from("window.mp4"),
            },
        )
        .unwrap();

        assert!(
            command
                .arguments()
                .windows(2)
                .any(|pair| { pair == [OsString::from("-i"), OsString::from("desktop")] })
        );
        assert!(
            command
                .arguments()
                .windows(2)
                .any(|pair| { pair == [OsString::from("-offset_x"), OsString::from("40")] })
        );
        assert!(
            command.arguments().windows(2).any(|pair| {
                pair == [OsString::from("-video_size"), OsString::from("1600x900")]
            })
        );
        assert!(
            !command
                .arguments()
                .iter()
                .any(|argument| argument == &OsString::from("title=Editor & terminal"))
        );
    }

    #[test]
    fn recording_command_pads_odd_bounds_without_dropping_selected_pixels() {
        let command = build_recording_command(
            &capabilities(),
            &RecordingRequest {
                target: RecordingTarget::Region {
                    bounds: PhysicalRect {
                        left: 10,
                        top: 20,
                        right: 651,
                        bottom: 381,
                    },
                },
                audio: None,
                audio_gain_db: 0,
                frame_rate: 30,
                output: PathBuf::from("odd-region.mp4"),
            },
        )
        .unwrap();

        assert!(
            command
                .arguments()
                .windows(2)
                .any(|pair| { pair == [OsString::from("-video_size"), OsString::from("641x361")] })
        );
        assert!(command.arguments().windows(2).any(|pair| {
            pair == [
                OsString::from("-vf"),
                OsString::from("pad=ceil(iw/2)*2:ceil(ih/2)*2"),
            ]
        }));
    }

    #[test]
    fn recording_requests_reject_invalid_rates_extensions_and_targets() {
        let capabilities = capabilities();
        let invalid = |target, frame_rate, output| RecordingRequest {
            target,
            audio: None,
            audio_gain_db: 0,
            frame_rate,
            output: PathBuf::from(output),
        };

        assert!(
            build_recording_command(
                &capabilities,
                &invalid(
                    RecordingTarget::Region {
                        bounds: PhysicalRect::default(),
                    },
                    60,
                    "recording.mp4",
                ),
            )
            .is_err()
        );
        assert!(
            build_recording_command(
                &capabilities,
                &invalid(
                    RecordingTarget::Region {
                        bounds: PhysicalRect {
                            left: 640,
                            top: 360,
                            right: 0,
                            bottom: 0,
                        },
                    },
                    60,
                    "recording.mp4",
                ),
            )
            .is_err()
        );
        assert!(
            build_recording_command(
                &capabilities,
                &invalid(
                    RecordingTarget::Window {
                        title: " ".to_owned(),
                        bounds: PhysicalRect {
                            left: 0,
                            top: 0,
                            right: 640,
                            bottom: 360,
                        },
                    },
                    0,
                    "recording.webm",
                ),
            )
            .is_err()
        );
    }

    #[test]
    fn recording_session_follows_the_normal_start_pause_stop_lifecycle() {
        let mut session = RecordingSession::default();
        let request = region_request();

        session.begin(request.clone()).unwrap();
        assert_eq!(session.state(), RecordingState::Starting);
        assert_eq!(session.request(), Some(&request));
        session.mark_recording().unwrap();
        session.pause().unwrap();
        assert_eq!(session.state(), RecordingState::Paused);
        session.resume().unwrap();
        session.request_stop().unwrap();
        assert_eq!(graceful_stop_input(), b"q\n");
        assert_eq!(GRACEFUL_STOP_TIMEOUT, std::time::Duration::from_secs(10));
        session.finish().unwrap();
        assert_eq!(session.state(), RecordingState::Idle);
        assert!(session.request().is_none());
    }

    #[test]
    fn microphone_and_system_audio_use_their_explicit_ffmpeg_inputs() {
        let microphone = RecordingRequest {
            audio: Some(AudioSource::Microphone {
                device: "Microphone (USB)".to_owned(),
            }),
            ..region_request()
        };
        let microphone = build_recording_command(&capabilities(), &microphone).unwrap();
        assert!(
            microphone
                .arguments()
                .windows(2)
                .any(|pair| { pair == [OsString::from("-f"), OsString::from("dshow")] })
        );
        assert!(microphone.arguments().windows(2).any(|pair| {
            pair == [
                OsString::from("-i"),
                OsString::from("audio=Microphone (USB)"),
            ]
        }));

        let system = RecordingRequest {
            audio: Some(AudioSource::SystemAudio {
                device: "default".to_owned(),
            }),
            ..region_request()
        };
        let system = build_recording_command(&wasapi_capabilities(), &system).unwrap();
        assert!(
            system
                .arguments()
                .windows(2)
                .any(|pair| { pair == [OsString::from("-f"), OsString::from("wasapi")] })
        );
    }

    #[test]
    fn recording_audio_gain_is_applied_to_the_selected_audio_track() {
        let microphone = RecordingRequest {
            audio: Some(AudioSource::Microphone {
                device: "Microphone (USB)".to_owned(),
            }),
            audio_gain_db: 6,
            ..region_request()
        };
        let microphone = build_recording_command(&capabilities(), &microphone).unwrap();
        assert!(
            microphone
                .arguments()
                .windows(2)
                .any(|pair| { pair == [OsString::from("-af"), OsString::from("volume=6dB")] })
        );

        let system = RecordingRequest {
            audio: Some(AudioSource::SystemAudio {
                device: "default".to_owned(),
            }),
            audio_gain_db: -12,
            ..region_request()
        };
        let system = build_recording_command(&wasapi_capabilities(), &system).unwrap();
        assert!(
            system
                .arguments()
                .windows(2)
                .any(|pair| { pair == [OsString::from("-af"), OsString::from("volume=-12dB")] })
        );

        let silent = build_recording_command(&capabilities(), &region_request()).unwrap();
        assert!(!silent.arguments().iter().any(|argument| argument == "-af"));
    }

    #[test]
    fn recording_audio_gain_requires_an_audio_source_and_supported_range() {
        let missing_source = RecordingRequest {
            audio_gain_db: 1,
            ..region_request()
        };
        assert!(build_recording_command(&capabilities(), &missing_source).is_err());

        let outside_range = RecordingRequest {
            audio: Some(AudioSource::SystemAudio {
                device: "default".to_owned(),
            }),
            audio_gain_db: 25,
            ..region_request()
        };
        assert!(build_recording_command(&wasapi_capabilities(), &outside_range).is_err());
    }

    #[test]
    fn audio_requires_a_supported_backend_and_non_empty_device_name() {
        let request = RecordingRequest {
            audio: Some(AudioSource::SystemAudio {
                device: "default".to_owned(),
            }),
            ..region_request()
        };
        assert!(build_recording_command(&capabilities(), &request).is_err());

        let request = RecordingRequest {
            audio: Some(AudioSource::Microphone {
                device: " ".to_owned(),
            }),
            ..region_request()
        };
        assert!(build_recording_command(&capabilities(), &request).is_err());
    }

    #[test]
    fn audio_configuration_is_opt_in_and_accepts_one_explicit_source() {
        assert_eq!(
            audio_source_from_config(None, None).unwrap(),
            RecordingAudioConfig { source: None }.source().cloned()
        );
        assert_eq!(
            audio_source_from_config(Some("USB Mic".to_owned()), None).unwrap(),
            Some(AudioSource::Microphone {
                device: "USB Mic".to_owned(),
            })
        );
        assert_eq!(
            audio_source_from_config(None, Some("default".to_owned())).unwrap(),
            Some(AudioSource::SystemAudio {
                device: "default".to_owned(),
            })
        );
        assert!(
            audio_source_from_config(Some("mic".to_owned()), Some("default".to_owned())).is_err()
        );
    }

    #[test]
    fn progress_parser_combines_fragmented_ffmpeg_progress_blocks() {
        let mut parser = ProgressParser::default();

        assert_eq!(parser.push(b"frame=12\nout_time_us=50"), None);
        assert_eq!(
            parser.push(b"0000\nprogress=continue\n"),
            Some(super::RecordingProgress {
                frame: Some(12),
                output_time_us: Some(500_000),
                finished: false,
            })
        );
        assert_eq!(
            parser.push(b"progress=end\n"),
            Some(super::RecordingProgress {
                frame: Some(12),
                output_time_us: Some(500_000),
                finished: true,
            })
        );
    }

    #[test]
    fn progress_parser_ignores_invalid_values_and_flushes_a_final_partial_line() {
        let mut parser = ProgressParser::default();

        assert_eq!(
            parser.push(b"frame=unknown\nprogress=continue\n"),
            Some(Default::default())
        );
        assert_eq!(parser.push(b"out_time_us=10"), None);
        assert_eq!(
            parser.finish(),
            None,
            "a final metric alone is not a complete progress block"
        );
        assert_eq!(parser.progress().output_time_us, Some(10));
    }

    #[test]
    fn recording_session_makes_failures_observable_and_recoverable() {
        let mut session = RecordingSession::default();
        session.begin(region_request()).unwrap();
        session.fail("FFmpeg exited with code 1").unwrap();

        assert_eq!(session.state(), RecordingState::Failed);
        assert_eq!(session.failure(), Some("FFmpeg exited with code 1"));
        assert!(session.request_stop().is_err());
        session.reset().unwrap();
        assert_eq!(session.state(), RecordingState::Idle);
        assert!(session.failure().is_none());
    }

    #[test]
    fn recording_session_rejects_out_of_order_lifecycle_operations() {
        let mut session = RecordingSession::default();

        assert!(session.pause().is_err());
        assert!(session.finish().is_err());
        assert!(session.reset().is_err());
        session.begin(region_request()).unwrap();
        assert!(session.resume().is_err());
        assert!(session.request_stop().is_err());
    }

    #[test]
    fn diagnostics_keep_the_latest_actionable_failure_line() {
        let diagnostics = read_bounded_diagnostics(Cursor::new(
            b"capturing whole desktop\nfailed to open output file",
        ))
        .unwrap();
        let diagnostics = String::from_utf8(diagnostics).unwrap();

        assert_eq!(
            diagnostic_suffix(&diagnostics),
            ": failed to open output file"
        );
    }

    #[test]
    fn diagnostic_buffer_discards_old_banner_bytes_before_recent_errors() {
        let mut output = vec![b'a'; MAX_DIAGNOSTIC_BYTES + 16];
        output.extend_from_slice(b"\nlatest error");

        let diagnostics = read_bounded_diagnostics(Cursor::new(output)).unwrap();

        assert_eq!(diagnostics.len(), MAX_DIAGNOSTIC_BYTES);
        assert!(String::from_utf8_lossy(&diagnostics).ends_with("latest error"));
    }

    #[cfg(windows)]
    #[test]
    fn process_stop_sends_ffmpeg_control_input_and_reaps_the_child() {
        let command = FfmpegCommand {
            executable: PathBuf::from("cmd.exe"),
            arguments: ["/C", "more > nul & echo finalized 1>&2"]
                .map(OsString::from)
                .into(),
        };
        let mut process = RecordingProcess::start(command).unwrap();
        let exit = process.stop_gracefully(Duration::from_secs(2)).unwrap();

        assert!(exit.success);
        assert_eq!(exit.diagnostic, "finalized");
    }

    #[cfg(windows)]
    #[test]
    fn process_exit_errors_include_bounded_ffmpeg_diagnostics() {
        let command = FfmpegCommand {
            executable: PathBuf::from("cmd.exe"),
            arguments: ["/C", "echo encoder failed 1>&2 & exit /b 7"]
                .map(OsString::from)
                .into(),
        };
        let mut process = RecordingProcess::start(command).unwrap();
        let error = process.wait_for_exit().unwrap_err();

        assert!(error.to_string().contains("encoder failed"));
    }

    #[cfg(windows)]
    #[test]
    fn recording_worker_reports_an_abnormal_exit_without_panicking() {
        let root = std::env::temp_dir().join(format!(
            "flash-shot-recording-worker-failure-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let output = root.join("failed.mp4");
        let staging = root.join(".failed.mp4.part.mp4");
        let command = FfmpegCommand {
            executable: PathBuf::from("cmd.exe"),
            arguments: [
                OsString::from("/C"),
                OsString::from(format!(
                    r#"echo partial > "{}" & echo encoder failed 1>&2 & exit /b 7"#,
                    staging.display()
                )),
            ]
            .into(),
        };
        let commands = Arc::new(RecordingCommands::new());
        let (events, received) = async_channel::bounded(4);

        recording_worker(
            command,
            output.clone(),
            staging.clone(),
            Arc::clone(&commands),
            events,
            GRACEFUL_STOP_TIMEOUT,
        );

        assert!(matches!(received.try_recv(), Ok(RecordingEvent::Started)));
        let failure = received.try_recv().unwrap();
        match failure {
            RecordingEvent::Failed { message } => assert!(message.contains("encoder failed")),
            other => panic!("expected a failure event, got {other:?}"),
        }
        assert!(!commands.running.load(std::sync::atomic::Ordering::Acquire));
        assert!(!staging.exists());
        assert!(!output.exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recording_worker_reports_start_failure_and_releases_its_lifecycle() {
        // A process-start error must become a bounded failure event instead of leaving the
        // recording workflow marked as running without a child that can be stopped.
        let command = FfmpegCommand {
            executable: PathBuf::from("missing\0ffmpeg"),
            arguments: Vec::new(),
        };
        let commands = Arc::new(RecordingCommands::new());
        let (events, received) = async_channel::bounded(1);

        recording_worker(
            command,
            PathBuf::from("failed-start.mp4"),
            PathBuf::from("failed-start.part.mp4"),
            Arc::clone(&commands),
            events,
            GRACEFUL_STOP_TIMEOUT,
        );

        match received.try_recv().unwrap() {
            RecordingEvent::Failed { message } => assert!(!message.is_empty()),
            other => panic!("expected a start failure event, got {other:?}"),
        }
        assert!(received.try_recv().is_err());
        assert!(!commands.running.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn staging_recording_output_is_hidden_and_keeps_the_mp4_extension() {
        let output = PathBuf::from("captures").join("FlashShot.mp4");
        let staging = staging_recording_output_path(&output);
        let name = staging.file_name().unwrap().to_string_lossy();

        assert!(name.starts_with(".FlashShot.mp4.part-"));
        assert_eq!(
            staging.extension().and_then(|extension| extension.to_str()),
            Some("mp4")
        );
        assert_ne!(staging, output);
    }

    #[test]
    fn failed_recording_cleanup_only_removes_the_current_staging_file() {
        let root = std::env::temp_dir().join(format!(
            "flash-shot-recording-cleanup-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let staging = root.join(".recording.part.mp4");
        let retained = root.join("recording.mp4");
        std::fs::write(&staging, b"partial recording").unwrap();
        std::fs::write(&retained, b"pre-existing recording").unwrap();

        cleanup_partial_recording_output(&staging).unwrap();
        cleanup_partial_recording_output(&staging).unwrap();

        assert!(!staging.exists());
        assert_eq!(std::fs::read(&retained).unwrap(), b"pre-existing recording");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completed_recording_is_published_without_replacing_an_existing_file() {
        let root = std::env::temp_dir().join(format!(
            "flash-shot-recording-publish-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let staging = root.join(".recording.part.mp4");
        let output = root.join("recording.mp4");
        std::fs::write(&staging, b"completed recording").unwrap();

        publish_recording_output(&staging, &output).unwrap();
        assert!(!staging.exists());
        assert_eq!(std::fs::read(&output).unwrap(), b"completed recording");

        let second_staging = root.join(".recording-second.part.mp4");
        std::fs::write(&second_staging, b"must not replace").unwrap();
        let error = publish_recording_output(&second_staging, &output).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&second_staging).unwrap(), b"must not replace");
        assert_eq!(std::fs::read(&output).unwrap(), b"completed recording");
        cleanup_partial_recording_output(&second_staging).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn process_stop_timeout_terminates_and_reaps_the_child() {
        let command = FfmpegCommand {
            executable: PathBuf::from("cmd.exe"),
            arguments: ["/C", "ping -n 10 127.0.0.1 > nul"]
                .map(OsString::from)
                .into(),
        };
        let mut process = RecordingProcess::start(command).unwrap();

        let error = process
            .stop_gracefully(Duration::from_millis(100))
            .unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(error.to_string().contains("was terminated"));
        assert!(process.child.is_none());
        assert!(process.stdin.is_none());
        assert!(process.stdout.is_none());
        assert!(process.stderr.is_none());
        assert!(process.try_wait_for_exit().is_err());
    }

    #[cfg(windows)]
    #[test]
    fn startup_cleanup_terminates_a_child_before_process_construction() {
        let marker = std::env::temp_dir().join(format!(
            "flash-shot-recording-startup-{}.txt",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&marker);
        let process_group = super::ProcessGroup::create().unwrap();
        let command_line = format!(
            r#"ping -n 10 127.0.0.1 > nul & echo leaked > "{}""#,
            marker.display()
        );
        let child = Command::new("cmd.exe")
            .args(["/C", command_line.as_str()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let startup = StartupChildCleanup::new(
            child,
            process_group,
            Arc::new(std::sync::atomic::AtomicBool::new(true)),
        );
        startup.assign().unwrap();

        drop(startup);
        std::thread::sleep(Duration::from_millis(500));
        assert!(!marker.exists(), "startup cleanup left a child running");
        let _ = std::fs::remove_file(marker);
    }

    #[cfg(windows)]
    #[test]
    fn process_parses_progress_while_reaping_stdout() {
        let command = FfmpegCommand {
            executable: PathBuf::from("cmd.exe"),
            arguments: [
                "/C",
                "echo frame=5 & echo out_time_us=125000 & echo progress=end",
            ]
            .map(OsString::from)
            .into(),
        };
        let mut process = RecordingProcess::start(command).unwrap();
        process.wait_for_exit().unwrap();

        assert_eq!(
            process.progress().unwrap(),
            RecordingProgress {
                frame: Some(5),
                output_time_us: Some(125_000),
                finished: true,
            }
        );
    }

    #[cfg(windows)]
    #[test]
    fn process_can_pause_and_resume_its_ffmpeg_threads() {
        let command = FfmpegCommand {
            executable: PathBuf::from("cmd.exe"),
            arguments: ["/C", "ping -n 3 127.0.0.1 > nul"]
                .map(OsString::from)
                .into(),
        };
        let mut process = RecordingProcess::start(command).unwrap();

        process.set_paused(true).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(process.try_wait_for_exit().unwrap().is_none());
        process.set_paused(false).unwrap();
        assert!(process.wait_for_exit().unwrap().success);
    }

    #[cfg(windows)]
    #[test]
    fn dropping_a_process_terminates_its_background_child_tree() {
        let marker = std::env::temp_dir().join(format!(
            "flash-shot-recording-orphan-{}-{}.txt",
            std::process::id(),
            std::thread::current().name().unwrap_or("test")
        ));
        let command = FfmpegCommand {
            executable: PathBuf::from("cmd.exe"),
            arguments: [
                "/C".to_owned(),
                format!(
                    r#"start "" /B cmd.exe /C "ping -n 3 127.0.0.1 > nul & echo orphan > \"{}\"" & more > nul"#,
                    marker.display()
                ),
            ]
            .map(OsString::from)
            .into(),
        };
        let process = RecordingProcess::start(command).unwrap();
        drop(process);
        std::thread::sleep(Duration::from_millis(700));

        assert!(
            !marker.exists(),
            "a child that outlived the recording Job Object wrote {marker:?}"
        );
        let _ = std::fs::remove_file(marker);
    }

    fn capabilities() -> FfmpegCapabilities {
        FfmpegCapabilities {
            executable: PathBuf::from("ffmpeg"),
            version: "7.1".to_owned(),
            input_formats: parse_input_formats(FORMATS),
        }
    }

    fn wasapi_capabilities() -> FfmpegCapabilities {
        let mut capabilities = capabilities();
        capabilities.input_formats.push("wasapi".to_owned());
        capabilities
    }

    fn region_request() -> RecordingRequest {
        RecordingRequest {
            target: RecordingTarget::Region {
                bounds: PhysicalRect {
                    left: 5,
                    top: 10,
                    right: 805,
                    bottom: 610,
                },
            },
            audio: None,
            audio_gain_db: 0,
            frame_rate: 30,
            output: PathBuf::from("region.mp4"),
        }
    }
}

#[cfg(test)]
#[path = "recording/probe_tests.rs"]
mod probe_tests;

#[cfg(test)]
#[path = "recording/completion_tests.rs"]
mod completion_tests;

#[cfg(test)]
#[path = "recording/cleanup_tests.rs"]
mod cleanup_tests;
