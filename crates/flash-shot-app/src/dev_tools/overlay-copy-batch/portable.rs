//! 批量验收的参数约定和统计计算。测试无需访问桌面。
#[cfg(windows)]
use std::env;
use std::{ffi::OsString, io, path::PathBuf, time::Duration};

pub(super) const DEFAULT_ITERATIONS: usize = 30;
pub(super) const MIN_ITERATIONS: usize = 30;
pub(super) const MAX_ITERATIONS: usize = 200;
pub(super) const DEFAULT_WARMUP: usize = 2;
pub(super) const MAX_WARMUP: usize = 20;
pub(super) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const MIN_TIMEOUT: Duration = Duration::from_secs(3);
pub(super) const MAX_TIMEOUT: Duration = Duration::from_secs(60);
pub(super) const DEFAULT_SETTLE_DELAY: Duration = Duration::from_millis(500);
pub(super) const MIN_SETTLE_DELAY: Duration = Duration::from_millis(100);
pub(super) const MAX_SETTLE_DELAY: Duration = Duration::from_secs(5);
pub(super) const DEFAULT_MAX_P95_MS: f64 = 250.0;
#[cfg(windows)]
pub(super) const REPORT_SCHEMA_VERSION: u32 = 1;
// The child timeout bounds one workflow wait, while the focused Copy scenario still creates the
// controller, overlay, and real mouse selection before measured input. Reserve that setup budget
// plus a small report tail so a late Copy failure can persist diagnostics before the watchdog.
pub(super) const COPY_WORKFLOW_SETUP_BUDGET: Duration = Duration::from_secs(20);
pub(super) const RUNNER_REPORT_GRACE: Duration = Duration::from_secs(2);
// Windows releases a process-scoped RegisterHotKey registration during process teardown. Keep
// consecutive isolated samples apart long enough that the next child does not race that release.
#[cfg(windows)]
pub(super) const HOTKEY_RELEASE_SETTLE: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CopyTrigger {
    Toolbar,
    Enter,
}

impl CopyTrigger {
    pub(super) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "toolbar" => Ok(Self::Toolbar),
            "enter" => Ok(Self::Enter),
            _ => Err("copy trigger must be 'toolbar' or 'enter'".to_owned()),
        }
    }

    #[cfg(windows)]
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Toolbar => "toolbar",
            Self::Enter => "enter",
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Options {
    pub(super) allow_input: bool,
    pub(super) allow_system_clipboard: bool,
    pub(super) iterations: usize,
    pub(super) warmup: usize,
    pub(super) runner: Option<PathBuf>,
    pub(super) output_dir: PathBuf,
    pub(super) copy_trigger: CopyTrigger,
    pub(super) timeout: Duration,
    pub(super) settle_delay: Duration,
    pub(super) max_p95_ms: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            allow_input: false,
            allow_system_clipboard: false,
            iterations: DEFAULT_ITERATIONS,
            warmup: DEFAULT_WARMUP,
            runner: None,
            output_dir: PathBuf::from("target/overlay-copy-batch"),
            copy_trigger: CopyTrigger::Toolbar,
            timeout: DEFAULT_TIMEOUT,
            settle_delay: DEFAULT_SETTLE_DELAY,
            max_p95_ms: DEFAULT_MAX_P95_MS,
        }
    }
}

impl Options {
    #[cfg(windows)]
    pub(super) fn parse() -> Result<Self, String> {
        Self::parse_from(env::args_os().skip(1))
    }

    /// Parses the batch contract without launching a child or touching global input.
    pub(super) fn parse_from(
        arguments: impl IntoIterator<Item = OsString>,
    ) -> Result<Self, String> {
        let mut options = Self::default();
        let mut arguments = arguments.into_iter();
        let mut iterations_seen = false;
        let mut warmup_seen = false;
        let mut runner_seen = false;
        let mut output_seen = false;
        let mut trigger_seen = false;
        let mut timeout_seen = false;
        let mut settle_seen = false;
        let mut max_p95_seen = false;
        while let Some(argument) = arguments.next() {
            let argument = argument
                .into_string()
                .map_err(|_| "batch options must be valid Unicode".to_owned())?;
            match argument.as_str() {
                "--allow-input" if !options.allow_input => options.allow_input = true,
                "--allow-input" => return Err("--allow-input may only be supplied once".to_owned()),
                "--allow-system-clipboard" if !options.allow_system_clipboard => {
                    options.allow_system_clipboard = true;
                }
                "--allow-system-clipboard" => {
                    return Err("--allow-system-clipboard may only be supplied once".to_owned());
                }
                "--copy-iterations" | "--iterations" if !iterations_seen => {
                    options.iterations = parse_usize(
                        arguments.next(),
                        "copy iterations",
                        MIN_ITERATIONS,
                        MAX_ITERATIONS,
                    )?;
                    iterations_seen = true;
                }
                "--copy-iterations" | "--iterations" => {
                    return Err("--copy-iterations may only be supplied once".to_owned());
                }
                "--warmup" if !warmup_seen => {
                    options.warmup = parse_usize(arguments.next(), "warmup", 0, MAX_WARMUP)?;
                    warmup_seen = true;
                }
                "--warmup" => return Err("--warmup may only be supplied once".to_owned()),
                "--runner" if !runner_seen => {
                    options.runner = Some(PathBuf::from(
                        arguments
                            .next()
                            .ok_or_else(usage)?
                            .into_string()
                            .map_err(|_| "runner path must be valid Unicode".to_owned())?,
                    ));
                    runner_seen = true;
                }
                "--runner" => return Err("--runner may only be supplied once".to_owned()),
                "--output-dir" if !output_seen => {
                    options.output_dir = PathBuf::from(
                        arguments
                            .next()
                            .ok_or_else(usage)?
                            .into_string()
                            .map_err(|_| "output directory must be valid Unicode".to_owned())?,
                    );
                    output_seen = true;
                }
                "--output-dir" => {
                    return Err("--output-dir may only be supplied once".to_owned());
                }
                "--copy-trigger" if !trigger_seen => {
                    let trigger = arguments
                        .next()
                        .ok_or_else(usage)?
                        .into_string()
                        .map_err(|_| "copy trigger must be valid Unicode".to_owned())?;
                    options.copy_trigger = CopyTrigger::parse(&trigger)?;
                    trigger_seen = true;
                }
                "--copy-trigger" => {
                    return Err("--copy-trigger may only be supplied once".to_owned());
                }
                "--timeout-ms" if !timeout_seen => {
                    options.timeout =
                        parse_duration(arguments.next(), "timeout", MIN_TIMEOUT, MAX_TIMEOUT)?;
                    timeout_seen = true;
                }
                "--timeout-ms" => return Err("--timeout-ms may only be supplied once".to_owned()),
                "--settle-ms" if !settle_seen => {
                    options.settle_delay = parse_duration(
                        arguments.next(),
                        "settle delay",
                        MIN_SETTLE_DELAY,
                        MAX_SETTLE_DELAY,
                    )?;
                    settle_seen = true;
                }
                "--settle-ms" => return Err("--settle-ms may only be supplied once".to_owned()),
                "--max-p95-ms" if !max_p95_seen => {
                    options.max_p95_ms = arguments
                        .next()
                        .and_then(|value| value.into_string().ok())
                        .ok_or_else(usage)?
                        .parse::<f64>()
                        .map_err(|_| "max p95 must be a finite positive number".to_owned())?;
                    if !options.max_p95_ms.is_finite() || options.max_p95_ms <= 0.0 {
                        return Err("max p95 must be a finite positive number".to_owned());
                    }
                    max_p95_seen = true;
                }
                "--max-p95-ms" => {
                    return Err("--max-p95-ms may only be supplied once".to_owned());
                }
                _ => return Err(usage()),
            }
        }
        if options.output_dir.as_os_str().is_empty() {
            return Err("output directory must not be empty".to_owned());
        }
        if options
            .runner
            .as_ref()
            .is_some_and(|path| path.as_os_str().is_empty())
        {
            return Err("runner path must not be empty".to_owned());
        }
        Ok(options)
    }
}

pub(super) fn parse_usize(
    value: Option<OsString>,
    label: &str,
    minimum: usize,
    maximum: usize,
) -> Result<usize, String> {
    let value = value
        .and_then(|value| value.into_string().ok())
        .ok_or_else(usage)?;
    let parsed = value
        .parse::<usize>()
        .map_err(|_| format!("{label} must be a whole number"))?;
    if !(minimum..=maximum).contains(&parsed) {
        return Err(format!("{label} must be between {minimum} and {maximum}"));
    }
    Ok(parsed)
}

pub(super) fn parse_duration(
    value: Option<OsString>,
    label: &str,
    minimum: Duration,
    maximum: Duration,
) -> Result<Duration, String> {
    let milliseconds = value
        .and_then(|value| value.into_string().ok())
        .ok_or_else(usage)?
        .parse::<u64>()
        .map_err(|_| format!("{label} must be a whole number of milliseconds"))?;
    let duration = Duration::from_millis(milliseconds);
    if !(minimum..=maximum).contains(&duration) {
        return Err(format!(
            "{label} must be between {} and {} milliseconds",
            minimum.as_millis(),
            maximum.as_millis()
        ));
    }
    Ok(duration)
}

pub(super) fn usage() -> String {
    "usage: overlay-copy-batch --allow-input --allow-system-clipboard [--copy-iterations <30-200>] [--warmup <0-20>] [--runner <path>] [--output-dir <path>] [--copy-trigger <toolbar|enter>] [--timeout-ms <3000-60000>] [--settle-ms <100-5000>] [--max-p95-ms <positive-ms>]".to_owned()
}

#[cfg(windows)]
pub(super) fn ensure_authorized(options: &Options) -> io::Result<()> {
    if !options.allow_input {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "real UI batch requires explicit --allow-input",
        ));
    }
    if !options.allow_system_clipboard {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "real UI batch changes the Windows clipboard; rerun with --allow-system-clipboard",
        ));
    }
    Ok(())
}

pub(super) fn runner_timeout(timeout: Duration) -> Duration {
    timeout
        .saturating_add(COPY_WORKFLOW_SETUP_BUDGET)
        .saturating_add(RUNNER_REPORT_GRACE)
}

pub(super) fn with_cleanup_error(original: io::Error, cleanup: Option<io::Error>) -> io::Error {
    match cleanup {
        Some(cleanup) => io::Error::new(
            original.kind(),
            format!("{original}; bounded child cleanup also failed: {cleanup}"),
        ),
        None => original,
    }
}

pub(super) fn percentile(sorted: &[f64], percentile: usize) -> f64 {
    let index = (sorted.len() * percentile).div_ceil(100).saturating_sub(1);
    sorted[index]
}

#[cfg(test)]
mod tests {
    use super::{CopyTrigger, DEFAULT_ITERATIONS, Options, percentile, usage, with_cleanup_error};
    use std::{ffi::OsString, path::PathBuf, time::Duration};

    fn arguments(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn parser_requires_explicit_side_effect_authorization_at_execution_boundary() {
        let options = Options::parse_from(arguments(&[])).unwrap();
        assert!(!options.allow_input);
        assert!(!options.allow_system_clipboard);
        assert_eq!(options.iterations, DEFAULT_ITERATIONS);
        assert_eq!(options.warmup, 2);
    }

    #[test]
    fn parser_accepts_real_batch_contract_and_alias() {
        let options = Options::parse_from(arguments(&[
            "--allow-input",
            "--allow-system-clipboard",
            "--copy-iterations",
            "35",
            "--warmup",
            "3",
            "--runner",
            "target/dev-tools/release/flash-shot.exe",
            "--output-dir",
            "evidence",
            "--copy-trigger",
            "enter",
            "--timeout-ms",
            "12000",
            "--settle-ms",
            "350",
            "--max-p95-ms",
            "225",
        ]))
        .unwrap();
        assert_eq!(options.iterations, 35);
        assert_eq!(options.warmup, 3);
        assert_eq!(options.copy_trigger, CopyTrigger::Enter);
        assert_eq!(
            options.runner,
            Some(PathBuf::from("target/dev-tools/release/flash-shot.exe"))
        );
        assert_eq!(options.timeout, Duration::from_secs(12));
        assert_eq!(options.settle_delay, Duration::from_millis(350));
        assert_eq!(options.max_p95_ms, 225.0);

        let alias = Options::parse_from(arguments(&[
            "--allow-input",
            "--allow-system-clipboard",
            "--iterations",
            "30",
        ]))
        .unwrap();
        assert_eq!(alias.iterations, 30);
    }

    #[test]
    fn parser_rejects_short_or_duplicate_batches() {
        assert!(Options::parse_from(arguments(&["--copy-iterations", "29"])).is_err());
        assert!(Options::parse_from(arguments(&["--copy-iterations", "201"])).is_err());
        assert!(
            Options::parse_from(arguments(&[
                "--copy-iterations",
                "30",
                "--iterations",
                "30",
            ]))
            .is_err()
        );
        assert!(Options::parse_from(arguments(&["--warmup", "21"])).is_err());
        assert!(Options::parse_from(arguments(&["--copy-trigger", "space"])).is_err());
        assert_eq!(usage().split_whitespace().next(), Some("usage:"));
    }

    #[test]
    fn percentile_uses_nearest_rank() {
        let values = [10.0, 20.0, 30.0, 40.0];
        assert_eq!(percentile(&values, 50), 20.0);
        assert_eq!(percentile(&values, 95), 40.0);
    }

    #[test]
    fn runner_timeout_reserves_bounded_setup_and_report_budgets() {
        assert_eq!(
            super::runner_timeout(Duration::from_secs(30)),
            Duration::from_secs(52)
        );
        assert_eq!(
            super::runner_timeout(Duration::MAX),
            Duration::MAX,
            "the outer watchdog must remain finite even for a synthetic maximum input"
        );
    }

    #[test]
    fn cleanup_error_keeps_the_original_kind_and_appends_bounded_reap_context() {
        let original = std::io::Error::new(std::io::ErrorKind::BrokenPipe, "spawn failed");
        let cleanup = std::io::Error::new(std::io::ErrorKind::TimedOut, "child did not reap");
        let combined = with_cleanup_error(original, Some(cleanup));
        assert_eq!(combined.kind(), std::io::ErrorKind::BrokenPipe);
        assert_eq!(
            combined.to_string(),
            "spawn failed; bounded child cleanup also failed: child did not reap"
        );
        let original = std::io::Error::new(std::io::ErrorKind::NotFound, "runner missing");
        let unchanged = with_cleanup_error(original, None);
        assert_eq!(unchanged.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(unchanged.to_string(), "runner missing");
    }
}
