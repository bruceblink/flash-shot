//! Runs isolated real Windows Copy acceptance sessions and aggregates their timing evidence.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use sha2::Digest;

use super::portable::*;

#[cfg(windows)]
use flash_shot::platform::process_group::ProcessGroup;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[path = "native/reports.rs"]
mod reports;
use reports::*;

pub(super) fn entrypoint() {
    let result = Options::parse()
        .map_err(io::Error::other)
        .and_then(|options| ensure_authorized(&options).and_then(|()| run_batch(options)));
    if let Err(error) = result {
        eprintln!("overlay Copy batch failed: {error}");
        process::exit(1);
    }
}

fn run_batch(options: Options) -> io::Result<()> {
    #[cfg(not(windows))]
    {
        let _ = options;
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "overlay Copy batch is currently Windows-only",
        ));
    }
    #[cfg(windows)]
    {
        let runner = resolve_runner(options.runner.as_deref())?;
        if !runner.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!(
                    "overlay interaction runner does not exist: {}",
                    runner.display()
                ),
            ));
        }
        let requested_output_root = if options.output_dir.is_absolute() {
            options.output_dir.clone()
        } else {
            std::path::absolute(&options.output_dir)?
        };
        fs::create_dir_all(&requested_output_root)?;
        let output_root = requested_output_root.join(format!(
            "session-{}-{}",
            unix_timestamp_ms(),
            process::id()
        ));
        fs::create_dir_all(&output_root)?;
        let started = Instant::now();
        let started_unix_ms = unix_timestamp_ms();
        let mut iterations = Vec::with_capacity(options.warmup + options.iterations);
        let mut failures = Vec::new();
        let mut samples = Vec::new();
        let mut display = None;
        let mut consistent_display = true;
        let mut sample_clock = String::new();
        let mut sample_boundary = String::new();
        let mut stopped_early = false;

        for index in 0..options.warmup {
            let outcome = run_iteration(&runner, &output_root, "warmup", index + 1, &options)?;
            if let Some(parsed) = outcome.parsed.as_ref() {
                consistent_display &= merge_display(&mut display, &parsed.display);
            }
            if let Some(failure) = outcome.failure {
                failures.push(failure);
            }
            iterations.push(outcome.report);
            if !outcome.safe_to_continue {
                stopped_early = true;
                break;
            }
        }
        if !stopped_early {
            for index in 0..options.iterations {
                let outcome = run_iteration(&runner, &output_root, "sample", index + 1, &options)?;
                if let Some(parsed) = outcome.parsed.as_ref() {
                    let display_matches = merge_display(&mut display, &parsed.display);
                    consistent_display &= display_matches;
                    if parsed.status == "passed"
                        && parsed.cleanup_safe
                        && parsed.exact_match
                        && parsed.production_clipboard
                        && display_matches
                    {
                        samples.push(LatencySample {
                            iteration: index + 1,
                            latency_ms: parsed.copy_latency_ms,
                        });
                        if sample_clock.is_empty() {
                            sample_clock.clone_from(&parsed.timing_clock);
                            sample_boundary.clone_from(&parsed.timing_boundary);
                        }
                    }
                }
                if let Some(failure) = outcome.failure {
                    failures.push(failure);
                }
                iterations.push(outcome.report);
                if !outcome.safe_to_continue {
                    stopped_early = true;
                    break;
                }
            }
        }

        let valid_samples = samples.len();
        let summary = latency_summary(samples);
        let completed_iterations = iterations
            .iter()
            .filter(|iteration| iteration.phase == "sample")
            .count();
        let warmup_failure_count = failures
            .iter()
            .filter(|failure| failure.phase == "warmup")
            .count();
        let failure_count = failures
            .iter()
            .filter(|failure| failure.phase == "sample")
            .count();
        let p95_passed = summary.p95_ms.is_some_and(|p95| p95 <= options.max_p95_ms);
        let sample_count_passed = completed_iterations == options.iterations
            && valid_samples == options.iterations
            && !stopped_early;
        let failures_zero = failure_count == 0 && warmup_failure_count == 0;
        let status = if sample_count_passed && p95_passed && failures_zero && consistent_display {
            "passed"
        } else {
            "failed"
        };
        let report = BatchReport {
            schema_version: REPORT_SCHEMA_VERSION,
            test: "overlay_copy_batch",
            workflow: "real_ui_copy_batch",
            status,
            measurement_mode: "real_ui",
            real_ui: true,
            copy_trigger: options.copy_trigger.label(),
            requested_iterations: options.iterations,
            warmup_iterations: options.warmup,
            completed_iterations,
            valid_samples,
            failure_count,
            warmup_failure_count,
            total_failure_count: failures.len(),
            max_p95_ms: options.max_p95_ms,
            p95_passed,
            sample_count_passed,
            failures_zero,
            latency_ms: summary,
            environment: EnvironmentReport {
                platform: format!("{}-{}", env::consts::OS, env::consts::ARCH),
                display,
                consistent_display,
            },
            build: build_report(&runner),
            time: TimeBoundaryReport {
                started_unix_ms,
                finished_unix_ms: unix_timestamp_ms(),
                elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
                sample_clock,
                sample_boundary,
            },
            iterations,
            failures,
        };
        let report_path = output_root.join("batch-report.json");
        write_json(&report_path, &report)?;
        println!("overlay Copy batch report: {}", report_path.display());
        if status == "failed" {
            return Err(io::Error::other(format!(
                "real UI batch did not pass ({} valid samples, {failure_count} sample failures)",
                report.valid_samples
            )));
        }
        Ok(())
    }
}

#[cfg(windows)]
/// Launches one isolated acceptance process and refuses to continue after unverifiable cleanup.
fn run_iteration(
    runner: &Path,
    output_root: &Path,
    phase: &'static str,
    iteration: usize,
    options: &Options,
) -> io::Result<IterationOutcome> {
    let iteration_dir = output_root.join(format!("{phase}-{iteration:03}"));
    fs::create_dir_all(&iteration_dir)?;
    let started = Instant::now();
    let mut command = acceptance_command(runner);
    command
        .arg("--allow-input")
        .arg("--allow-system-clipboard")
        .arg("--capture-scenario")
        .arg("copy-only")
        .arg("--copy-trigger")
        .arg(options.copy_trigger.label())
        .arg("--output-dir")
        .arg(&iteration_dir)
        .arg("--timeout-ms")
        .arg(options.timeout.as_millis().to_string())
        .arg("--settle-ms")
        .arg(options.settle_delay.as_millis().to_string())
        .stdout(Stdio::null())
        // The child report is the source of truth. Avoid inheriting a pipe from descendants,
        // because collecting descendant output could otherwise outlive the root process.
        .stderr(Stdio::null());
    command.creation_flags(CREATE_NO_WINDOW);
    // The batch keeps a hard outer bound while allowing the child's per-wait timeout to begin
    // after normal setup. Neither setup nor report grace belongs to the measured Copy latency.
    let output = spawn_and_wait(&mut command, runner_timeout(options.timeout));
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let report_path = find_report(&iteration_dir).ok();
    let relative_report_path = report_path.as_deref().and_then(|path| {
        path.strip_prefix(output_root)
            .ok()
            .map(|path| path.to_string_lossy().into_owned())
    });
    let (exit_code, timed_out) = match output {
        Ok((exit_code, timed_out)) => (exit_code, timed_out),
        Err(error) => {
            let failure = failure(
                phase,
                iteration,
                error.to_string(),
                relative_report_path,
                None,
            );
            return Ok(IterationOutcome {
                report: IterationReport {
                    phase,
                    iteration,
                    status: "failed",
                    report_path: failure.report_path.clone(),
                    child_exit_code: None,
                    elapsed_ms,
                    copy_latency_ms: None,
                    exact_match: None,
                    cleanup_safe: None,
                    production_clipboard: None,
                    timing_clock: None,
                    timing_boundary: None,
                },
                failure: Some(failure),
                parsed: None,
                safe_to_continue: false,
            });
        }
    };
    let parsed_result = report_path
        .as_deref()
        .map(ParsedAcceptance::from_report)
        .transpose();
    let parse_failure = parsed_result.as_ref().err().map(ToString::to_string);
    let parsed = parsed_result.ok().flatten();
    let cleanup_safe = parsed.as_ref().is_some_and(|parsed| parsed.cleanup_safe);
    let valid = parsed.as_ref().is_some_and(|parsed| {
        parsed.status == "passed"
            && parsed.cleanup_safe
            && parsed.exact_match
            && parsed.production_clipboard
    });
    let child_failed = exit_code != Some(0);
    let reason = if timed_out {
        Some(format!(
            "acceptance runner exceeded {}ms plus {}ms report grace and was terminated",
            options.timeout.as_millis(),
            RUNNER_REPORT_GRACE.as_millis()
        ))
    } else if child_failed {
        Some(format!("acceptance runner exited with {:?}", exit_code))
    } else if parsed.is_none() {
        Some(
            parse_failure
                .unwrap_or_else(|| "acceptance runner did not produce report.json".to_owned()),
        )
    } else if !valid {
        Some("report failed production Copy, pixel, or cleanup validation".to_owned())
    } else {
        None
    };
    let report = IterationReport {
        phase,
        iteration,
        status: if valid { "passed" } else { "failed" },
        report_path: relative_report_path.clone(),
        child_exit_code: exit_code,
        elapsed_ms,
        copy_latency_ms: parsed.as_ref().map(|parsed| parsed.copy_latency_ms),
        exact_match: parsed.as_ref().map(|parsed| parsed.exact_match),
        cleanup_safe: parsed.as_ref().map(|parsed| parsed.cleanup_safe),
        production_clipboard: parsed.as_ref().map(|parsed| parsed.production_clipboard),
        timing_clock: parsed.as_ref().map(|parsed| parsed.timing_clock.clone()),
        timing_boundary: parsed.as_ref().map(|parsed| parsed.timing_boundary.clone()),
    };
    let failure =
        reason.map(|reason| failure(phase, iteration, reason, relative_report_path, exit_code));
    // A fresh runner must register the same process-wide hotkey. Wait after reaping this runner,
    // rather than allowing the next isolated child to race Windows' hotkey teardown.
    std::thread::sleep(HOTKEY_RELEASE_SETTLE);
    Ok(IterationOutcome {
        report,
        failure,
        parsed,
        safe_to_continue: cleanup_safe,
    })
}

#[cfg(windows)]
/// Creates a child command for the shared executable and selects its single-session module.
fn acceptance_command(runner: &Path) -> Command {
    let mut command = Command::new(runner);
    command.env(super::super::DEV_TOOL_ENV, "overlay-interaction-acceptance");
    command
}

#[cfg(windows)]
/// Runs one child under a kill-on-close Job Object and enforces the per-session timeout.
fn spawn_and_wait(command: &mut Command, timeout: Duration) -> io::Result<(Option<i32>, bool)> {
    let process_group = ProcessGroup::create()?;
    let mut child = command.spawn()?;
    if let Err(error) = process_group.assign(&child) {
        return Err(with_cleanup_error(
            error,
            terminate_and_reap_bounded(&process_group, &mut child, Duration::from_secs(1)).err(),
        ));
    }
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok((status.code(), false)),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let status =
                    terminate_and_reap_bounded(&process_group, &mut child, Duration::from_secs(1))?;
                return Ok((status.code(), true));
            }
            Err(error) => {
                return Err(with_cleanup_error(
                    error,
                    terminate_and_reap_bounded(&process_group, &mut child, Duration::from_secs(1))
                        .err(),
                ));
            }
        }
    }
}

/// Terminates a child tree and reaps it within a fixed budget, preserving cleanup failures.
#[cfg(windows)]
fn terminate_and_reap_bounded(
    process_group: &ProcessGroup,
    child: &mut process::Child,
    timeout: Duration,
) -> io::Result<process::ExitStatus> {
    let terminate_error = process_group.terminate().err();
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => {
                return terminate_error.map_or(Ok(status), |error| {
                    Err(io::Error::new(
                        error.kind(),
                        format!("job termination failed after child exit: {error}"),
                    ))
                });
            }
            None if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            None => break,
        }
    }

    let kill_error = child.kill().err();
    let reap_deadline = Instant::now() + Duration::from_millis(250);
    while Instant::now() < reap_deadline {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!(
            "acceptance child could not be reaped (terminate={terminate_error:?}, kill={kill_error:?})"
        ),
    ))
}

#[cfg(windows)]
fn resolve_runner(explicit: Option<&Path>) -> io::Result<PathBuf> {
    if let Some(path) = explicit {
        return Ok(path.to_path_buf());
    }
    env::current_exe()
}

#[cfg(windows)]
fn find_report(root: &Path) -> io::Result<PathBuf> {
    let mut reports = Vec::new();
    collect_reports(root, &mut reports)?;
    match reports.as_slice() {
        [report] => Ok(report.clone()),
        [] => Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no report.json found under {}", root.display()),
        )),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("multiple report.json files found under {}", root.display()),
        )),
    }
}

#[cfg(windows)]
fn collect_reports(root: &Path, reports: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_reports(&path, reports)?;
        } else if path.file_name().is_some_and(|name| name == "report.json") {
            reports.push(path);
        }
    }
    Ok(())
}

fn merge_display(display: &mut Option<DisplaySnapshot>, candidate: &DisplaySnapshot) -> bool {
    match display {
        None => {
            *display = Some(candidate.clone());
            true
        }
        Some(current) => {
            current.id == candidate.id
                && current.bounds == candidate.bounds
                && current.dpi_x == candidate.dpi_x
                && current.dpi_y == candidate.dpi_y
                && current.scale_factor == candidate.scale_factor
        }
    }
}

fn latency_summary(samples: Vec<LatencySample>) -> LatencySummary {
    let mut values = samples
        .iter()
        .map(|sample| sample.latency_ms)
        .collect::<Vec<_>>();
    values.sort_by(f64::total_cmp);
    LatencySummary {
        p50_ms: (!values.is_empty()).then(|| percentile(&values, 50)),
        p95_ms: (!values.is_empty()).then(|| percentile(&values, 95)),
        min_ms: values.first().copied(),
        max_ms: values.last().copied(),
        samples,
    }
}

fn failure(
    phase: &'static str,
    iteration: usize,
    reason: String,
    report_path: Option<String>,
    child_exit_code: Option<i32>,
) -> FailureReport {
    FailureReport {
        phase,
        iteration,
        reason,
        report_path,
        child_exit_code,
    }
}

fn build_report(runner: &Path) -> BuildReport {
    BuildReport {
        batch_profile: infer_profile(&env::current_exe().unwrap_or_default()),
        runner_profile: infer_profile(runner),
        runner_path: runner.to_string_lossy().into_owned(),
        runner_sha256: file_sha256(runner),
        runner_modified_unix_ms: fs::metadata(runner)
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis()),
        package_version: env!("CARGO_PKG_VERSION"),
    }
}

fn file_sha256(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let digest = sha2::Sha256::digest(bytes);
    Some(format!("{digest:x}"))
}

fn infer_profile(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy().to_ascii_lowercase())
        .find(|component| component == "release" || component == "debug")
        .unwrap_or_else(|| "unknown".to_owned())
}

fn unix_timestamp_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

fn write_json(path: &Path, value: &impl serde::Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    fs::write(path, bytes)
}

#[cfg(test)]
mod tests {
    use super::acceptance_command;
    use std::{ffi::OsStr, path::Path};

    #[test]
    fn child_process_dispatches_to_the_interaction_module() {
        let command = acceptance_command(Path::new("flash-shot.exe"));
        let selected = command
            .get_envs()
            .find(|(name, _)| *name == OsStr::new(super::super::super::DEV_TOOL_ENV))
            .and_then(|(_, value)| value);

        assert_eq!(selected, Some(OsStr::new("overlay-interaction-acceptance")));
    }
}
