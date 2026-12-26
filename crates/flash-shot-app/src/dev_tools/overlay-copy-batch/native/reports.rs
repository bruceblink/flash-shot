//! Windows Copy 验收报告字段及读取规则。
use std::{fs, io, path::Path};

#[derive(Debug, serde::Deserialize)]
pub(super) struct AcceptanceSnapshot {
    pub(super) status: Option<String>,
    pub(super) display: Option<DisplaySnapshot>,
    pub(super) capture_actions: Option<CaptureActionsSnapshot>,
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub(super) struct DisplaySnapshot {
    pub(super) id: Option<String>,
    pub(super) bounds: Option<serde_json::Value>,
    pub(super) dpi_x: Option<u32>,
    pub(super) dpi_y: Option<u32>,
    pub(super) scale_factor: Option<f32>,
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct CaptureActionsSnapshot {
    pub(super) copy: Option<CopySnapshot>,
    pub(super) cleanup: Option<CleanupSnapshot>,
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct CopySnapshot {
    pub(super) read_mechanism: Option<String>,
    pub(super) timing_clock: Option<String>,
    pub(super) timing_boundary: Option<String>,
    pub(super) input_to_consumer_readable_ms: Option<f64>,
    pub(super) sink: Option<String>,
    pub(super) consumer_image_content: Option<ExactPixelSnapshot>,
    pub(super) consumer_cleaned_up: Option<bool>,
    pub(super) editor_retained_after_copy: Option<bool>,
    pub(super) cleanup_after_escape: Option<bool>,
    pub(super) single_export_verified: Option<bool>,
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct ExactPixelSnapshot {
    pub(super) exact_match: Option<bool>,
}

#[derive(Debug, serde::Deserialize)]
pub(super) struct CleanupSnapshot {
    pub(super) overlay_count: Option<usize>,
    pub(super) pinned_count: Option<usize>,
    pub(super) capture_teardown_pending: Option<bool>,
    pub(super) visible_process_windows: Option<usize>,
    pub(super) capture_preflight_ready: Option<bool>,
}

#[derive(Debug)]
pub(super) struct ParsedAcceptance {
    pub(super) status: String,
    pub(super) display: DisplaySnapshot,
    pub(super) copy_latency_ms: f64,
    pub(super) timing_clock: String,
    pub(super) timing_boundary: String,
    pub(super) exact_match: bool,
    pub(super) cleanup_safe: bool,
    pub(super) production_clipboard: bool,
}

impl ParsedAcceptance {
    /// Extracts only production system-clipboard evidence that can enter the batch percentile.
    pub(super) fn from_report(path: &Path) -> io::Result<Self> {
        let report = fs::read_to_string(path)?;
        let report: AcceptanceSnapshot = serde_json::from_str(&report).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "could not parse acceptance report {}: {error}",
                    path.display()
                ),
            )
        })?;
        let display = report
            .display
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "report has no display"))?;
        let actions = report.capture_actions.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "report has no capture action report",
            )
        })?;
        let copy = actions.copy.ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "report has no Copy report")
        })?;
        let cleanup = actions.cleanup.ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "report has no cleanup report")
        })?;
        let copy_latency_ms = copy.input_to_consumer_readable_ms.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Copy report has no external consumer timing",
            )
        })?;
        if !copy_latency_ms.is_finite() || copy_latency_ms < 0.0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Copy report has an invalid external consumer timing",
            ));
        }
        let exact_match = copy
            .consumer_image_content
            .and_then(|content| content.exact_match)
            .unwrap_or(false);
        let cleanup_safe = cleanup.overlay_count == Some(0)
            && cleanup.pinned_count == Some(0)
            && cleanup.capture_teardown_pending == Some(false)
            && cleanup.visible_process_windows == Some(0)
            && cleanup.capture_preflight_ready == Some(true);
        let production_clipboard = copy.read_mechanism.as_deref()
            == Some("independent_process_png_cf_dib_and_arboard")
            && copy.sink.as_deref() == Some("system_clipboard")
            && copy.consumer_cleaned_up == Some(true)
            && copy.editor_retained_after_copy == Some(true)
            && copy.cleanup_after_escape == Some(true)
            && copy.single_export_verified == Some(true);
        Ok(Self {
            status: report.status.unwrap_or_default(),
            display,
            copy_latency_ms,
            timing_clock: copy.timing_clock.unwrap_or_default(),
            timing_boundary: copy.timing_boundary.unwrap_or_default(),
            exact_match,
            cleanup_safe,
            production_clipboard,
        })
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub(super) struct LatencySample {
    pub(super) iteration: usize,
    pub(super) latency_ms: f64,
}

#[derive(Debug, serde::Serialize)]
pub(super) struct LatencySummary {
    pub(super) samples: Vec<LatencySample>,
    pub(super) p50_ms: Option<f64>,
    pub(super) p95_ms: Option<f64>,
    pub(super) min_ms: Option<f64>,
    pub(super) max_ms: Option<f64>,
}

#[derive(Debug, serde::Serialize)]
pub(super) struct IterationReport {
    pub(super) phase: &'static str,
    pub(super) iteration: usize,
    pub(super) status: &'static str,
    pub(super) report_path: Option<String>,
    pub(super) child_exit_code: Option<i32>,
    pub(super) elapsed_ms: f64,
    pub(super) copy_latency_ms: Option<f64>,
    pub(super) exact_match: Option<bool>,
    pub(super) cleanup_safe: Option<bool>,
    pub(super) production_clipboard: Option<bool>,
    pub(super) timing_clock: Option<String>,
    pub(super) timing_boundary: Option<String>,
}

#[derive(Debug, serde::Serialize)]
pub(super) struct FailureReport {
    pub(super) phase: &'static str,
    pub(super) iteration: usize,
    pub(super) reason: String,
    pub(super) report_path: Option<String>,
    pub(super) child_exit_code: Option<i32>,
}

#[derive(Debug, serde::Serialize)]
pub(super) struct BuildReport {
    pub(super) batch_profile: String,
    pub(super) runner_profile: String,
    pub(super) runner_path: String,
    pub(super) runner_sha256: Option<String>,
    pub(super) runner_modified_unix_ms: Option<u128>,
    pub(super) package_version: &'static str,
}

#[derive(Debug, serde::Serialize)]
pub(super) struct TimeBoundaryReport {
    pub(super) started_unix_ms: u128,
    pub(super) finished_unix_ms: u128,
    pub(super) elapsed_ms: f64,
    pub(super) sample_clock: String,
    pub(super) sample_boundary: String,
}

#[derive(Debug, serde::Serialize)]
pub(super) struct EnvironmentReport {
    pub(super) platform: String,
    pub(super) display: Option<DisplaySnapshot>,
    pub(super) consistent_display: bool,
}

#[derive(Debug, serde::Serialize)]
pub(super) struct BatchReport {
    pub(super) schema_version: u32,
    pub(super) test: &'static str,
    pub(super) workflow: &'static str,
    pub(super) status: &'static str,
    pub(super) measurement_mode: &'static str,
    pub(super) real_ui: bool,
    pub(super) copy_trigger: &'static str,
    pub(super) requested_iterations: usize,
    pub(super) warmup_iterations: usize,
    pub(super) completed_iterations: usize,
    pub(super) valid_samples: usize,
    pub(super) failure_count: usize,
    pub(super) warmup_failure_count: usize,
    pub(super) total_failure_count: usize,
    pub(super) max_p95_ms: f64,
    pub(super) p95_passed: bool,
    pub(super) sample_count_passed: bool,
    pub(super) failures_zero: bool,
    pub(super) latency_ms: LatencySummary,
    pub(super) environment: EnvironmentReport,
    pub(super) build: BuildReport,
    pub(super) time: TimeBoundaryReport,
    pub(super) iterations: Vec<IterationReport>,
    pub(super) failures: Vec<FailureReport>,
}

#[derive(Debug)]
pub(super) struct IterationOutcome {
    pub(super) report: IterationReport,
    pub(super) failure: Option<FailureReport>,
    pub(super) parsed: Option<ParsedAcceptance>,
    pub(super) safe_to_continue: bool,
}
