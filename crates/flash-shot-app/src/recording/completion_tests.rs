//! B6a: worker receipts independent of the UI queue; device-free child fixtures.
use super::*;
use std::fs;

struct FixtureDir(PathBuf);

impl FixtureDir {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("flash-shot-b6a-{}", uuid::Uuid::now_v7()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// The actual worker sends q followed by closing stdin. This deterministic
// child remains active until that boundary, with no screen/audio access.
fn graceful_child() -> FfmpegCommand {
    #[cfg(windows)]
    let (program, args) = (
        "cmd.exe",
        vec!["/D", "/C", "more > nul & echo frame=5 & echo progress=end"],
    );
    #[cfg(not(windows))]
    let (program, args) = (
        "sh",
        vec![
            "-c",
            "IFS= read -r line && test \"$line\" = q && printf 'frame=5\\nprogress=end\\n'",
        ],
    );
    FfmpegCommand {
        executable: PathBuf::from(program),
        arguments: args.into_iter().map(OsString::from).collect(),
    }
}

fn target() -> RecordingTarget {
    RecordingTarget::Region {
        bounds: PhysicalRect {
            left: 0,
            top: 0,
            right: 32,
            bottom: 32,
        },
    }
}

fn await_event(control: &RecordingControl, expected: RecordingEvent) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if control
            .events
            .try_recv()
            .is_ok_and(|event| event == expected)
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "missing recording event {expected:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn b6a_stop_wait_joins_worker_after_publication() {
    let dir = FixtureDir::new();
    let output = dir.path("final.mp4");
    let staging = dir.path(".current.part.mp4");
    // Synthetic bytes exercise publication only, not MP4 decoding.
    fs::write(&staging, b"fixture-complete").unwrap();
    let mut control =
        launch_recording_worker(graceful_child(), output.clone(), staging.clone(), target())
            .unwrap();
    await_event(&control, RecordingEvent::Started);
    let error = control
        .wait_for_completion(Duration::from_millis(30))
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(control.worker.lock().unwrap().is_some());
    assert!(!output.exists());
    let completion = control.stop_and_wait(Duration::from_secs(5)).unwrap();
    assert_eq!(
        completion,
        RecordingCompletion::Published {
            output: output.clone()
        }
    );
    assert!(control.worker.lock().unwrap().is_none());
    assert_eq!(fs::read(&output).unwrap(), b"fixture-complete");
    assert!(!staging.exists());
    // An already completed worker is safe to stop/wait again.
    assert_eq!(control.stop_and_wait(Duration::ZERO).unwrap(), completion);
}

#[cfg(windows)]
#[test]
fn b6a_paused_worker_resumes_before_graceful_stop() {
    let dir = FixtureDir::new();
    let output = dir.path("paused.mp4");
    let staging = dir.path(".paused.part.mp4");
    fs::write(&staging, b"paused-fixture-complete").unwrap();
    let mut control =
        launch_recording_worker(graceful_child(), output.clone(), staging.clone(), target())
            .unwrap();
    await_event(&control, RecordingEvent::Started);
    control.set_paused(true).unwrap();
    await_event(&control, RecordingEvent::Paused);
    let completion = control.stop_and_wait(Duration::from_secs(5)).unwrap();
    assert_eq!(
        completion,
        RecordingCompletion::Published {
            output: output.clone()
        }
    );
    assert!(control.worker.lock().unwrap().is_none());
    assert_eq!(fs::read(&output).unwrap(), b"paused-fixture-complete");
    assert!(!staging.exists());
}

#[test]
fn b6a_cancel_before_spawn_preserves_unrelated_files_and_receipt() {
    let dir = FixtureDir::new();
    let output = dir.path("existing.mp4");
    let staging = dir.path(".current.part.mp4");
    let other = dir.path(".other.part.mp4");
    fs::write(&output, b"original").unwrap();
    fs::write(&staging, b"partial").unwrap();
    fs::write(&other, b"other").unwrap();
    let commands = Arc::new(RecordingCommands::new());
    commands.request_stop().unwrap();
    let (events, receiver) = async_channel::bounded(1);
    // Force the event channel full; completion must still be observable.
    events
        .try_send(RecordingEvent::Progress(RecordingProgress::default()))
        .unwrap();
    recording_worker(
        graceful_child(),
        output.clone(),
        staging.clone(),
        Arc::clone(&commands),
        events,
        GRACEFUL_STOP_TIMEOUT,
    );
    let result = commands.wait_for_completion(Duration::ZERO).unwrap();
    assert!(matches!(
        result,
        RecordingCompletion::Abandoned {
            staging_removed: true,
            ..
        }
    ));
    assert!(!commands.running.load(Ordering::Acquire));
    assert!(!staging.exists());
    assert_eq!(fs::read(&output).unwrap(), b"original");
    assert_eq!(fs::read(&other).unwrap(), b"other");
    assert!(matches!(
        receiver.try_recv(),
        Ok(RecordingEvent::Progress(_))
    ));
}

#[test]
fn b6a_start_failure_receipt_is_retained_without_event_receiver() {
    let dir = FixtureDir::new();
    let staging = dir.path(".failed.part.mp4");
    let output = dir.path("failed.mp4");
    fs::write(&staging, b"partial").unwrap();
    let commands = Arc::new(RecordingCommands::new());
    let (events, receiver) = async_channel::bounded(1);
    drop(receiver);
    recording_worker(
        FfmpegCommand {
            executable: dir.path("missing-ffmpeg"),
            arguments: Vec::new(),
        },
        output.clone(),
        staging.clone(),
        Arc::clone(&commands),
        events,
        GRACEFUL_STOP_TIMEOUT,
    );
    let result = commands.wait_for_completion(Duration::ZERO).unwrap();
    assert!(matches!(
        result,
        RecordingCompletion::Abandoned {
            staging_removed: true,
            ..
        }
    ));
    assert!(!staging.exists());
    assert!(!output.exists());
}

#[test]
fn b6a_cleanup_failure_and_missing_receipt_do_not_report_success() {
    let dir = FixtureDir::new();
    let staging = dir.path(".not-a-file.part.mp4");
    fs::create_dir(&staging).unwrap();
    let result = abandon_recording(&staging, "encoder failed".to_owned());
    assert!(matches!(
        result,
        RecordingCompletion::Abandoned {
            staging_removed: false,
            ..
        }
    ));
    assert!(staging.is_dir());
    let commands = Arc::new(RecordingCommands::new());
    assert_eq!(
        commands
            .wait_for_completion(Duration::ZERO)
            .unwrap_err()
            .kind(),
        io::ErrorKind::TimedOut
    );
    // An unexpected scope exit is distinct from confirmed cleanup.
    drop(RecordingWorkerLifecycle {
        commands: Arc::clone(&commands),
        staging: staging.clone(),
        reported: false,
    });
    let outcome = commands.wait_for_completion(Duration::ZERO).unwrap();
    assert!(matches!(
        outcome,
        RecordingCompletion::Abandoned {
            staging_removed: false,
            ..
        }
    ));
    assert!(!commands.running.load(Ordering::Acquire));
}

#[test]
fn b6a_conflicting_output_abandons_only_current_staging() {
    let dir = FixtureDir::new();
    let output = dir.path("existing.mp4");
    let staging = dir.path(".current.part.mp4");
    fs::write(&output, b"existing").unwrap();
    fs::write(&staging, b"new-recording").unwrap();
    let mut control =
        launch_recording_worker(graceful_child(), output.clone(), staging.clone(), target())
            .unwrap();
    await_event(&control, RecordingEvent::Started);
    let result = control.stop_and_wait(Duration::from_secs(5)).unwrap();
    assert!(matches!(
        result,
        RecordingCompletion::Abandoned {
            staging_removed: true,
            ..
        }
    ));
    assert_eq!(fs::read(&output).unwrap(), b"existing");
    assert!(!staging.exists());
}

/// Keeps the worker's queue full with its Started event while the caller
/// deliberately does not consume events. Observe only the completion cell.
fn run_without_event_consumer(
    command: FfmpegCommand,
    output: PathBuf,
    staging: PathBuf,
    stop_timeout: Duration,
) -> (RecordingCompletion, async_channel::Receiver<RecordingEvent>) {
    let commands = Arc::new(RecordingCommands::new());
    let worker_commands = Arc::clone(&commands);
    let (events, receiver) = async_channel::bounded(1);
    let worker = thread::spawn(move || {
        recording_worker(
            command,
            output,
            staging,
            worker_commands,
            events,
            stop_timeout,
        );
    });
    let started = Instant::now();
    while !receiver.is_full() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "worker never published Started"
        );
        thread::sleep(Duration::from_millis(5));
    }
    commands.request_stop().unwrap();
    let completion = commands
        .wait_for_completion(Duration::from_secs(6))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    while !worker.is_finished() {
        assert!(
            Instant::now() < deadline,
            "worker did not exit after reporting completion"
        );
        thread::sleep(Duration::from_millis(2));
    }
    worker.join().unwrap();
    (completion, receiver)
}

#[test]
fn b6a_published_receipt_survives_full_event_queue() {
    let dir = FixtureDir::new();
    let output = dir.path("final.mp4");
    let staging = dir.path(".current.part.mp4");
    fs::write(&staging, b"completed-fixture").unwrap();
    let (completion, receiver) = run_without_event_consumer(
        graceful_child(),
        output.clone(),
        staging.clone(),
        Duration::from_secs(2),
    );
    assert_eq!(
        completion,
        RecordingCompletion::Published {
            output: output.clone()
        }
    );
    assert_eq!(receiver.try_recv().unwrap(), RecordingEvent::Started);
    assert_eq!(fs::read(&output).unwrap(), b"completed-fixture");
    assert!(!staging.exists());
}

#[test]
fn b6a_worker_stop_timeout_reports_abandonment_after_cleanup() {
    let dir = FixtureDir::new();
    let output = dir.path("never-published.mp4");
    let staging = dir.path(".current.part.mp4");
    fs::write(&staging, b"partial").unwrap();
    // Direct child never reads q. On Unix exec removes the shell wrapper;
    // Windows the existing Job Object owns cmd and ping.
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/D", "/C", "ping -n 30 127.0.0.1 > nul"]);
    #[cfg(not(windows))]
    let (program, args) = ("sh", vec!["-c", "exec sleep 30"]);
    let command = FfmpegCommand {
        executable: PathBuf::from(program),
        arguments: args.into_iter().map(OsString::from).collect(),
    };
    let (result, receiver) = run_without_event_consumer(
        command,
        output.clone(),
        staging.clone(),
        Duration::from_millis(150),
    );
    match result {
        RecordingCompletion::Abandoned {
            message,
            staging: actual,
            staging_removed,
            resources_released,
        } => {
            assert!(resources_released);
            assert!(message.contains("was terminated"), "{message}");
            assert_eq!(actual, staging);
            assert!(staging_removed);
        }
        other => panic!("timeout must abandon the staging output: {other:?}"),
    }
    assert_eq!(receiver.try_recv().unwrap(), RecordingEvent::Started);
    assert!(!staging.exists());
    assert!(!output.exists());
}
