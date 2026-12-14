use super::{OcrCancellation, OcrCancellationSource};
use crate::bounded_probe::{
    self, CHUNK_BYTES, Limits, POLL_INTERVAL, PipeRead, ProbeKind, ProcessGroup, REAP_TIMEOUT, stop,
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicUsize,
    time::{SystemTime, UNIX_EPOCH},
};
use std::{
    io,
    process::{Command, Stdio},
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant},
};

const FIXTURE: &str = "FLASH_SHOT_B5_OCR_CHILD";
const MARKER: &str = "FLASH_SHOT_B5_OCR_MARKER";
const PAYLOAD: usize = 1024 * 1024;
const TEST_TIMEOUT: Duration = Duration::from_secs(10);
static NEXT_MARKER: AtomicUsize = AtomicUsize::new(0);

struct Marker(PathBuf);

impl Marker {
    fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Self(std::env::temp_dir().join(format!(
            "flash-shot-b5-ocr-{}-{}-{now}.txt",
            std::process::id(),
            NEXT_MARKER.fetch_add(1, Ordering::Relaxed)
        )))
    }

    fn wait(&self) {
        let deadline = Instant::now() + TEST_TIMEOUT;
        while !self.0.is_file() {
            assert!(Instant::now() < deadline, "child did not reach its marker");
            thread::sleep(POLL_INTERVAL);
        }
    }

    fn pid(&self) -> u32 {
        self.wait();
        // The fixture writes the ID before atomically publishing the marker.
        fs::read_to_string(&self.0).unwrap().trim().parse().unwrap()
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(self.0.with_extension("part"));
    }
}

fn fixture(mode: &str, marker: Option<&Path>) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args([
        "--exact",
        "ocr::command::tests::b5_ocr_child_fixture",
        "--nocapture",
    ])
    .env(FIXTURE, mode)
    .env_remove(MARKER);
    if let Some(marker) = marker {
        cmd.env(MARKER, marker);
    }
    cmd
}

fn write_bytes(mut writer: impl Write, byte: u8, count: usize) {
    let block = [byte; CHUNK_BYTES];
    for _ in 0..count / block.len() {
        writer.write_all(&block).unwrap();
    }
    writer.write_all(&block[..count % block.len()]).unwrap();
    writer.flush().unwrap();
}

// This test is inert during ordinary execution. Only an explicitly created
// test child receives the mode, so it never exits the parent libtest process.
// The inherited-writer fixture intentionally exits before its descendant;
// the tested runner owns and terminates that process group on timeout.
#[allow(clippy::zombie_processes)]
#[test]
fn b5_ocr_child_fixture() {
    let Ok(mode) = std::env::var(FIXTURE) else {
        return;
    };
    // The bounded runner immediately assigns the Windows Job Object. Delay
    // fixture activity until the parent has had a chance to own the child.
    thread::sleep(Duration::from_millis(100));
    if let Some(path) = std::env::var_os(MARKER) {
        let path = PathBuf::from(path);
        let part = path.with_extension("part");
        fs::write(&part, std::process::id().to_string()).unwrap();
        fs::rename(part, path).unwrap();
    }
    match mode.as_str() {
        "small" => write_bytes(std::io::stdout().lock(), b'Q', 32),
        "stdout" => write_bytes(std::io::stdout().lock(), b'O', PAYLOAD),
        "stderr" => write_bytes(std::io::stderr().lock(), b'E', PAYLOAD),
        "both" => {
            let out = thread::spawn(|| write_bytes(std::io::stdout().lock(), b'O', PAYLOAD));
            let err = thread::spawn(|| write_bytes(std::io::stderr().lock(), b'E', PAYLOAD));
            out.join().unwrap();
            err.join().unwrap();
        }
        "overflow" => write_bytes(std::io::stdout().lock(), b'O', PAYLOAD * 3),
        "nonzero" => {
            std::io::stderr().write_all(b"expected OCR error").unwrap();
            std::io::stderr().flush().unwrap();
            std::process::exit(7);
        }
        "stuck" => thread::sleep(Duration::from_secs(30)),
        "inherited" => {
            // Parent exits, grandchild inherits the same pipes and keeps
            // them open. This must not turn EOF draining into an unbounded wait.
            let mut child = fixture("stuck", None);
            let _child = child
                .stdin(Stdio::null())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap();
            std::process::exit(0);
        }
        _ => std::process::exit(90),
    }
    std::process::exit(0);
}

fn limits() -> Limits {
    Limits {
        stdout: 2 * PAYLOAD,
        stderr: 2 * PAYLOAD,
    }
}

fn assert_payload(out: &[u8], value: u8) {
    assert!(out.len() >= PAYLOAD && out.len() <= PAYLOAD + 4096);
    assert!(out[out.len() - PAYLOAD..].iter().all(|byte| *byte == value));
}

#[test]
fn b5_ocr_stdout_and_stderr_and_both_large_outputs_are_exact() {
    for mode in ["stdout", "stderr", "both"] {
        let output = bounded_probe::run_limited(
            ProbeKind::Ocr,
            &mut fixture(mode, None),
            TEST_TIMEOUT,
            limits(),
            &OcrCancellation::default(),
        )
        .unwrap();
        assert!(output.status.success(), "{mode}");
        if mode != "stderr" {
            assert_payload(&output.stdout, b'O');
        } else {
            assert!(output.stdout.len() <= 4096);
        }
        if mode != "stdout" {
            assert_eq!(output.stderr.len(), PAYLOAD);
            assert!(output.stderr.iter().all(|byte| *byte == b'E'));
        } else {
            assert!(output.stderr.is_empty());
        }
    }
}

#[test]
fn b5_ocr_small_output_and_nonzero_exit_are_preserved() {
    let output = bounded_probe::run_limited(
        ProbeKind::Ocr,
        &mut fixture("small", None),
        TEST_TIMEOUT,
        limits(),
        &OcrCancellation::default(),
    )
    .unwrap();
    assert!(output.status.success());
    assert!(output.stdout.ends_with(&[b'Q'; 32]));
    let output = bounded_probe::run_limited(
        ProbeKind::Ocr,
        &mut fixture("nonzero", None),
        TEST_TIMEOUT,
        limits(),
        &OcrCancellation::default(),
    )
    .unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(output.stderr, b"expected OCR error");
}

#[test]
fn b5_ocr_output_cap_rejects_instead_of_truncating_success() {
    let error = bounded_probe::run_limited(
        ProbeKind::Ocr,
        &mut fixture("overflow", None),
        TEST_TIMEOUT,
        limits(),
        &OcrCancellation::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("stdout output exceeds"));
    assert!(!error.to_string().contains("cleanup failed"));
    let error = bounded_probe::run_limited(
        ProbeKind::Ocr,
        &mut fixture("stderr", None),
        TEST_TIMEOUT,
        Limits {
            stdout: 8192,
            stderr: PAYLOAD - 1,
        },
        &OcrCancellation::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("stderr output exceeds"));
    assert!(!error.to_string().contains("cleanup failed"));
}

#[test]
fn b5_ocr_timeout_reaps_direct_child_and_inherited_pipe_is_bounded() {
    for mode in ["stuck", "inherited"] {
        let marker = Marker::new();
        let start = Instant::now();
        let error = bounded_probe::run_limited(
            ProbeKind::Ocr,
            &mut fixture(mode, Some(&marker.0)),
            Duration::from_secs(2),
            limits(),
            &OcrCancellation::default(),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{mode}: {error}");
        assert!(start.elapsed() < Duration::from_secs(7));
        // A completed, bounded stop() has successfully reaped the direct child.
        assert!(marker.pid() > 0);
    }
}

#[test]
fn b5_ocr_active_and_pre_spawn_cancellation_are_bounded() {
    let source = OcrCancellationSource::default();
    let token = source.token();
    let marker = Marker::new();
    let path = marker.0.clone();
    let started = Instant::now();
    let worker = thread::spawn(move || {
        bounded_probe::run_limited(
            ProbeKind::Ocr,
            &mut fixture("stuck", Some(&path)),
            TEST_TIMEOUT,
            limits(),
            &token,
        )
    });
    assert!(marker.pid() > 0);
    drop(source);
    let error = worker.join().unwrap().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(started.elapsed() < TEST_TIMEOUT + REAP_TIMEOUT);
    let source = OcrCancellationSource::default();
    let token = source.token();
    drop(source);
    let marker = Marker::new();
    let error = bounded_probe::run_limited(
        ProbeKind::Ocr,
        &mut fixture("stuck", Some(&marker.0)),
        TEST_TIMEOUT,
        limits(),
        &token,
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(!marker.0.exists());
}

#[test]
fn b5_ocr_pipe_read_failure_and_exact_retention_boundary() {
    let mut pipe = Some(());
    let mut data = Vec::new();
    let error =
        bounded_probe::drain_turn(ProbeKind::Ocr, &mut pipe, &mut data, 4, "stdout", |_, _| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected read failure",
            ))
        })
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert!(data.is_empty());
    assert!(
        bounded_probe::drain_turn(
            ProbeKind::Ocr,
            &mut pipe,
            &mut data,
            4,
            "stdout",
            |_, buf| {
                buf[..4].copy_from_slice(b"test");
                Ok(PipeRead::Bytes(4))
            }
        )
        .unwrap()
    );
    assert_eq!(data, b"test");
    assert!(
        bounded_probe::drain_turn(
            ProbeKind::Ocr,
            &mut pipe,
            &mut data,
            4,
            "stdout",
            |_, _| Ok(PipeRead::Closed)
        )
        .unwrap()
    );
    assert!(pipe.is_none());
    let mut pipe = Some(());
    let error = bounded_probe::drain_turn(
        ProbeKind::Ocr,
        &mut pipe,
        &mut data,
        4,
        "stdout",
        |_, buf| {
            assert_eq!(buf.len(), 1);
            Ok(PipeRead::Bytes(1))
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("output exceeds"));
    assert_eq!(data, b"test");
}

#[test]
fn b5_ocr_stop_reaps_a_real_owned_child() {
    let group = ProcessGroup::create().unwrap();
    let marker = Marker::new();
    let mut child = bounded_probe::spawn(
        &mut fixture("stuck", Some(&marker.0)),
        &group,
        ProbeKind::Ocr,
    )
    .unwrap();
    marker.wait();
    stop(&mut child, &group).unwrap();
    assert!(child.try_wait().unwrap().is_some());
}

#[test]
fn b5_ocr_read_failure_after_spawn_uses_bounded_cleanup() {
    let marker = Marker::new();
    let mut seen = false;
    let started = Instant::now();
    let error = bounded_probe::run_limited_with_read_check(
        ProbeKind::Ocr,
        &mut fixture("stuck", Some(&marker.0)),
        TEST_TIMEOUT,
        limits(),
        &OcrCancellation::default(),
        |stream| {
            if stream == "stderr" && marker.0.is_file() {
                seen = true;
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected live pipe read failure",
                ))
            } else {
                Ok(())
            }
        },
    )
    .unwrap_err();
    assert!(seen);
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(error.to_string(), "injected live pipe read failure");
    assert!(marker.pid() > 0);
    assert!(started.elapsed() < TEST_TIMEOUT + REAP_TIMEOUT);
}
