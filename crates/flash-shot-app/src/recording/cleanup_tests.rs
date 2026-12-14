//! B6b2: bounded recording pipe ownership and cleanup receipts.
use super::*;
use std::{
    fs,
    sync::atomic::{AtomicBool, Ordering},
};

const MODE: &str = "FLASH_SHOT_B6B2_CHILD";
const MARKER: &str = "FLASH_SHOT_B6B2_MARKER";
struct FixtureDir(PathBuf);
impl FixtureDir {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("flash-shot-b6b2-{}", uuid::Uuid::now_v7()));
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
fn fixture(mode: &str) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args([
        "--exact",
        "recording::cleanup_tests::b6b2_child_fixture",
        "--nocapture",
    ])
    .env(MODE, mode)
    .env_remove(MARKER);
    cmd
}

#[allow(clippy::zombie_processes)]
#[test]
fn b6b2_child_fixture() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    // Give the parent time to assign the Windows Job Object.
    thread::sleep(Duration::from_millis(100));
    match mode.as_str() {
        "large" => {
            let out = thread::spawn(|| {
                let mut out = std::io::stdout().lock();
                for n in 0..4096 {
                    writeln!(out, "frame={n}\nprogress=continue").unwrap();
                }
                out.write_all(b"frame=4096\nout_time_us=1000\nprogress=end\n")
                    .unwrap();
                out.flush().unwrap();
            });
            let err = thread::spawn(|| {
                let mut err = std::io::stderr().lock();
                for _ in 0..64 {
                    err.write_all(&[b'x'; 16384]).unwrap();
                }
                err.write_all(b"\nlast diagnostic\n").unwrap();
                err.flush().unwrap();
            });
            out.join().unwrap();
            err.join().unwrap();
        }
        "unterminated" => {
            let mut out = std::io::stdout().lock();
            for _ in 0..20 {
                out.write_all(&[b'x'; 4096]).unwrap();
            }
            out.flush().unwrap();
            thread::sleep(Duration::from_secs(2));
        }
        "inherited" => {
            let marker = std::env::var_os(MARKER).unwrap();
            let _holder = fixture("holder")
                .env(MARKER, marker)
                .stdin(Stdio::null())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap();
            std::io::stdout()
                .write_all(b"frame=1\nprogress=end\n")
                .unwrap();
            std::io::stdout().flush().unwrap();
        }
        "holder" => {
            // On non-Windows the product has no process-tree containment;
            // this fixture is short-lived by design. Windows must kill it.
            thread::sleep(Duration::from_millis(1700));
            fs::write(std::env::var_os(MARKER).unwrap(), b"holder exited normally").unwrap();
        }
        _ => std::process::exit(91),
    }
    std::process::exit(0);
}

#[test]
fn b6b2_large_dual_output_is_drained_and_tail_retained() {
    let resources = Arc::new(AtomicBool::new(true));
    let mut process =
        RecordingProcess::start_command(fixture("large"), Arc::clone(&resources)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let exit = loop {
        assert!(Instant::now() < deadline);
        if let Some(exit) = process.try_wait_for_exit().unwrap() {
            break exit;
        }
        thread::sleep(Duration::from_millis(2));
    };
    assert!(exit.success);
    assert_eq!(process.diagnostics.len(), MAX_DIAGNOSTIC_BYTES);
    assert!(exit.diagnostic.ends_with("last diagnostic"));
    assert_eq!(
        process.progress().unwrap(),
        RecordingProgress {
            frame: Some(4096),
            output_time_us: Some(1000),
            finished: true
        }
    );
    assert!(process.child.is_none() && process.stdout.is_none() && process.stderr.is_none());
    drop(process);
    assert!(resources.load(Ordering::Acquire));
}

#[test]
fn b6b2_inherited_writers_cannot_turn_exit_into_unbounded_join() {
    let dir = FixtureDir::new();
    let marker = dir.path("holder.txt");
    let mut command = fixture("inherited");
    command.env(MARKER, &marker);
    let resources = Arc::new(AtomicBool::new(true));
    let started = Instant::now();
    let mut process = RecordingProcess::start_command(command, Arc::clone(&resources)).unwrap();
    let error = process.wait_for_exit().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
    assert!(error.to_string().contains("did not reach EOF"));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(process.child.is_none() && process.stdout.is_none() && process.stderr.is_none());
    assert!(process.released);
    drop(process);
    assert!(resources.load(Ordering::Acquire));
    #[cfg(windows)]
    {
        // The actual owned Job Object was confirmed empty, not merely closed.
        thread::sleep(Duration::from_millis(1800));
        assert!(!marker.exists(), "owned descendant escaped forced cleanup");
    }
    #[cfg(not(windows))]
    {
        let deadline = Instant::now() + Duration::from_secs(4);
        while !marker.exists() {
            assert!(
                Instant::now() < deadline,
                "bounded test holder failed to exit"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn b6b2_oversized_progress_line_fails_closed() {
    let resources = Arc::new(AtomicBool::new(true));
    let mut process =
        RecordingProcess::start_command(fixture("unterminated"), Arc::clone(&resources)).unwrap();
    let error = process.wait_for_exit().unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("progress line exceeded"));
    drop(process);
    assert!(resources.load(Ordering::Acquire));
}

#[test]
fn b6b2_unconfirmed_resources_preserve_staging_even_if_removable() {
    let dir = FixtureDir::new();
    let staging = dir.path(".current.part.mp4");
    fs::write(&staging, b"possibly in use").unwrap();
    let result = abandon_after_resources(
        &staging,
        "test cleanup fault".into(),
        &AtomicBool::new(false),
    );
    assert!(matches!(
        result,
        RecordingCompletion::Abandoned {
            resources_released: false,
            staging_removed: false,
            ..
        }
    ));
    assert_eq!(fs::read(&staging).unwrap(), b"possibly in use");
}

/// Opt-in only. Use an actual FFmpeg-generated test pattern, never a real
/// capture device. Exercise the same worker, graceful Stop, publication and
/// decode the resulting MP4 rather than treating synthetic bytes as video.
#[test]
fn b6b2_real_ffmpeg_synthetic_mp4_stop_when_requested() {
    if std::env::var_os("FLASH_SHOT_B6B2_REAL_REQUIRED").as_deref() != Some(OsStr::new("1")) {
        return;
    }
    let exe = PathBuf::from(std::env::var_os(FFMPEG_PATH_ENV).expect("explicit FFmpeg executable"));
    assert!(exe.is_file());
    let capabilities = discover().unwrap();
    assert_eq!(capabilities.executable(), exe);
    let dir = FixtureDir::new();
    let output = dir.path("synthetic.mp4");
    let staging = dir.path(".synthetic.part.mp4");
    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-n",
        "-nostats",
        "-stats_period",
        "0.1",
        "-progress",
        "pipe:1",
        "-re",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=64x48:rate=10",
        "-t",
        "8",
        "-an",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    args.push(staging.as_os_str().to_owned());
    let mut control = launch_recording_worker(
        FfmpegCommand {
            executable: exe.clone(),
            arguments: args,
        },
        output.clone(),
        staging.clone(),
        RecordingTarget::Region {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 64,
                bottom: 48,
            },
        },
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut started = false;
    loop {
        assert!(
            Instant::now() < deadline,
            "FFmpeg test pattern did not produce a live frame"
        );
        match control.events.try_recv() {
            Ok(RecordingEvent::Started) => started = true,
            Ok(RecordingEvent::Progress(progress))
                if started && progress.frame.unwrap_or(0) >= 3 =>
            {
                break;
            }
            Ok(RecordingEvent::Failed { message }) => panic!("synthetic FFmpeg failed: {message}"),
            Ok(RecordingEvent::Finished { .. }) => {
                panic!("synthetic FFmpeg finished before the explicit Stop")
            }
            _ => {}
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        control.stop_and_wait(Duration::from_secs(15)).unwrap(),
        RecordingCompletion::Published {
            output: output.clone()
        }
    );
    assert!(control.worker.lock().unwrap().is_none());
    assert!(!staging.exists());
    let bytes = fs::metadata(&output).unwrap().len();
    assert!(bytes > 0);
    // Decode every video frame. A container header alone is not sufficient.
    let mut decode = Command::new(&exe);
    decode
        .args(["-hide_banner", "-v", "error", "-xerror", "-nostdin", "-i"])
        .arg(&output)
        .args(["-map", "0:v:0", "-f", "null", "-"]);
    let decoded = bounded_probe::run_limited(
        ProbeKind::Ffmpeg,
        &mut decode,
        Duration::from_secs(10),
        FFMPEG_PROBE_LIMITS,
        &ProbeCancellation::default(),
    )
    .unwrap();
    assert!(
        decoded.status.success(),
        "{}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    println!(
        "B6B2_REAL_SYNTHETIC_MP4_PASS version={} bytes={bytes} decoded=true worker_joined=true staging_absent=true",
        capabilities.version_label()
    );
}
