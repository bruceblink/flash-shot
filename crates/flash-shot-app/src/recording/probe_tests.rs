//! B5-Probe: independent read-only FFmpeg command regressions. No devices.
use super::{
    DEVICE_ARGUMENTS, FFMPEG_PATH_ENV, FFMPEG_PROBE_LIMITS, FFMPEG_PROBE_TIMEOUT, FORMAT_ARGUMENTS,
    ProbeCancellation, ProbeCancellationSource, VERSION_ARGUMENTS, combined_output, discover,
    parse_dshow_audio_devices, require_probe_success, run_probe_command, run_probe_output,
};
use crate::bounded_probe::{self, ProbeKind, ProcessGroup};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FIXTURE: &str = "FLASH_SHOT_B5_PROBE_CHILD";
const MARKER: &str = "FLASH_SHOT_B5_PROBE_MARKER";
const MIB: usize = 1024 * 1024;
const TEST_TIMEOUT: Duration = FFMPEG_PROBE_TIMEOUT;
static NEXT_MARKER: AtomicUsize = AtomicUsize::new(0);

struct Marker(PathBuf);
impl Marker {
    fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Self(std::env::temp_dir().join(format!(
            "flash-shot-b5-probe-{}-{}-{now}.txt",
            std::process::id(),
            NEXT_MARKER.fetch_add(1, Ordering::Relaxed)
        )))
    }
    fn wait(&self) {
        let deadline = Instant::now() + TEST_TIMEOUT;
        while !self.0.is_file() {
            assert!(Instant::now() < deadline, "probe fixture did not start");
            thread::sleep(Duration::from_millis(2));
        }
    }
}
impl Drop for Marker {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(self.0.with_extension("part"));
    }
}
pub(super) fn fixture(mode: &str, marker: Option<&Path>) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args([
        "--exact",
        "recording::probe_tests::b5_probe_child_fixture",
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
    let block = [byte; 16 * 1024];
    for _ in 0..count / block.len() {
        writer.write_all(&block).unwrap();
    }
    writer.write_all(&block[..count % block.len()]).unwrap();
    writer.flush().unwrap();
}

#[allow(clippy::zombie_processes)]
#[test]
fn b5_probe_child_fixture() {
    let Ok(mode) = std::env::var(FIXTURE) else {
        return;
    };
    thread::sleep(Duration::from_millis(100));
    if let Some(path) = std::env::var_os(MARKER) {
        let path = PathBuf::from(path);
        let part = path.with_extension("part");
        fs::write(&part, std::process::id().to_string()).unwrap();
        fs::rename(part, path).unwrap();
    }
    match mode.as_str() {
        "stdout" => write_bytes(std::io::stdout().lock(), b'O', MIB),
        "stderr" => write_bytes(std::io::stderr().lock(), b'E', MIB),
        "both" => {
            let out = thread::spawn(|| write_bytes(std::io::stdout().lock(), b'O', MIB));
            let err = thread::spawn(|| write_bytes(std::io::stderr().lock(), b'E', MIB));
            out.join().unwrap();
            err.join().unwrap();
        }
        "stdout-over" => write_bytes(
            std::io::stdout().lock(),
            b'O',
            FFMPEG_PROBE_LIMITS.stdout + 1,
        ),
        "stderr-over" => write_bytes(
            std::io::stderr().lock(),
            b'E',
            FFMPEG_PROBE_LIMITS.stderr + 1,
        ),
        "stderr-at-limit" => {
            write_bytes(std::io::stderr().lock(), b'E', FFMPEG_PROBE_LIMITS.stderr)
        }
        "nonzero" => {
            std::io::stderr().write_all(b"[dshow @ 000001] DirectShow audio devices\n[dshow @ 000001]  \"Microphone (fixture)\"\n").unwrap();
            std::io::stderr().flush().unwrap();
            std::process::exit(7);
        }
        "stuck" => thread::sleep(Duration::from_secs(30)),
        #[cfg(windows)]
        "closed-pipe-descendant" => {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};

            // Redirecting a descendant's standard streams to NUL does not
            // prevent Windows from inheriting other inheritable handles.
            // Clear inheritance on these original probe pipe writers before
            // spawning, so this fixture exercises the live-Job/closed-pipe
            // path, not the existing inherited-writer timeout path.
            for handle in [
                std::io::stdout().as_raw_handle(),
                std::io::stderr().as_raw_handle(),
            ] {
                // SAFETY: these are the fixture's own live standard handles;
                // only their inheritance flag is changed, not their ownership.
                let ok = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
                assert_ne!(
                    ok,
                    0,
                    "could not clear pipe inheritance: {}",
                    io::Error::last_os_error()
                );
            }
            let _child = fixture("stuck", None)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            std::process::exit(0);
        }
        "inherited" => {
            let _child = fixture("stuck", None)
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

#[test]
fn b5_probe_all_large_output_paths_preserve_exact_bytes() {
    for mode in ["stdout", "stderr", "both"] {
        let output = run_probe_command(
            &mut fixture(mode, None),
            TEST_TIMEOUT,
            &ProbeCancellation::default(),
        )
        .unwrap();
        assert!(output.status.success());
        if mode != "stderr" {
            assert!((MIB..=MIB + 4096).contains(&output.stdout.len()));
            assert!(
                output.stdout[output.stdout.len() - MIB..]
                    .iter()
                    .all(|b| *b == b'O')
            );
        } else {
            assert!(output.stdout.len() <= 4096);
        }
        if mode != "stdout" {
            assert_eq!(output.stderr.len(), MIB);
            assert!(output.stderr.iter().all(|b| *b == b'E'));
        } else {
            assert!(output.stderr.is_empty());
        }
    }
}

#[test]
fn b5_probe_caps_reject_without_truncation_and_exact_boundary_succeeds() {
    for (mode, stream) in [("stdout-over", "stdout"), ("stderr-over", "stderr")] {
        let error = run_probe_command(
            &mut fixture(mode, None),
            TEST_TIMEOUT,
            &ProbeCancellation::default(),
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("FFmpeg probe {stream} output exceeds"))
        );
        assert!(!error.to_string().contains("cleanup failed"));
    }
    let output = run_probe_command(
        &mut fixture("stderr-at-limit", None),
        TEST_TIMEOUT,
        &ProbeCancellation::default(),
    )
    .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stderr.len(), FFMPEG_PROBE_LIMITS.stderr);
    assert!(output.stderr.iter().all(|b| *b == b'E'));
}

#[test]
fn b5_probe_nonzero_device_listing_is_preserved_but_regular_probe_rejects() {
    let output = run_probe_command(
        &mut fixture("nonzero", None),
        TEST_TIMEOUT,
        &ProbeCancellation::default(),
    )
    .unwrap();
    assert_eq!(output.status.code(), Some(7));
    let listing = combined_output(&output);
    assert_eq!(
        parse_dshow_audio_devices(&listing),
        ["Microphone (fixture)"]
    );
    let error = require_probe_success(output, VERSION_ARGUMENTS).unwrap_err();
    assert!(error.to_string().contains("FFmpeg probe"));
    assert!(error.to_string().contains("exited with"));
}

#[test]
fn b5_probe_timeout_and_inherited_writers_use_the_same_deadline() {
    for mode in ["stuck", "inherited"] {
        let marker = Marker::new();
        let started = Instant::now();
        let error = run_probe_command(
            &mut fixture(mode, Some(&marker.0)),
            Duration::from_secs(2),
            &ProbeCancellation::default(),
        )
        .unwrap_err();
        assert!(marker.0.exists(), "{mode} must have started");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{mode}: {error}");
        assert!(started.elapsed() < Duration::from_secs(7));
    }
}

#[test]
fn b5_probe_cancelled_request_stops_child_and_does_not_start_next_probe() {
    let owner = ProbeCancellationSource::default();
    let token = owner.token();
    let worker_token = token.clone();
    let marker = Marker::new();
    let path = marker.0.clone();
    let worker = thread::spawn(move || {
        run_probe_command(
            &mut fixture("stuck", Some(&path)),
            TEST_TIMEOUT,
            &worker_token,
        )
    });
    marker.wait();
    drop(owner);
    assert_eq!(
        worker.join().unwrap().unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    let next = Marker::new();
    assert_eq!(
        run_probe_command(&mut fixture("stuck", Some(&next.0)), TEST_TIMEOUT, &token)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Interrupted
    );
    assert!(!next.0.exists());
}

#[test]
fn b5_probe_live_read_error_and_owned_child_reap() {
    let marker = Marker::new();
    let error = bounded_probe::run_limited_with_read_check(
        ProbeKind::Ffmpeg,
        &mut fixture("stuck", Some(&marker.0)),
        TEST_TIMEOUT,
        FFMPEG_PROBE_LIMITS,
        &ProbeCancellation::default(),
        |stream| {
            if stream == "stderr" && marker.0.is_file() {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected FFmpeg read failure",
                ))
            } else {
                Ok(())
            }
        },
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(error.to_string(), "injected FFmpeg read failure");
    let group = ProcessGroup::create().unwrap();
    let marker = Marker::new();
    let mut child = bounded_probe::spawn(
        &mut fixture("stuck", Some(&marker.0)),
        &group,
        ProbeKind::Ffmpeg,
    )
    .unwrap();
    marker.wait();
    bounded_probe::stop(&mut child, &group).unwrap();
    assert!(child.try_wait().unwrap().is_some());
}

#[test]
fn b5_probe_missing_executable_and_read_only_arguments() {
    let missing = Marker::new();
    let error = run_probe_output(
        missing.0.as_os_str(),
        VERSION_ARGUMENTS,
        &ProbeCancellation::default(),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(error.to_string().contains("could not start FFmpeg"));
    assert_eq!(VERSION_ARGUMENTS, ["-hide_banner", "-version"]);
    assert_eq!(FORMAT_ARGUMENTS, ["-hide_banner", "-formats"]);
    assert_eq!(DEVICE_ARGUMENTS, ["-hide_banner", "-devices"]);
}

#[test]
fn b5_probe_real_ffmpeg_support_when_requested() {
    if std::env::var_os("FLASH_SHOT_B5_PROBE_REAL_REQUIRED").as_deref()
        != Some(std::ffi::OsStr::new("1"))
    {
        return;
    }
    let exe = std::env::var_os(FFMPEG_PATH_ENV).expect("explicit FFmpeg executable");
    assert!(Path::new(&exe).is_file());
    let capabilities = discover().unwrap();
    assert!(!capabilities.version().trim().is_empty());
    assert!(!capabilities.input_formats().is_empty());
    assert_eq!(capabilities.executable(), Path::new(&exe));
    #[cfg(windows)]
    assert!(
        capabilities.supports_display_capture(),
        "Windows FFmpeg capture input required"
    );
    println!(
        "B5_PROBE_REAL_SUPPORT_PASS version={} inputs={} display={}",
        capabilities.version_label(),
        capabilities.input_formats().len(),
        capabilities.supports_display_capture()
    );
}

#[cfg(windows)]
#[test]
fn b6b2_probe_closed_pipes_with_live_job_member_rejects_success() {
    let token = ProbeCancellation::default();
    let error = run_probe_command(
        &mut fixture("closed-pipe-descendant", None),
        TEST_TIMEOUT,
        &token,
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Job Object was not confirmed empty"),
        "{error}"
    );
    assert!(token.cleanup_confirmed());
}

/// Only explicitly requested isolated Windows jobs query the actual input inventory.
/// A successful report does not assert that an input was opened or recorded.
#[cfg(windows)]
#[test]
fn s2b_real_audio_inventory_when_requested() {
    let Some(report_path) = std::env::var_os("FLASH_SHOT_S2B_AUDIO_PREFLIGHT_REPORT") else {
        return;
    };
    use super::{AudioSource, discover_audio_inventory};

    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
        Ok("github-hosted")
    );
    let exe = std::env::var_os(FFMPEG_PATH_ENV).expect("explicit FFmpeg executable");
    assert!(Path::new(&exe).is_file());
    let capabilities = discover().unwrap();
    assert_eq!(capabilities.executable(), Path::new(&exe));
    let cancellation = ProbeCancellation::default();
    let inventory = discover_audio_inventory(&capabilities, &cancellation).unwrap();
    assert!(cancellation.cleanup_confirmed());
    let microphones = inventory
        .sources
        .iter()
        .filter_map(|source| match source {
            AudioSource::Microphone { device } => Some(device),
            AudioSource::SystemAudio { .. } => None,
        })
        .collect::<Vec<_>>();
    let systems = inventory
        .sources
        .iter()
        .filter_map(|source| match source {
            AudioSource::SystemAudio { device } => Some(device),
            AudioSource::Microphone { .. } => None,
        })
        .collect::<Vec<_>>();
    let dshow = capabilities.supports_microphone_capture();
    let wasapi = capabilities.supports_system_audio_capture();
    assert_eq!(inventory.dshow_listing.is_some(), dshow);
    if let Some(listing) = &inventory.dshow_listing {
        assert!(
            !listing.trim().is_empty(),
            "empty DirectShow listing output"
        );
    }
    assert!(dshow || microphones.is_empty());
    assert_eq!(
        systems
            .iter()
            .map(|source| source.as_str())
            .collect::<Vec<_>>(),
        if wasapi { vec!["default"] } else { vec![] }
    );
    let report = serde_json::json!({
        "schema_version": 1,
        "ffmpeg_executable": capabilities.executable(),
        "ffmpeg_version": capabilities.version(),
        "dshow_supported": dshow,
        "wasapi_supported": wasapi,
        "dshow_listing": inventory.dshow_listing,
        "microphone_candidates": microphones,
        "system_audio_candidates": systems,
        "microphone_status": if !dshow { "backend_unsupported" } else if microphones.is_empty() {
            "no_candidate_listed"
        } else { "candidate_listed_unverified" },
        "system_audio_status": if wasapi { "default_candidate_unverified" } else { "backend_unsupported" },
        "capture_performed": false,
        "capture_verified": false,
        "probe_cleanup_confirmed": true,
    });
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(report_path)
        .unwrap();
    serde_json::to_writer_pretty(&mut file, &report).unwrap();
    file.sync_all().unwrap();
    println!(
        "S2B_AUDIO_PREFLIGHT_PASS dshow={dshow} microphone_candidates={} wasapi={wasapi} capture_verified=false",
        microphones.len()
    );
}

/// Explicit hosted-Windows preflight of native metadata only. Ordinary test
/// runs never call Core Audio, and this probe never activates IAudioClient.
#[cfg(windows)]
#[test]
fn s2b_real_native_render_inventory_when_requested() {
    let Some(report_path) = std::env::var_os("FLASH_SHOT_S2B_CORE_AUDIO_REPORT") else {
        return;
    };
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
        Ok("github-hosted")
    );
    let inventory = flash_shot_infra_windows::audio_endpoint::discover_render_endpoints().unwrap();
    let ids = inventory.active_ids();
    let default_id = inventory.default_multimedia_id();
    assert!(default_id.is_none_or(|id| ids.iter().any(|candidate| candidate == id)));
    let report = serde_json::json!({
        "schema_version": 1,
        "source": "Windows Core Audio IMMDeviceEnumerator",
        "flow": "render",
        "state": "active",
        "default_role": "multimedia",
        "active_endpoint_ids": ids,
        "default_endpoint_id": default_id,
        "native_loopback_verified": false,
        "capture_performed": false,
        "capture_verified": false,
    });
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(report_path)
        .unwrap();
    serde_json::to_writer_pretty(&mut file, &report).unwrap();
    file.sync_all().unwrap();
    println!(
        "S2B_CORE_AUDIO_INVENTORY_PASS active_endpoints={} default_present={} loopback_verified=false",
        ids.len(),
        default_id.is_some()
    );
}
