//! Flash Shot application library.

#[cfg(feature = "dev-tools")]
extern crate self as flash_shot;

pub mod annotation_stress;
pub mod app;
mod bounded_probe;
pub mod capture_stress;
pub mod copy_performance;
#[cfg(feature = "dev-tools")]
pub mod dev_tools;
pub mod diagnostics;
pub use flash_shot_domain::domain;
pub mod export_stress;
pub mod history;
pub mod i18n;
pub mod image;
pub mod ocr;
pub mod performance;
pub mod performance_report;
pub mod platform;
pub mod png_stress;
pub mod recording;
pub mod scroll;
pub mod settings;
pub mod single_instance;
pub mod theme;
pub mod translation;
pub mod update;

use ::gpui;
use ::gpui::*;
use app::FlashShotApp;
use history::ScreenshotHistory;
use performance::PerformanceRecorder;
use settings::UserSettings;
#[cfg(feature = "dev-tools")]
use std::sync::{Condvar, Mutex};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{Sender, SyncSender},
    },
    time::{Duration, Instant},
};

actions!(flash_shot, [Quit]);

fn build_menus() -> Vec<Menu> {
    vec![Menu {
        name: "Flash Shot".into(),
        items: vec![MenuItem::action("Quit Flash Shot", Quit)],
        disabled: false,
    }]
}

/// Starts the native GPUI application.
pub fn run(
    started_at: Instant,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
) -> Result<(), Box<dyn std::error::Error>> {
    run_with_settings_window(
        started_at,
        performance,
        history,
        settings,
        settings_path,
        SettingsWindowOptions::default(),
    )
}

/// Starts the real settings surface visibly at a deterministic size for native screenshot QA.
///
/// Production startup continues to use [`run`] and remains hidden in the tray. This entry point
/// exists so the repository's acceptance probe can render both themes without UI automation.
pub fn run_settings_ui_acceptance(
    started_at: Instant,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
    acceptance: SettingsUiAcceptanceOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    run_with_settings_window(
        started_at,
        performance,
        history,
        settings,
        settings_path,
        SettingsWindowOptions {
            width: acceptance.width.max(420.0),
            height: acceptance.height.max(420.0),
            show: true,
            section: acceptance.section,
            recording_state: acceptance.recording_state,
            recording_support_check_state: acceptance.recording_support_check_state,
            translation_service_test_state: acceptance.translation_service_test_state,
            ocr_support_check_state: acceptance.ocr_support_check_state,
            update_check_state: acceptance.update_check_state,
            display_index: acceptance.display_index,
            pinned_saved_feedback_preview: acceptance.pinned_saved_feedback_preview,
            interaction_shortcut_readiness: None,
            interaction_commands: None,
            interaction_copy_results: None,
            #[cfg(feature = "dev-tools")]
            interaction_recognition_failure_once: false,
            #[cfg(feature = "dev-tools")]
            interaction_copy_race: None,
            history_resource_commands: None,
            settings_interaction_commands: None,
            #[cfg(windows)]
            open_acceptance_pins: false,
        },
    )
}

/// Runs the real settings surface while an isolated Windows input probe observes section changes.
pub fn run_settings_interaction_acceptance(
    started_at: Instant,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
    acceptance: SettingsInteractionAcceptanceOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    run_with_settings_window(
        started_at,
        performance,
        history,
        settings,
        settings_path,
        SettingsWindowOptions {
            width: acceptance.width.max(420.0),
            height: acceptance.height.max(420.0),
            show: true,
            section: "capture".to_owned(),
            recording_state: acceptance.recording_state,
            update_check_state: acceptance.update_check_state,
            recording_support_check_state: acceptance.recording_support_check_state,
            #[cfg(windows)]
            open_acceptance_pins: acceptance.exercise_pin_appearance,
            settings_interaction_commands: Some(acceptance.commands),
            ..SettingsWindowOptions::default()
        },
    )
}

/// Runs an isolated Library window for thumbnail resource sampling without global services.
pub fn run_history_resource_acceptance(
    started_at: Instant,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
    acceptance: HistoryResourceAcceptanceOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    run_with_settings_window(
        started_at,
        performance,
        history,
        settings,
        settings_path,
        SettingsWindowOptions {
            width: acceptance.window_width.max(420.0),
            height: acceptance.window_height.max(420.0),
            show: true,
            section: "library".to_owned(),
            history_resource_commands: Some(acceptance.commands),
            ..SettingsWindowOptions::default()
        },
    )
}

/// Starts a disposable capture overlay for native screenshot acceptance without using the
/// production process entry point or its single-instance mutex.
pub fn run_overlay_ui_acceptance(
    started_at: Instant,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
    acceptance: OverlayUiAcceptanceOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    run_native_application(false, move |cx| {
        if let Err(error) = app::open_overlay_ui_acceptance(
            started_at,
            performance,
            history,
            settings,
            settings_path,
            acceptance,
            cx,
        ) {
            log::error!(target: "flash_shot::acceptance", "overlay_ui_open_failed error={error}");
            cx.quit();
        }
    })
}

/// Native acceptance observes the real Record state before requesting Quit.
#[cfg(any(feature = "dev-tools", test))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecordingQuitPhase {
    Active,
    Paused,
    Starting,
    Stopping,
    Support,
    Audio,
}

#[cfg(any(feature = "dev-tools", test))]
impl RecordingQuitPhase {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Starting => "starting",
            Self::Stopping => "stopping",
            Self::Support => "support",
            Self::Audio => "audio",
        }
    }

    pub const fn is_probe(self) -> bool {
        matches!(self, Self::Support | Self::Audio)
    }

    pub fn matches(self, state: &OverlayInteractionRecordingState) -> bool {
        if self.is_probe() {
            return !state.active
                && !state.starting
                && !state.stopping
                && !state.paused
                && state.probe_pid.is_some_and(|pid| pid != 0)
                && match self {
                    Self::Support => state.support_probe && !state.audio_probe,
                    Self::Audio => state.audio_probe && !state.support_probe,
                    _ => false,
                };
        }
        if state.support_probe || state.audio_probe || state.probe_pid.is_some() {
            return false;
        }
        match self {
            Self::Starting => state.starting && !state.active && !state.stopping && !state.paused,
            Self::Active => state.active && !state.starting && !state.stopping && !state.paused,
            Self::Paused => state.active && !state.starting && !state.stopping && state.paused,
            Self::Stopping => state.active && !state.starting && state.stopping && !state.paused,
            Self::Support | Self::Audio => false,
        }
    }
}

/// Commands that let the input probe observe recording state and restore the real Record page.
#[derive(Debug)]
pub enum OverlayInteractionAcceptanceCommand {
    Snapshot(SyncSender<OverlayInteractionRecordingState>),
    CaptureSnapshot(SyncSender<OverlayInteractionCaptureState>),
    CaptureContent(SyncSender<OverlayInteractionCaptureContent>),
    OpenHistoryImage {
        path: PathBuf,
        reply: SyncSender<Result<(), String>>,
    },
    ShowCaptureSettings,
    PrepareOnePixelSelection,
    ShowRecordingSettings,
    #[cfg(feature = "dev-tools")]
    BeginRecordingProbe {
        phase: RecordingQuitPhase,
        reply: SyncSender<Result<(), String>>,
    },
    #[cfg(feature = "dev-tools")]
    QuitRecording {
        phase: RecordingQuitPhase,
        reply: SyncSender<Result<OverlayInteractionRecordingState, String>>,
    },
}

/// Commands used by the real settings input probe to observe product navigation state.
#[derive(Debug)]
pub enum SettingsInteractionAcceptanceCommand {
    Snapshot(SyncSender<SettingsInteractionState>),
    Quit(SyncSender<()>),
}

/// Minimal settings state returned after a real pointer or keyboard action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettingsInteractionState {
    pub section: String,
    pub locale: String,
    pub theme: String,
    pub history_entry_count: usize,
    pub history_filtered_entry_count: usize,
    pub history_selected_count: usize,
    pub history_filter: String,
    pub history_search_query: String,
    pub history_search_active: bool,
    pub history_limit: u16,
    pub history_retention_target: Option<u16>,
    pub history_clear_confirmation: bool,
    pub history_clear_scope: String,
    pub capture_session_state: String,
    pub capture_selection_bounds: Option<(i32, i32, i32, i32)>,
    pub overlay_window_count: usize,
    pub pinned_window_count: usize,
    pub pinned_appearances: Vec<PinAppearanceState>,
    pub update_check_in_flight: bool,
    pub recording_start_in_flight: bool,
    pub recording_support_check_in_flight: bool,
    pub recording_active: bool,
    pub recording_paused: bool,
    pub recording_stopping: bool,
    pub recording_target: Option<String>,
    pub recording_progress_frames: u64,
    pub recording_gain: Option<(String, i8)>,
    pub recording_gain_values: [i8; 2],
    pub recording_gain_targets: Option<[(i32, i32); 3]>,
    pub recording_audio_label: String,
    pub recording_audio_kind: &'static str,
    pub recording_audio_explicit_device: Option<String>,
    pub recording_audio_discovery_in_flight: bool,
    pub recording_audio_target: Option<(i32, i32)>,
    pub export_format: String,
    pub status: String,
}

/// Reports the language, theme, and uncapped source size rendered by one live Pin.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PinAppearanceState {
    pub locale: String,
    pub theme: String,
    pub width: u32,
    pub height: u32,
    pub locked: bool,
}

/// Minimal production recording state returned to the isolated input probe.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OverlayInteractionRecordingState {
    pub active: bool,
    pub starting: bool,
    pub stopping: bool,
    pub paused: bool,
    pub support_probe: bool,
    pub audio_probe: bool,
    pub probe_pid: Option<u32>,
    pub target: Option<String>,
    pub target_bounds: Option<domain::geometry::PhysicalRect>,
    pub progress_frame: u64,
    pub progress_time_us: u64,
    pub status: String,
}

/// Minimal capture and Pin state returned to the isolated real-input probe.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OverlayInteractionCaptureState {
    pub session_state: String,
    pub selection: Option<domain::geometry::PhysicalRect>,
    /// Current smart-selection result kind (`control` or `window`) under the pointer.
    pub inspection_target_kind: Option<String>,
    /// Physical bounds of the current smart-selection result.
    pub inspection_target_bounds: Option<domain::geometry::PhysicalRect>,
    /// Session-scoped smart-selection preference used for the next hit test.
    pub smart_target_preference: String,
    /// Current committed annotations, exposed as stable kind/geometry/content summaries for
    /// native regression probes without leaking the mutable editor document.
    pub annotations: Vec<OverlayInteractionAnnotationState>,
    /// Whether the editor currently owns a background selection Copy worker.
    pub selection_copy_active: bool,
    /// Whether any production image writer currently owns the shared clipboard lease.
    pub clipboard_write_active: bool,
    /// Whether a production QR, OCR, or translation request is still running.
    pub recognition_in_flight: bool,
    /// Character count of the current recognition result, without exposing its text.
    pub recognition_result_length: Option<usize>,
    /// Failed recognizer that the More menu currently offers to retry.
    pub recognition_retry: Option<String>,
    /// Current production manual-scroll lifecycle label (for example, `collecting`).
    pub manual_scroll_state: String,
    /// Number of viewport frames accepted by the active manual-scroll session.
    pub manual_scroll_frame_count: usize,
    /// Whether the current manual-scroll session has enough frames to stitch and finish.
    pub manual_scroll_can_finish: bool,
    /// Whether a native frame capture is currently being appended asynchronously.
    pub manual_scroll_capture_in_flight: bool,
    /// Whether long-page stitching and preview preparation are running asynchronously.
    pub manual_scroll_finish_in_flight: bool,
    /// Whether an assisted scroll has been requested and is waiting for its delayed capture.
    pub manual_scroll_auto_capture_pending: bool,
    /// Selection used as the fixed viewport for the active manual-scroll session.
    pub manual_scroll_selection: Option<domain::geometry::PhysicalRect>,
    pub overlay_count: usize,
    /// Physical bounds of the action toolbar reported by the owning capture overlay.
    ///
    /// This is an acceptance-only geometry probe. It lets native input tests prove that a
    /// manual toolbar move changed the toolbar while the committed selection stayed fixed.
    pub action_toolbar_bounds: Option<domain::geometry::PhysicalRect>,
    /// Physical-pixel bounds relative to the overlay client area for native menu input tests.
    pub secondary_menu_bounds: Option<domain::geometry::PhysicalRect>,
    pub more_actions_visible: bool,
    pub annotation_controls_visible: bool,
    pub annotation_tool_group_visible: bool,
    pub pinned_count: usize,
    pub pinned_source_bounds: Option<domain::geometry::PhysicalRect>,
    /// Geometry lock state for each live Pin, in the same order as the native window registry.
    pub pinned_locked_states: Vec<bool>,
    /// Whether a previously visible capture overlay is still waiting for deferred native teardown.
    pub capture_teardown_pending: bool,
    /// Monotonic token used to reject callbacks that belong to an older capture lifecycle.
    pub operation_generation: u64,
    /// Whether capture-related background work has reached a quiescent state.
    pub background_tasks_idle: bool,
    pub capture_preflight_ready: bool,
    pub status: String,
}

/// Renderer-independent annotation details returned to the isolated real-input acceptance probe.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OverlayInteractionAnnotationState {
    pub id: u64,
    pub kind: String,
    pub origin: Option<domain::geometry::PhysicalPoint>,
    pub start: Option<domain::geometry::PhysicalPoint>,
    pub end: Option<domain::geometry::PhysicalPoint>,
    pub content: Option<String>,
}

/// Exact process-local frames used to prove Save, Copy, and Pin content without global state.
#[derive(Clone, Debug)]
pub struct OverlayInteractionCaptureContent {
    pub selection: Option<platform::capture::CaptureFrame>,
    pub pins: Vec<platform::capture::CaptureFrame>,
}

/// Pauses the acceptance-only clipboard sink immediately before its reversible commit check.
///
/// The worker marks the checkpoint and waits for the runner to inject Escape. This makes the
/// cancellation probe deterministic without changing the production clipboard implementation.
#[cfg(feature = "dev-tools")]
#[derive(Clone, Debug)]
pub(crate) struct OverlayInteractionCopyRace {
    state: Arc<(Mutex<OverlayInteractionCopyRaceState>, Condvar)>,
}

#[cfg(feature = "dev-tools")]
#[derive(Debug, Default)]
struct OverlayInteractionCopyRaceState {
    checkpoint_reached: bool,
    released: bool,
}

#[cfg(feature = "dev-tools")]
impl OverlayInteractionCopyRace {
    #[cfg(any(windows, test))]
    pub(crate) fn new() -> Self {
        Self {
            state: Arc::new((
                Mutex::new(OverlayInteractionCopyRaceState::default()),
                Condvar::new(),
            )),
        }
    }

    /// Blocks the worker until the runner has delivered the competing Escape input.
    fn wait_before_commit(&self) {
        let (lock, wake) = &*self.state;
        let mut state = lock.lock().unwrap_or_else(|error| error.into_inner());
        state.checkpoint_reached = true;
        wake.notify_all();
        while !state.released {
            state = wake.wait(state).unwrap_or_else(|error| error.into_inner());
        }
    }

    /// Reports whether the worker reached the controlled point without waiting on a timeout.
    #[cfg(any(windows, test))]
    pub(crate) fn checkpoint_reached(&self) -> bool {
        let (lock, _) = &*self.state;
        lock.lock()
            .unwrap_or_else(|error| error.into_inner())
            .checkpoint_reached
    }

    /// Releases a worker that reached the checkpoint; repeated calls are harmless.
    #[cfg(any(windows, test))]
    pub(crate) fn release(&self) {
        let (lock, wake) = &*self.state;
        let mut state = lock.lock().unwrap_or_else(|error| error.into_inner());
        state.released = true;
        wake.notify_all();
    }
}

/// Process-local controls for one isolated real-input overlay acceptance session.
pub struct OverlayInteractionAcceptanceOptions {
    pub window_width: f32,
    pub window_height: f32,
    pub shortcut_readiness: SyncSender<bool>,
    pub commands: async_channel::Receiver<OverlayInteractionAcceptanceCommand>,
    /// `Some` redirects Copy into a process-local observer; `None` exercises `SystemClipboard`.
    pub copy_results: Option<Sender<platform::capture::CaptureFrame>>,
    /// Injects one missing-OCR-program result so the real retry control can be exercised.
    pub recognition_failure_once: bool,
}

/// Process-local controls for the no-input history thumbnail resource acceptance session.
pub struct HistoryResourceAcceptanceOptions {
    pub window_width: f32,
    pub window_height: f32,
    pub commands: async_channel::Receiver<HistoryResourceAcceptanceCommand>,
}

/// Commands used by the history resource runner to observe and expand the real Library surface.
#[derive(Debug)]
pub enum HistoryResourceAcceptanceCommand {
    Snapshot(SyncSender<HistoryResourceAcceptanceState>),
    SetExpanded {
        expanded: bool,
        reply: SyncSender<HistoryResourceAcceptanceState>,
    },
    ResetThumbnailCache(SyncSender<HistoryResourceAcceptanceState>),
    RetryThumbnail {
        path: PathBuf,
        reply: SyncSender<HistoryResourceAcceptanceState>,
    },
    ReplaceHistory {
        history: ScreenshotHistory,
        reply: SyncSender<Result<HistoryResourceAcceptanceState, String>>,
    },
    RemoveHistory {
        path: PathBuf,
        reply: SyncSender<Result<HistoryResourceAcceptanceState, String>>,
    },
    ClearHistory {
        paths: Vec<PathBuf>,
        reply: SyncSender<Result<HistoryResourceAcceptanceState, String>>,
    },
    CloseWindow(SyncSender<HistoryResourceAcceptanceState>),
    ReopenWindow(SyncSender<HistoryResourceAcceptanceState>),
    Quit(SyncSender<()>),
}

/// Bounded history state exposed only to the resource acceptance runner.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct HistoryResourceAcceptanceState {
    pub total_entries: usize,
    pub visible_entries: usize,
    pub expanded: bool,
    pub thumbnails_cached: usize,
    pub thumbnails_loading: usize,
    pub thumbnails_pending: usize,
    pub thumbnails_failed: usize,
    pub history_mutation_in_flight: bool,
    pub history_file_read_in_flight: bool,
}

impl OverlayInteractionAcceptanceOptions {
    /// Converts public runner inputs into the private window setup while preserving clipboard mode.
    fn into_settings_window_options(self) -> SettingsWindowOptions {
        SettingsWindowOptions {
            width: self.window_width.max(420.0),
            height: self.window_height.max(420.0),
            show: true,
            section: "capture".to_owned(),
            interaction_shortcut_readiness: Some(self.shortcut_readiness),
            interaction_commands: Some(self.commands),
            interaction_copy_results: self.copy_results,
            #[cfg(feature = "dev-tools")]
            interaction_recognition_failure_once: self.recognition_failure_once,
            ..SettingsWindowOptions::default()
        }
    }
}

/// Process-local clipboard used only by the real-input acceptance entry point.
struct OverlayInteractionClipboard {
    sender: Sender<platform::capture::CaptureFrame>,
    #[cfg(feature = "dev-tools")]
    copy_race: Option<OverlayInteractionCopyRace>,
}

impl OverlayInteractionClipboard {
    fn new(sender: Sender<platform::capture::CaptureFrame>) -> Self {
        Self {
            sender,
            #[cfg(feature = "dev-tools")]
            copy_race: None,
        }
    }

    #[cfg(feature = "dev-tools")]
    fn with_race(
        sender: Sender<platform::capture::CaptureFrame>,
        copy_race: Option<OverlayInteractionCopyRace>,
    ) -> Self {
        let mut clipboard = Self::new(sender);
        clipboard.copy_race = copy_race;
        clipboard
    }
}

impl platform::clipboard::ClipboardService for OverlayInteractionClipboard {
    fn copy_image(&self, frame: &platform::capture::CaptureFrame) -> std::io::Result<()> {
        self.sender.send(frame.clone()).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "overlay interaction copy receiver was dropped",
            )
        })
    }

    #[cfg(feature = "dev-tools")]
    fn copy_image_cancellable(
        &self,
        frame: &platform::capture::CaptureFrame,
        gate: &dyn platform::clipboard::ClipboardCommitGate,
    ) -> std::io::Result<bool> {
        if let Some(copy_race) = &self.copy_race {
            copy_race.wait_before_commit();
        }
        if gate.is_cancelled() || !gate.begin_clipboard_commit() {
            return Ok(false);
        }
        let result = self.copy_image(frame);
        gate.finish_clipboard_commit();
        result.map(|()| true)
    }

    fn copy_text(&self, _text: &str) -> std::io::Result<()> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "overlay interaction acceptance only records image copies",
        ))
    }
}

#[cfg(test)]
mod overlay_interaction_clipboard_tests {
    use super::{OverlayInteractionAcceptanceOptions, OverlayInteractionClipboard};
    use crate::platform::{
        capture::{CaptureFrame, PixelFormat},
        clipboard::ClipboardService,
    };
    use std::{
        sync::{Arc, mpsc, mpsc::sync_channel},
        time::Duration,
    };

    fn frame() -> CaptureFrame {
        CaptureFrame {
            bounds: crate::domain::geometry::PhysicalRect {
                left: -4,
                top: 7,
                right: -2,
                bottom: 8,
            },
            width: 2,
            height: 1,
            stride: 8,
            format: PixelFormat::Bgra8,
            pixels: Arc::from([1, 2, 3, 255, 4, 5, 6, 255]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 2,
        }
    }

    #[test]
    fn acceptance_clipboard_sends_the_exact_cropped_frame() {
        let (sender, receiver) = mpsc::channel();
        let clipboard = OverlayInteractionClipboard::new(sender);
        let expected = frame();

        clipboard.copy_image(&expected).unwrap();
        let copied = receiver.recv().unwrap();

        assert_eq!(copied.bounds, expected.bounds);
        assert_eq!((copied.width, copied.height), (2, 1));
        assert_eq!(copied.pixels, expected.pixels);
    }

    #[test]
    fn acceptance_clipboard_fails_when_the_observer_is_gone() {
        let (sender, receiver) = mpsc::channel();
        drop(receiver);
        let error = OverlayInteractionClipboard::new(sender)
            .copy_image(&frame())
            .unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
    }

    #[cfg(feature = "dev-tools")]
    #[test]
    fn acceptance_copy_race_releases_a_checkpointed_worker() {
        let race = super::OverlayInteractionCopyRace::new();
        let worker_race = race.clone();
        let worker = std::thread::spawn(move || worker_race.wait_before_commit());
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !race.checkpoint_reached() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(race.checkpoint_reached());
        race.release();
        worker.join().expect("copy race worker should be released");
    }

    #[test]
    fn acceptance_options_preserve_injected_clipboard_mode() {
        let (readiness, _readiness_results) = sync_channel(1);
        let (_commands, command_results) = async_channel::unbounded();
        let (copy_results, _copied_frames) = mpsc::channel();

        let options = OverlayInteractionAcceptanceOptions {
            window_width: 800.0,
            window_height: 600.0,
            shortcut_readiness: readiness,
            commands: command_results,
            copy_results: Some(copy_results),
            recognition_failure_once: false,
        }
        .into_settings_window_options();

        assert!(options.interaction_copy_results.is_some());
    }

    #[test]
    fn acceptance_options_preserve_system_clipboard_mode() {
        let (readiness, _readiness_results) = sync_channel(1);
        let (_commands, command_results) = async_channel::unbounded();

        let options = OverlayInteractionAcceptanceOptions {
            window_width: 800.0,
            window_height: 600.0,
            shortcut_readiness: readiness,
            commands: command_results,
            copy_results: None,
            recognition_failure_once: false,
        }
        .into_settings_window_options();

        assert!(options.interaction_copy_results.is_none());
    }
}

/// Starts the real capture service with a visible, disposable settings window for input-driven QA.
///
/// The caller supplies isolated settings and history paths. Unlike the production binary, this
/// entry point does not acquire the single-instance mutex, so an acceptance process can exercise
/// the normal global-shortcut and overlay workflow without reading the user's profile.
pub fn run_overlay_interaction_acceptance(
    started_at: Instant,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
    acceptance: OverlayInteractionAcceptanceOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    run_with_settings_window(
        started_at,
        performance,
        history,
        settings,
        settings_path,
        acceptance.into_settings_window_options(),
    )
}

/// Starts the real-input acceptance app with an optional deterministic Copy race checkpoint.
#[cfg(all(feature = "dev-tools", windows))]
pub(crate) fn run_overlay_interaction_acceptance_with_copy_race(
    started_at: Instant,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
    acceptance: OverlayInteractionAcceptanceOptions,
    copy_race: Option<OverlayInteractionCopyRace>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut window_options = acceptance.into_settings_window_options();
    window_options.interaction_copy_race = copy_race;
    run_with_settings_window(
        started_at,
        performance,
        history,
        settings,
        settings_path,
        window_options,
    )
}

/// Runtime inputs for one isolated, no-input multi-Pin lifecycle acceptance session.
#[derive(Clone, Debug)]
pub struct PinLifecycleAcceptanceOptions {
    pub session_root: PathBuf,
    pub display: crate::platform::display::DisplayInfo,
    pub timeout: Duration,
    pub settle_delay: Duration,
    pub soak_duration: Duration,
    /// Locale used by the Pin windows and recorded in the acceptance report.
    pub locale: crate::i18n::Locale,
    /// Theme used by the Pin windows and recorded in the acceptance report.
    pub theme_mode: crate::theme::ThemeMode,
    /// When enabled, switches locale and theme while all Pin windows remain open.
    pub switch_appearance: bool,
}

/// Runs three real Pin windows without the production tray, hotkeys, or single-instance mutex.
pub fn run_pin_lifecycle_acceptance(
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
    acceptance: PinLifecycleAcceptanceOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    run_native_application(false, move |cx| {
        if let Err(error) = app::open_pin_lifecycle_acceptance(
            performance,
            history,
            settings,
            settings_path,
            acceptance,
            cx,
        ) {
            log::error!(target: "flash_shot::acceptance", "pin_lifecycle_open_failed error={error}");
            std::process::exit(1);
        }
    })?;
    Err(std::io::Error::other("GPUI exited before Pin lifecycle acceptance completed").into())
}

/// Describes the disposable settings window rendered by the native screenshot acceptance probe.
#[derive(Clone, Debug)]
pub struct SettingsUiAcceptanceOptions {
    pub width: f32,
    pub height: f32,
    pub section: String,
    /// Seeds a deterministic Record page state without launching FFmpeg.
    pub recording_state: RecordingUiAcceptanceState,
    /// Seeds the FFmpeg support-check button without probing the installed executable.
    pub recording_support_check_state: RecordingSupportUiAcceptanceState,
    /// Seeds the explicit translation-service test button without making a network request.
    pub translation_service_test_state: TranslationServiceUiAcceptanceState,
    /// Seeds the local OCR support button without probing the installed OCR executable.
    pub ocr_support_check_state: OcrSupportUiAcceptanceState,
    /// Seeds the update check button without contacting a release endpoint.
    pub update_check_state: UpdateUiAcceptanceState,
    /// Selects a zero-based Windows display index for multi-monitor DPI acceptance runs.
    pub display_index: Option<usize>,
    /// Opens a disposable Pin window that displays the same saved-state feedback as production.
    pub pinned_saved_feedback_preview: bool,
}

/// Configuration for the isolated settings navigation input probe.
pub struct SettingsInteractionAcceptanceOptions {
    pub width: f32,
    pub height: f32,
    pub commands: async_channel::Receiver<SettingsInteractionAcceptanceCommand>,
    /// Seeds the Record lifecycle for the optional real-input primary-action probe.
    pub recording_state: RecordingUiAcceptanceState,
    /// Seeds the App update action for the optional real-input business-action probe.
    pub update_check_state: UpdateUiAcceptanceState,
    /// Seeds the Record support action for the optional real-input recovery probe.
    pub recording_support_check_state: RecordingSupportUiAcceptanceState,
    /// Opens production Pin windows so the input probe can verify live appearance updates.
    pub exercise_pin_appearance: bool,
}

/// Describes a synthetic but fully rendered capture overlay used for native screenshot QA.
#[derive(Clone, Copy, Debug)]
pub struct OverlayUiAcceptanceOptions {
    pub width: f32,
    pub height: f32,
    pub scenario: OverlayUiAcceptanceScenario,
}

/// Selects the fixed overlay state shown by the native screenshot acceptance probe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverlayUiAcceptanceScenario {
    /// Shows an uncommitted smart target under the current pointer.
    SmartTarget {
        kind: platform::window_inspector::InspectionKind,
    },
    /// Shows a committed region and optionally opens its progressive action or marking controls.
    SelectedRegion {
        placement: OverlayUiAcceptanceSelectionPlacement,
        show_more_actions: bool,
        show_annotation_controls: bool,
        show_annotation_tool_group: bool,
    },
}

/// Positions the fixed region used to exercise an overlay layout branch in a screenshot probe.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum OverlayUiAcceptanceSelectionPlacement {
    /// Keeps the compact region in the middle of the overlay for dense-toolbar review.
    #[default]
    Centered,
    /// Forces the toolbar and More menu to use their bottom-right edge avoidance paths.
    BottomRight,
}

/// Synthetic Record page states used only by the native screenshot acceptance probe.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RecordingUiAcceptanceState {
    #[default]
    Idle,
    Starting,
    Recording,
    Paused,
    Stopping,
    Cancelled,
    Failed,
}

/// Synthetic FFmpeg support-check states used only by the native screenshot acceptance probe.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RecordingSupportUiAcceptanceState {
    #[default]
    Idle,
    Checking,
}

/// Synthetic translation-service button states used only by the native screenshot acceptance probe.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TranslationServiceUiAcceptanceState {
    #[default]
    Idle,
    Testing,
    Ready,
}

/// Synthetic local-OCR support button states used only by the native screenshot acceptance probe.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum OcrSupportUiAcceptanceState {
    #[default]
    Idle,
    Checking,
}

/// Synthetic update-check states used only by the native screenshot acceptance probe.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum UpdateUiAcceptanceState {
    #[default]
    Idle,
    Checking,
}

#[derive(Clone, Debug)]
struct SettingsWindowOptions {
    width: f32,
    height: f32,
    show: bool,
    section: String,
    recording_state: RecordingUiAcceptanceState,
    recording_support_check_state: RecordingSupportUiAcceptanceState,
    translation_service_test_state: TranslationServiceUiAcceptanceState,
    ocr_support_check_state: OcrSupportUiAcceptanceState,
    update_check_state: UpdateUiAcceptanceState,
    display_index: Option<usize>,
    pinned_saved_feedback_preview: bool,
    /// Reports whether the isolated acceptance shortcut was registered before input starts.
    interaction_shortcut_readiness: Option<SyncSender<bool>>,
    /// Receives process-local recording observations and Record-page restore requests.
    interaction_commands: Option<async_channel::Receiver<OverlayInteractionAcceptanceCommand>>,
    /// `Some` installs the acceptance sink; `None` leaves the production system clipboard active.
    interaction_copy_results: Option<Sender<platform::capture::CaptureFrame>>,
    #[cfg(feature = "dev-tools")]
    interaction_recognition_failure_once: bool,
    /// Optional acceptance-only checkpoint used to order the Copy cancellation race.
    #[cfg(feature = "dev-tools")]
    interaction_copy_race: Option<OverlayInteractionCopyRace>,
    /// Receives no-input history expansion and snapshot commands from the resource runner.
    history_resource_commands: Option<async_channel::Receiver<HistoryResourceAcceptanceCommand>>,
    /// Receives real-input navigation snapshots from the settings acceptance runner.
    settings_interaction_commands:
        Option<async_channel::Receiver<SettingsInteractionAcceptanceCommand>>,
    /// Opens disposable production Pins alongside the settings window for live appearance input.
    #[cfg(windows)]
    open_acceptance_pins: bool,
}

impl Default for SettingsWindowOptions {
    fn default() -> Self {
        Self {
            width: 520.0,
            height: 640.0,
            show: false,
            section: "capture".to_owned(),
            recording_state: RecordingUiAcceptanceState::Idle,
            recording_support_check_state: RecordingSupportUiAcceptanceState::Idle,
            translation_service_test_state: TranslationServiceUiAcceptanceState::Idle,
            ocr_support_check_state: OcrSupportUiAcceptanceState::Idle,
            update_check_state: UpdateUiAcceptanceState::Idle,
            display_index: None,
            pinned_saved_feedback_preview: false,
            interaction_shortcut_readiness: None,
            interaction_commands: None,
            interaction_copy_results: None,
            #[cfg(feature = "dev-tools")]
            interaction_recognition_failure_once: false,
            #[cfg(feature = "dev-tools")]
            interaction_copy_race: None,
            history_resource_commands: None,
            settings_interaction_commands: None,
            #[cfg(windows)]
            open_acceptance_pins: false,
        }
    }
}

/// Runs the shared GPUI application with only the initial settings-window presentation varied.
fn run_with_settings_window(
    started_at: Instant,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
    window_options: SettingsWindowOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    let display_id = window_options
        .display_index
        .map(|index| {
            use crate::platform::display::DisplayProvider;

            let displays = crate::platform::display::SystemDisplayProvider.displays()?;
            displays
                .get(index)
                .map(|display| DisplayId::new(display.platform_id))
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        format!(
                            "display index {index} is unavailable ({} display(s) detected)",
                            displays.len()
                        ),
                    )
                })
        })
        .transpose()?;

    run_native_application(!window_options.show, move |cx| {
        #[cfg(target_os = "macos")]
        let mac_status = if window_options.show {
            None
        } else {
            match platform::macos_status::MacStatusItem::start(settings.locale) {
                Ok(status) => {
                    cx.set_activation_policy(ActivationPolicy::Accessory);
                    Some(status)
                }
                Err(error) => {
                    log::error!(target: "flash_shot::tray", "macos_status_start_failed error={error}");
                    cx.quit();
                    return;
                }
            }
        };
        #[cfg(target_os = "macos")]
        let close_quits = mac_status.is_none();
        #[cfg(not(target_os = "macos"))]
        let close_quits = false;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(
                display_id,
                size(px(window_options.width), px(window_options.height)),
                cx,
            )),
            display_id,
            window_min_size: Some(size(px(420.), px(420.))),
            // Flash Shot runs from its tray icon. The settings surface is restored only
            // when requested, keeping app launch out of the capture workflow.
            show: window_options.show,
            titlebar: Some(TitlebarOptions {
                title: Some("Flash Shot".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        let initial_section = window_options.section.clone();
        let recording_state = window_options.recording_state;
        let recording_support_check_state = window_options.recording_support_check_state;
        let translation_service_test_state = window_options.translation_service_test_state;
        let ocr_support_check_state = window_options.ocr_support_check_state;
        let update_check_state = window_options.update_check_state;
        let pinned_saved_feedback_preview = window_options.pinned_saved_feedback_preview;
        let interaction_shortcut_readiness = window_options.interaction_shortcut_readiness;
        let interaction_commands = window_options.interaction_commands;
        let interaction_copy_results = window_options.interaction_copy_results;
        #[cfg(feature = "dev-tools")]
        let interaction_recognition_failure_once =
            window_options.interaction_recognition_failure_once;
        #[cfg(feature = "dev-tools")]
        let interaction_copy_race = window_options.interaction_copy_race;
        let history_resource_commands = window_options.history_resource_commands;
        let settings_interaction_commands = window_options.settings_interaction_commands;
        #[cfg(windows)]
        let open_acceptance_pins = window_options.open_acceptance_pins;
        let task = cx.open_window(options, move |window, cx| {
            let performance = performance.clone();
            let startup_performance = performance.clone();
            let app = if let Some(commands) = history_resource_commands {
                let app = cx.new(|cx| {
                    FlashShotApp::new_for_acceptance(
                        performance,
                        history,
                        settings,
                        settings_path,
                        cx,
                    )
                });
                app.update(cx, |_, cx| {
                    FlashShotApp::listen_for_history_resource_commands(commands, cx)
                });
                app
            } else if let Some(copy_results) = interaction_copy_results {
                cx.new(|cx| {
                    #[cfg(feature = "dev-tools")]
                    let image_clipboard = Arc::new(OverlayInteractionClipboard::with_race(
                        copy_results,
                        interaction_copy_race,
                    ));
                    #[cfg(not(feature = "dev-tools"))]
                    let image_clipboard = Arc::new(OverlayInteractionClipboard::new(copy_results));
                    FlashShotApp::new_for_overlay_interaction(
                        performance,
                        history,
                        settings,
                        settings_path,
                        image_clipboard,
                        cx,
                    )
                })
            } else {
                cx.new(|cx| FlashShotApp::new(performance, history, settings, settings_path, cx))
            };
            #[cfg(feature = "dev-tools")]
            if interaction_recognition_failure_once {
                app.update(cx, |app, _| app.inject_recognition_failure_for_acceptance());
            }
            let settings_window = platform::settings_window::SettingsWindow::from_window(window);
            #[cfg(target_os = "macos")]
            if settings_window.is_none() {
                log::error!(target: "flash_shot::lifecycle", "settings_window_binding_failed");
                cx.defer(app::request_application_quit);
                return app;
            }
            if let Some(handle) = settings_window {
                // 在服务接收事件前保存窗口控制对象。
                app.update(cx, |app, _| app.set_settings_window_handle(handle));
            }
            #[cfg(target_os = "macos")]
            if let Some((status, events)) = mac_status {
                app.update(cx, |app, cx| app.install_mac_status(status, events, cx));
            }
            if let Some(readiness) = interaction_shortcut_readiness {
                let _ = readiness.send(app.read(cx).capture_shortcut_active_for_acceptance());
            }
            if let Some(commands) = interaction_commands {
                app.update(cx, |_, cx| {
                    FlashShotApp::listen_for_overlay_interaction_commands(commands, cx)
                });
            }
            if let Some(commands) = settings_interaction_commands {
                app.update(cx, |_, cx| {
                    FlashShotApp::listen_for_settings_interaction_commands(commands, cx)
                });
            }
            app.update(cx, |app, _| {
                app.set_settings_section_for_acceptance(&initial_section);
                app.set_recording_state_for_acceptance(recording_state);
                app.set_recording_support_check_for_acceptance(recording_support_check_state);
                app.set_translation_service_test_for_acceptance(translation_service_test_state);
                app.set_ocr_support_check_for_acceptance(ocr_support_check_state);
                app.set_update_check_for_acceptance(update_check_state);
            });
            #[cfg(windows)]
            if open_acceptance_pins {
                let acceptance_app = app.clone();
                cx.defer(move |cx| {
                    acceptance_app.update(cx, |app, cx| app.open_pinned_appearance_acceptance(cx));
                });
            }
            if pinned_saved_feedback_preview {
                let preview_app = app.clone();
                cx.defer(move |cx| {
                    preview_app.update(cx, |app, cx| app.open_pinned_saved_feedback_preview(cx));
                });
            }
            // Flash Shot starts as a tray service with its settings window hidden.
            // Measuring readiness after the app installs its shortcut and tray is
            // meaningful here; a hidden settings window may never paint a frame.
            startup_performance.record_duration("startup_to_service_ready", started_at.elapsed());
            // The settings surface is an on-demand control panel, not the
            // application's lifetime. Closing it returns Flash Shot to the tray.
            let close_app = app.clone();
            window.on_window_should_close(cx, move |_, cx| {
                if close_quits {
                    app::request_application_quit(cx);
                    return false;
                }
                close_app.update(cx, |app, _| app.hide_settings_window());
                false
            });
            app
        });
        cx.spawn(async move |cx| {
            if let Err(error) = task.await {
                log::error!(target: "flash_shot::lifecycle", "main_window_open_failed error={error}");
                cx.update(|cx| cx.quit());
            }
        }).detach();
    })
}

/// Configures one disposable GPUI process with the shared menu and shutdown conventions.
fn run_native_application(
    accessory_initial: bool,
    startup: impl FnOnce(&mut App) + 'static,
) -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let _guard = runtime.enter();
    let application = gpui::application();
    #[cfg(target_os = "macos")]
    let application = if accessory_initial {
        // GPUI 的 macOS 平台在启动运行循环前设置 Accessory 策略。
        application.with_windowing(WindowingRequest::Headless)
    } else {
        application
    };
    #[cfg(not(target_os = "macos"))]
    let _ = accessory_initial;
    application.run(move |cx| {
        cx.set_menus(build_menus());
        cx.on_action(|_: &Quit, cx: &mut App| app::request_application_quit(cx));
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("alt-f4", Quit, None),
        ]);
        startup(cx);
    });
    Ok(())
}

#[cfg(test)]
mod recording_quit_phase_tests {
    use super::{OverlayInteractionRecordingState, RecordingQuitPhase};

    #[test]
    fn b6b2_quit_phase_requires_exact_state_flags() {
        for bits in 0..64_u8 {
            let state = OverlayInteractionRecordingState {
                active: bits & 1 != 0,
                starting: bits & 2 != 0,
                stopping: bits & 4 != 0,
                paused: bits & 8 != 0,
                support_probe: bits & 16 != 0,
                audio_probe: bits & 32 != 0,
                probe_pid: (bits & 48 != 0).then_some(123),
                target: None,
                target_bounds: None,
                progress_frame: 0,
                progress_time_us: 0,
                status: String::new(),
            };
            for (phase, expected, label) in [
                (RecordingQuitPhase::Active, 1, "active"),
                (RecordingQuitPhase::Starting, 2, "starting"),
                (RecordingQuitPhase::Stopping, 5, "stopping"),
                (RecordingQuitPhase::Paused, 9, "paused"),
                (RecordingQuitPhase::Support, 16, "support"),
                (RecordingQuitPhase::Audio, 32, "audio"),
            ] {
                assert_eq!(
                    phase.matches(&state),
                    bits == expected,
                    "{phase:?}, flags={bits}"
                );
                assert_eq!(phase.label(), label);
                if phase.is_probe() {
                    let mut without_pid = state.clone();
                    without_pid.probe_pid = None;
                    assert!(!phase.matches(&without_pid));
                    without_pid.probe_pid = Some(0);
                    assert!(!phase.matches(&without_pid));
                }
            }
        }
    }
}
