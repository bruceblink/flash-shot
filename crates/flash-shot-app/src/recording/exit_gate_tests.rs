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
    assert!(gate.begin_start(&ProbeCancellation::default()).is_err());
    assert_eq!(gate.wait_for_shutdown(Duration::ZERO).unwrap(), None);
}

#[test]
fn b6b1_pending_start_is_not_mistaken_for_idle_and_cannot_launch_after_seal() {
    let gate = RecordingExitGate::default();
    let permit = gate.begin_start(&ProbeCancellation::default()).unwrap();
    assert!(gate.begin_start(&ProbeCancellation::default()).is_err());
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
    let permit = gate.begin_start(&ProbeCancellation::default()).unwrap();
    let source = ProbeCancellationSource::default();
    let token = source.token();
    drop(source);
    gate.begin_shutdown().unwrap();
    assert!(gate.wait_for_shutdown(Duration::ZERO).is_err());
    gate.reopen().unwrap();
    assert!(gate.begin_start(&ProbeCancellation::default()).is_err());
    assert_eq!(
        permit
            .register(&token, || panic!("cancelled permit cannot spawn"))
            .err()
            .unwrap()
            .kind(),
        io::ErrorKind::Interrupted
    );
    drop(permit);
    assert!(gate.begin_start(&ProbeCancellation::default()).is_ok());
}

#[test]
fn b6b1_quit_waits_for_registered_worker_and_publishes_before_success() {
    let dir = FixtureDir::new();
    let gate = RecordingExitGate::default();
    let mut control = register_worker(
        gate.begin_start(&ProbeCancellation::default()).unwrap(),
        &dir,
    );
    assert!(gate.begin_start(&ProbeCancellation::default()).is_err());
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
    let control = register_worker(
        gate.begin_start(&ProbeCancellation::default()).unwrap(),
        &dir,
    );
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
    let control = register_worker(
        gate.begin_start(&ProbeCancellation::default()).unwrap(),
        &dir,
    );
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

#[test]
fn b6b2_probe_pending_cancelled_task_stays_registered_until_drop() {
    let gate = RecordingExitGate::default();
    let source = ProbeCancellationSource::default();
    let token = source.token();
    let permit = gate
        .begin_probe(RecordingProbeKind::Support, &token)
        .unwrap();
    drop(source);
    assert!(
        gate.begin_probe(RecordingProbeKind::Support, &ProbeCancellation::default())
            .is_err()
    );
    assert!(gate.begin_start(&ProbeCancellation::default()).is_err());
    gate.begin_shutdown().unwrap();
    assert_eq!(
        gate.wait_for_shutdown(Duration::ZERO).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    assert_eq!(
        permit
            .run::<()>(|_| panic!("cancelled probe must not start"))
            .unwrap_err()
            .kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(gate.wait_for_shutdown(Duration::ZERO).unwrap(), None);
    assert!(
        gate.begin_probe(RecordingProbeKind::Audio, &ProbeCancellation::default())
            .is_err()
    );
}

#[test]
fn b6b2_probe_shutdown_reaps_two_live_children_before_receipt() {
    use super::super::probe_tests::fixture;
    use crate::bounded_probe::{self, Limits, ProbeKind};
    let gate = RecordingExitGate::default();
    let support = ProbeCancellationSource::default();
    let audio = ProbeCancellationSource::default();
    let a = gate
        .begin_probe(RecordingProbeKind::Support, &support.token())
        .unwrap();
    let b = gate
        .begin_probe(RecordingProbeKind::Audio, &audio.token())
        .unwrap();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let workers: Vec<_> = [a, b]
        .into_iter()
        .map(|permit| {
            let ready_tx = ready_tx.clone();
            thread::spawn(move || {
                permit.run(|token| {
                    let mut ready = Some(ready_tx);
                    bounded_probe::run_limited_with_read_check(
                        ProbeKind::Ffmpeg,
                        &mut fixture("stuck", None),
                        Duration::from_secs(10),
                        Limits {
                            stdout: 4096,
                            stderr: 4096,
                        },
                        token,
                        |_| {
                            if let Some(tx) = ready.take() {
                                tx.send(()).unwrap();
                            }
                            Ok(())
                        },
                    )
                })
            })
        })
        .collect();
    for _ in 0..2 {
        ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    gate.begin_shutdown().unwrap();
    assert_eq!(
        gate.wait_for_shutdown(Duration::from_secs(5)).unwrap(),
        None
    );
    for worker in workers {
        assert_eq!(
            worker.join().unwrap().unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
    }
    assert!(support.token().cleanup_confirmed() && audio.token().cleanup_confirmed());
}

#[test]
fn b6b2_probe_normal_error_and_unstarted_drop_release_admission() {
    use super::super::{probe_tests::fixture, run_probe_command};
    let gate = RecordingExitGate::default();
    let token = ProbeCancellation::default();
    let permit = gate
        .begin_probe(RecordingProbeKind::Support, &token)
        .unwrap();
    let output = permit
        .run(|token| {
            run_probe_command(&mut fixture("nonzero", None), Duration::from_secs(5), token)
        })
        .unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert!(token.cleanup_confirmed());
    let second = gate
        .begin_probe(RecordingProbeKind::Support, &ProbeCancellation::default())
        .unwrap();
    drop(second);
    gate.begin_shutdown().unwrap();
    assert_eq!(gate.wait_for_shutdown(Duration::ZERO).unwrap(), None);
}

#[test]
fn b6b2_probe_unconfirmed_cleanup_is_sticky_across_ui_reopen() {
    let gate = RecordingExitGate::default();
    let token = ProbeCancellation::default();
    let permit = gate.begin_probe(RecordingProbeKind::Audio, &token).unwrap();
    let error = permit
        .run::<()>(|token| {
            // Deterministic injection of the same sticky flag used when the
            // executor cannot verify process cleanup. UI error wrapping must
            // not erase the receipt.
            token.mark_cleanup_unconfirmed();
            Err(io::Error::other("wrapped discovery error"))
        })
        .unwrap_err();
    assert_eq!(error.to_string(), "wrapped discovery error");
    gate.begin_shutdown().unwrap();
    assert!(
        gate.wait_for_shutdown(Duration::ZERO)
            .unwrap_err()
            .to_string()
            .contains("cleanup unconfirmed")
    );
    gate.reopen().unwrap();
    assert!(
        gate.begin_probe(RecordingProbeKind::Support, &ProbeCancellation::default())
            .is_err()
    );
    assert!(gate.begin_start(&ProbeCancellation::default()).is_err());
    gate.begin_shutdown().unwrap();
    assert!(gate.wait_for_shutdown(Duration::ZERO).is_err());
}

#[test]
fn b6b2_probe_running_unwind_never_reports_verified_cleanup() {
    let gate = RecordingExitGate::default();
    let permit = gate
        .begin_probe(RecordingProbeKind::Support, &ProbeCancellation::default())
        .unwrap();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        permit.run::<()>(|_| panic!("test unwind"))
    }));
    assert!(result.is_err());
    gate.begin_shutdown().unwrap();
    assert!(
        gate.wait_for_shutdown(Duration::ZERO)
            .unwrap_err()
            .to_string()
            .contains("cleanup unconfirmed")
    );
}

#[test]
fn b6b2_probe_startup_is_cancelled_by_gate_and_unconfirmed_fault_survives_drop() {
    let gate = RecordingExitGate::default();
    let token = ProbeCancellation::default();
    let mut permit = gate.begin_start(&token).unwrap();
    // Simulate the probe executor observing an unconfirmed cleanup, even
    // when the caller changes the diagnostic error returned to the UI.
    permit
        .run_probe::<()>(|token| {
            token.mark_cleanup_unconfirmed();
            Err(io::Error::other("wrapped startup probe failure"))
        })
        .unwrap_err();
    drop(permit);
    gate.begin_shutdown().unwrap();
    assert_eq!(token.check().unwrap_err().kind(), io::ErrorKind::Other);
    assert!(
        gate.wait_for_shutdown(Duration::ZERO)
            .unwrap_err()
            .to_string()
            .contains("startup probe resource cleanup unconfirmed")
    );

    let gate = RecordingExitGate::default();
    let token = ProbeCancellation::default();
    let permit = gate.begin_start(&token).unwrap();
    gate.begin_shutdown().unwrap();
    assert_eq!(
        token.check().unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert!(gate.wait_for_shutdown(Duration::ZERO).is_err());
    drop(permit);
    assert_eq!(gate.wait_for_shutdown(Duration::ZERO).unwrap(), None);
}

// Fail only the first cleanup operation at the production cleanup boundary.
// The original real child and Job Object are retained by its token. No
// global process enumeration, arbitrary PID termination or desktop access.
#[cfg(windows)]
fn retain_live_probe_for_retry(
    token: &ProbeCancellation,
) -> (std::os::windows::io::OwnedHandle, io::Error) {
    use super::super::probe_tests::fixture;
    use crate::bounded_probe::{self, ProbeKind, ProcessGroup};
    use std::os::windows::io::AsHandle;

    let dir = FixtureDir::new();
    let marker = dir.path("ready.txt");
    let group = ProcessGroup::create().unwrap();
    let mut child = bounded_probe::spawn(
        &mut fixture("stuck", Some(&marker)),
        &group,
        ProbeKind::Ffmpeg,
    )
    .unwrap();
    // Wait for the test harness to enter the fixture before closing its
    // output pipes. Otherwise a startup write could race pipe closure.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.is_file() {
        assert!(Instant::now() < deadline, "probe fixture did not start");
        assert!(child.try_wait().unwrap().is_none());
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(fs::read_to_string(&marker).unwrap(), child.id().to_string());
    assert!(child.try_wait().unwrap().is_none());
    assert_eq!(
        group.wait_for_empty(Duration::ZERO).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    let handle = child.as_handle().try_clone_to_owned().unwrap();
    let error = bounded_probe::cleanup_owned_probe(
        child,
        group,
        ProbeKind::Ffmpeg,
        token,
        &io::Error::new(io::ErrorKind::Interrupted, "fixture probe cancelled"),
        |_, _| Err(io::Error::other("injected first cleanup failure")),
    )
    .unwrap_err();
    assert!(error.to_string().contains("injected first cleanup failure"));
    assert!(!token.cleanup_confirmed());
    (handle, error)
}

#[cfg(windows)]
fn probe_handle_has_exited(handle: &std::os::windows::io::OwnedHandle) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::WaitForSingleObject,
    };
    // SAFETY: this is a live duplicate of the exact child process handle.
    let status = unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) };
    assert!(matches!(status, WAIT_OBJECT_0 | WAIT_TIMEOUT));
    status == WAIT_OBJECT_0
}

#[cfg(windows)]
#[test]
fn b6b2_probe_retry_reaps_all_retained_jobs_before_quit() {
    let gate = RecordingExitGate::default();
    let tokens = [ProbeCancellation::default(), ProbeCancellation::default()];
    let permits = [
        gate.begin_probe(RecordingProbeKind::Support, &tokens[0])
            .unwrap(),
        gate.begin_probe(RecordingProbeKind::Audio, &tokens[1])
            .unwrap(),
    ];
    let mut handles = Vec::new();
    for permit in permits {
        permit
            .run::<()>(|token| {
                let (handle, error) = retain_live_probe_for_retry(token);
                handles.push(handle);
                Err(error)
            })
            .unwrap_err();
    }

    // Exhausted observation budget must preserve both exact resources and
    // block new admission. A subsequent explicit Quit retries within budget.
    gate.begin_shutdown().unwrap();
    assert!(gate.wait_for_shutdown(Duration::ZERO).is_err());
    assert!(
        handles
            .iter()
            .all(|handle| !probe_handle_has_exited(handle))
    );
    gate.reopen().unwrap();
    assert!(gate.begin_start(&ProbeCancellation::default()).is_err());
    assert!(
        gate.begin_probe(RecordingProbeKind::Support, &ProbeCancellation::default())
            .is_err()
    );

    gate.begin_shutdown().unwrap();
    assert_eq!(
        gate.wait_for_shutdown(Duration::from_secs(5)).unwrap(),
        None
    );
    assert!(handles.iter().all(probe_handle_has_exited));
    for token in tokens {
        assert!(token.cleanup_confirmed());
        // Cleanup confirmation does not make an old request reusable.
        assert_eq!(
            token.check().unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
    }
    gate.reopen().unwrap();
    assert!(gate.begin_start(&ProbeCancellation::default()).is_ok());
}

#[cfg(windows)]
#[test]
fn b6b2_probe_retry_does_not_clear_an_unrelated_unknown_fault() {
    let gate = RecordingExitGate::default();
    let unknown = ProbeCancellation::default();
    let retained = ProbeCancellation::default();
    let unknown_permit = gate
        .begin_probe(RecordingProbeKind::Support, &unknown)
        .unwrap();
    let retained_permit = gate
        .begin_probe(RecordingProbeKind::Audio, &retained)
        .unwrap();
    unknown_permit
        .run::<()>(|token| {
            token.mark_cleanup_unconfirmed();
            Err(io::Error::other("ownership unknown"))
        })
        .unwrap_err();
    let mut observed = None;
    retained_permit
        .run::<()>(|token| {
            let (handle, error) = retain_live_probe_for_retry(token);
            observed = Some(handle);
            Err(error)
        })
        .unwrap_err();

    gate.begin_shutdown().unwrap();
    let error = gate.wait_for_shutdown(Duration::from_secs(5)).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("without retained ownership evidence")
    );
    assert!(probe_handle_has_exited(&observed.unwrap()));
    assert!(retained.cleanup_confirmed());
    assert!(!unknown.cleanup_confirmed());
    gate.reopen().unwrap();
    assert!(gate.begin_start(&ProbeCancellation::default()).is_err());
    gate.begin_shutdown().unwrap();
    assert!(gate.wait_for_shutdown(Duration::ZERO).is_err());
}

#[cfg(windows)]
#[test]
fn b6b2_startup_probe_retry_preserves_ownership_after_permit_drop() {
    let gate = RecordingExitGate::default();
    let token = ProbeCancellation::default();
    let mut permit = gate.begin_start(&token).unwrap();
    let mut observed = None;
    permit
        .run_probe::<()>(|token| {
            let (handle, error) = retain_live_probe_for_retry(token);
            observed = Some(handle);
            Err(error)
        })
        .unwrap_err();
    drop(permit);
    assert!(gate.begin_start(&ProbeCancellation::default()).is_err());
    gate.begin_shutdown().unwrap();
    assert_eq!(
        gate.wait_for_shutdown(Duration::from_secs(5)).unwrap(),
        None
    );
    assert!(probe_handle_has_exited(&observed.unwrap()));
    assert!(token.cleanup_confirmed());
    assert_eq!(
        token.check().unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
}
