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
) -> (RecordingCompletion, RecordingControl) {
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
    let control = RecordingControl {
        commands,
        events: receiver,
        target: target(),
        worker: Arc::new(Mutex::new(None)),
    };
    (completion, control)
}

#[test]
fn b6a_published_receipt_survives_full_event_queue() {
    let dir = FixtureDir::new();
    let output = dir.path("final.mp4");
    let staging = dir.path(".current.part.mp4");
    fs::write(&staging, b"completed-fixture").unwrap();
    let (completion, control) = run_without_event_consumer(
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
    assert_eq!(control.events.try_recv().unwrap(), RecordingEvent::Started);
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
    let (result, control) = run_without_event_consumer(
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
    assert_eq!(control.events.try_recv().unwrap(), RecordingEvent::Started);
    assert!(!staging.exists());
    assert!(!output.exists());
}

// Drive the same observer used by the production GPUI task, with an outer
// deadline for the event stream; the independent receipt wait is also bounded.
fn collect_ui_terminal(observer: &RecordingUiEvents) -> (Vec<RecordingEvent>, RecordingEvent) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let updates = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(8), async {
            let mut updates = Vec::new();
            while let Some(event) = observer.next_update().await {
                assert!(updates.len() < 64, "fixture emitted too many updates");
                updates.push(event);
            }
            updates
        })
        .await
        .expect("UI did not observe the end of the event stream")
    });
    (updates, observer.terminal_waiter()())
}

#[test]
fn b7_ui_recovers_published_terminal_when_queue_is_full() {
    let dir = FixtureDir::new();
    let output = dir.path("published.mp4");
    let staging = dir.path(".current.part.mp4");
    fs::write(&staging, b"completed-fixture").unwrap();
    let (completion, control) = run_without_event_consumer(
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
    // The worker has finished; the only slot still contains Started.
    assert!(control.events.is_full() && control.events.is_closed());
    let observer = control.ui_events();
    let (updates, terminal) = collect_ui_terminal(&observer);
    assert_eq!(updates, [RecordingEvent::Started]);
    assert_eq!(
        terminal,
        RecordingEvent::Finished {
            output: output.clone()
        }
    );
    assert_eq!(fs::read(output).unwrap(), b"completed-fixture");
    assert!(!staging.exists());
}

#[test]
fn b7_ui_recovers_failed_terminal_when_queue_is_full() {
    let dir = FixtureDir::new();
    let output = dir.path("never-published.mp4");
    let staging = dir.path(".current.part.mp4");
    fs::write(&staging, b"partial").unwrap();
    let commands = Arc::new(RecordingCommands::new());
    let worker_commands = Arc::clone(&commands);
    let (sender, receiver) = async_channel::bounded(1);
    let progress = RecordingEvent::Progress(RecordingProgress::default());
    sender.try_send(progress.clone()).unwrap();
    let worker_staging = staging.clone();
    let worker_output = output.clone();
    let missing = dir.path("missing-ffmpeg");
    let worker = thread::spawn(move || {
        recording_worker(
            FfmpegCommand {
                executable: missing,
                arguments: Vec::new(),
            },
            worker_output,
            worker_staging,
            worker_commands,
            sender,
            GRACEFUL_STOP_TIMEOUT,
        );
    });
    let mut control = RecordingControl {
        commands,
        events: receiver,
        target: target(),
        worker: Arc::new(Mutex::new(Some(worker))),
    };
    let completion = control.wait_for_completion(Duration::from_secs(5)).unwrap();
    assert!(matches!(
        &completion,
        RecordingCompletion::Abandoned {
            staging_removed: true,
            resources_released: true,
            ..
        }
    ));
    assert!(control.events.is_full() && control.events.is_closed());
    let (updates, terminal) = collect_ui_terminal(&control.ui_events());
    assert_eq!(updates, [progress]);
    assert_eq!(terminal, completion_event(&completion));
    assert!(matches!(terminal, RecordingEvent::Failed { .. }));
    assert!(!output.exists() && !staging.exists());
}

#[test]
fn b7_ui_receiver_closure_stops_live_worker_and_observes_receipt() {
    let dir = FixtureDir::new();
    let output = dir.path("closed-receiver.mp4");
    let staging = dir.path(".current.part.mp4");
    fs::write(&staging, b"completed-fixture").unwrap();
    let control =
        launch_recording_worker(graceful_child(), output.clone(), staging.clone(), target())
            .unwrap();
    await_event(&control, RecordingEvent::Started);
    assert!(!control.commands.stop_requested());
    assert!(control.commands.running.load(Ordering::Acquire));
    assert!(control.events.close());
    let observer = control.ui_events();
    let (_, terminal) = collect_ui_terminal(&observer);
    assert!(control.commands.stop_requested());
    assert_eq!(
        terminal,
        RecordingEvent::Finished {
            output: output.clone()
        }
    );
    assert!(control.worker.lock().unwrap().is_none());
    assert_eq!(fs::read(output).unwrap(), b"completed-fixture");
    assert!(!staging.exists());
}

#[test]
fn b7_ui_uses_authoritative_receipt_and_rejects_stale_worker_identity() {
    let dir = FixtureDir::new();
    let output = dir.path("must-not-publish.mp4");
    let staging = dir.path(".current.part.mp4");
    let commands = Arc::new(RecordingCommands::new());
    let (sender, receiver) = async_channel::bounded(1);
    sender
        .try_send(RecordingEvent::Finished {
            output: output.clone(),
        })
        .unwrap();
    let control = RecordingControl {
        commands: Arc::clone(&commands),
        events: receiver,
        target: target(),
        worker: Arc::new(Mutex::new(None)),
    };
    let observer = control.ui_events();
    let (_, replacement_receiver) = async_channel::bounded(1);
    let replacement = RecordingControl {
        commands: Arc::new(RecordingCommands::new()),
        events: replacement_receiver,
        target: target(),
        worker: Arc::new(Mutex::new(None)),
    };
    assert!(observer.belongs_to(&control));
    assert!(!observer.belongs_to(&replacement));
    // Unexpected lifecycle exit publishes an unconfirmed failure, even
    // when a contradictory legacy event was already buffered.
    drop(RecordingWorkerLifecycle {
        commands,
        staging,
        reported: false,
    });
    let (updates, terminal) = collect_ui_terminal(&observer);
    assert!(updates.is_empty());
    assert!(
        matches!(terminal, RecordingEvent::Failed { message } if message.contains("before reporting verified cleanup"))
    );
    assert!(!output.exists());
}

#[test]
fn b7_ui_missing_receipt_is_failure_not_idle_success() {
    let commands = Arc::new(RecordingCommands::new());
    let (_, receiver) = async_channel::bounded(1);
    let control = RecordingControl {
        commands,
        events: receiver,
        target: target(),
        worker: Arc::new(Mutex::new(None)),
    };
    let observer = control.ui_events();
    // A closed event stream is not proof of a successful recording.
    let terminal = terminal_event_with_timeout(&observer.wait, Duration::ZERO);
    assert!(
        matches!(terminal, RecordingEvent::Failed { message } if message.contains("cleanup not yet confirmed"))
    );
    assert!(control.commands.running.load(Ordering::Acquire));
}
