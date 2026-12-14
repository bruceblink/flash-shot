//! B6b1: real worker receipts, stale startup admission and bounded quit waits.
use super::super::{
    FfmpegCommand, PhysicalRect, ProbeCancellationSource, RecordingEvent, RecordingTarget,
    launch_recording_worker,
};
use super::*;
use std::{
    ffi::OsString,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

struct FixtureDir(PathBuf);
impl FixtureDir {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("flash-shot-b6b1-{}", uuid::Uuid::now_v7()));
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
fn command() -> FfmpegCommand {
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
fn register_worker(permit: RecordingStartPermit, dir: &FixtureDir) -> RecordingControl {
    let staging = dir.path(".current.part.mp4");
    fs::write(&staging, b"verified fixture").unwrap();
    let control = permit
        .register(&ProbeCancellation::default(), || {
            launch_recording_worker(
                command(),
                dir.path("final.mp4"),
                staging,
                RecordingTarget::Region {
                    bounds: PhysicalRect {
                        left: 0,
                        top: 0,
                        right: 32,
                        bottom: 32,
                    },
                },
            )
        })
        .unwrap();
    drop(permit);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !control
        .events
        .try_recv()
        .is_ok_and(|event| event == RecordingEvent::Started)
    {
        assert!(Instant::now() < deadline, "test worker never started");
        thread::sleep(Duration::from_millis(5));
    }
    control
}

#[test]
fn b6b1_quit_without_recording_seals_admission_and_is_idempotent() {
    let gate = RecordingExitGate::default();
    assert!(gate.begin_shutdown().unwrap());
    assert!(!gate.begin_shutdown().unwrap());
    assert!(gate.begin_start().is_err());
    assert_eq!(gate.wait_for_shutdown(Duration::ZERO).unwrap(), None);
}

#[test]
fn b6b1_pending_start_is_not_mistaken_for_idle_and_cannot_launch_after_seal() {
    let gate = RecordingExitGate::default();
    let permit = gate.begin_start().unwrap();
    assert!(gate.begin_start().is_err());
    assert!(gate.begin_shutdown().unwrap());
    assert_eq!(
        gate.wait_for_shutdown(Duration::from_millis(20))
            .unwrap_err()
            .kind(),
        io::ErrorKind::TimedOut
    );
    let launched = AtomicBool::new(false);
    let result = permit.register(&ProbeCancellation::default(), || {
        launched.store(true, Ordering::Release);
        Err(io::Error::other("must never launch after shutdown"))
    });
    assert_eq!(result.err().unwrap().kind(), io::ErrorKind::Interrupted);
    assert!(!launched.load(Ordering::Acquire));
    drop(permit);
    assert_eq!(gate.wait_for_shutdown(Duration::ZERO).unwrap(), None);
}

#[test]
fn b6b1_timeout_reopen_does_not_admit_a_second_pending_start() {
    let gate = RecordingExitGate::default();
    let permit = gate.begin_start().unwrap();
    let source = ProbeCancellationSource::default();
    let token = source.token();
    drop(source);
    gate.begin_shutdown().unwrap();
    assert!(gate.wait_for_shutdown(Duration::ZERO).is_err());
    gate.reopen().unwrap();
    assert!(gate.begin_start().is_err());
    assert_eq!(
        permit
            .register(&token, || panic!("cancelled permit cannot spawn"))
            .err()
            .unwrap()
            .kind(),
        io::ErrorKind::Interrupted
    );
    drop(permit);
    assert!(gate.begin_start().is_ok());
}

#[test]
fn b6b1_quit_waits_for_registered_worker_and_publishes_before_success() {
    let dir = FixtureDir::new();
    let gate = RecordingExitGate::default();
    let mut control = register_worker(gate.begin_start().unwrap(), &dir);
    assert!(gate.begin_start().is_err());
    assert!(gate.begin_shutdown().unwrap());
    let completion = gate
        .wait_for_shutdown(Duration::from_secs(6))
        .unwrap()
        .unwrap();
    assert_eq!(
        completion,
        RecordingCompletion::Published {
            output: dir.path("final.mp4")
        }
    );
    assert_eq!(
        control.wait_for_completion(Duration::ZERO).unwrap(),
        completion
    );
    assert!(control.worker.lock().unwrap().is_none());
    assert_eq!(
        fs::read(dir.path("final.mp4")).unwrap(),
        b"verified fixture"
    );
    assert!(!dir.path(".current.part.mp4").exists());
}

#[test]
fn b6b1_stale_ui_control_drop_does_not_drop_exit_tracking() {
    let dir = FixtureDir::new();
    let gate = RecordingExitGate::default();
    let control = register_worker(gate.begin_start().unwrap(), &dir);
    // The UI no longer owns a control; the exit gate must still retain the
    // completion capability and join handle for this exact worker.
    drop(control);
    gate.begin_shutdown().unwrap();
    let completion = gate
        .wait_for_shutdown(Duration::from_secs(6))
        .unwrap()
        .unwrap();
    assert_eq!(
        completion,
        RecordingCompletion::Published {
            output: dir.path("final.mp4")
        }
    );
    assert!(!dir.path(".current.part.mp4").exists());
}

#[test]
fn b6b1_already_stopping_worker_can_be_waited_by_quit() {
    let dir = FixtureDir::new();
    let gate = RecordingExitGate::default();
    let control = register_worker(gate.begin_start().unwrap(), &dir);
    control.request_stop().unwrap();
    gate.begin_shutdown().unwrap();
    let result = gate.wait_for_shutdown(Duration::from_secs(6)).unwrap();
    assert_eq!(
        result,
        Some(RecordingCompletion::Published {
            output: dir.path("final.mp4")
        })
    );
}

#[test]
fn b6b1_cleanup_unconfirmed_is_not_permission_to_quit() {
    let dir = FixtureDir::new();
    let staging = dir.path(".not-a-file.part.mp4");
    fs::create_dir(&staging).unwrap();
    let error = confirm_cleanup(RecordingCompletion::Abandoned {
        message: "cleanup failed".into(),
        staging: staging.clone(),
        staging_removed: false,
        resources_released: true,
    })
    .unwrap_err();
    assert!(error.to_string().contains("cleanup unconfirmed"));
    assert!(staging.is_dir());
}

#[test]
fn b6b2_cleanup_retry_accepts_only_absence_after_confirmed_resources() {
    let dir = FixtureDir::new();
    let staging = dir.path(".retained.part.mp4");
    fs::write(&staging, b"partial").unwrap();
    let receipt = RecordingCompletion::Abandoned {
        message: "initial removal failed".into(),
        staging: staging.clone(),
        staging_removed: false,
        resources_released: true,
    };
    assert!(confirm_cleanup(receipt.clone()).is_err());
    assert_eq!(fs::read(&staging).unwrap(), b"partial");
    fs::remove_file(&staging).unwrap();
    let recovered = confirm_cleanup(receipt).unwrap();
    assert!(matches!(
        recovered,
        RecordingCompletion::Abandoned {
            staging_removed: true,
            resources_released: true,
            ..
        }
    ));
    assert!(
        confirm_cleanup(RecordingCompletion::Abandoned {
            message: "process cleanup unknown".into(),
            staging,
            staging_removed: false,
            resources_released: false
        })
        .is_err()
    );
}
