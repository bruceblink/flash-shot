//! GPUI capture workspace state and module boundaries.

mod capture_core;
mod history_search;
mod overlay;
pub(crate) mod overlay_toolbar;
pub(crate) use overlay_toolbar::AnnotationToolGroup;
mod pin_acceptance;
mod pinned;
mod render_image;
mod scroll_control;
mod view;
mod workflow;

/// The current app entity is the single normal Quit coordinator. A startup
/// failure with no entity may quit directly; it cannot own a recording.
struct RecordingQuitTarget(gpui::WeakEntity<FlashShotApp>);
impl gpui::Global for RecordingQuitTarget {}

pub(crate) fn request_application_quit(cx: &mut gpui::App) {
    let target = cx
        .try_global::<RecordingQuitTarget>()
        .and_then(|target| target.0.upgrade());
    if let Some(app) = target {
        app.update(cx, |app, cx| app.request_recording_quit(cx));
    } else {
        cx.quit();
    }
}

use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Instant,
};

use gpui::{
    App, AsyncApp, Context, EntityInputHandler, FocusHandle, Focusable, RenderImage, Subscription,
    UTF16Selection, WeakEntity, Window, WindowHandle,
};

use crate::{
    domain::{
        annotation::{
            AnnotationDocument, AnnotationEditor, AnnotationId, AnnotationStyle, AnnotationTool,
            CommandHistory,
        },
        geometry::PhysicalPoint,
        selection::SelectionDrag,
        session::{CaptureSession, CaptureSessionState},
    },
    history::ScreenshotHistory,
    i18n::{Locale, UiText},
    performance::PerformanceRecorder,
    platform::{
        autostart::{AutoStartService, AutoStartState, SystemAutoStart},
        capture::CaptureFrame,
        clipboard::{ClipboardService, SystemClipboard},
        shortcut::{
            CaptureShortcut, GlobalShortcutService, ShortcutAction, ShortcutBinding, ShortcutEvent,
        },
        tray::{
            TrayAutoStartState, TrayEvent, TrayLocale, TrayNotification, TrayRecordingState,
            TrayRecordingTarget, TrayService,
        },
        window_inspector::{InspectionKind, InspectionTarget},
    },
    settings::UserSettings,
    theme::ThemeColors,
};

/// Keeps the native shortcut mapping of GPUI 0.3.6 for pure keyboard command parsers.
/// The new GPUI API needs an App to distinguish the runtime platform. Flash Shot's native
/// executables use the compilation target, preserving Ctrl on Windows/Linux and Cmd on macOS.
fn native_secondary_modifier(modifiers: &gpui::Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        modifiers.platform
    } else {
        modifiers.control
    }
}

/// Opens the capture-overlay acceptance surface while keeping the overlay implementation private.
pub(crate) fn open_overlay_ui_acceptance(
    started_at: Instant,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
    acceptance: crate::OverlayUiAcceptanceOptions,
    cx: &mut App,
) -> Result<(), Box<dyn std::error::Error>> {
    overlay::open_ui_acceptance(
        started_at,
        performance,
        history,
        settings,
        settings_path,
        acceptance,
        cx,
    )
}

/// Opens the isolated multi-Pin lifecycle while keeping Pin internals inside the app module.
pub(crate) fn open_pin_lifecycle_acceptance(
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
    acceptance: crate::PinLifecycleAcceptanceOptions,
    cx: &mut App,
) -> Result<(), Box<dyn std::error::Error>> {
    pin_acceptance::open(
        performance,
        history,
        settings,
        settings_path,
        acceptance,
        cx,
    )
}

/// One assisted-scroll request owns its cursor until settling or cancellation.
/// Clearing this field in any existing capture reset also drops the cursor lease.
struct PendingAutoScroll {
    generation: u64,
    cursor: crate::platform::scroll::ScrollCursorRestore,
}

pub struct FlashShotApp {
    colors: ThemeColors,
    session: CaptureSession,
    frame: Option<CaptureFrame>,
    annotation_document: Option<AnnotationDocument>,
    annotation_history: CommandHistory,
    annotation_editor: AnnotationEditor,
    annotation_tool: Option<AnnotationTool>,
    annotation_style: AnnotationStyle,
    selected_annotation: Option<AnnotationId>,
    next_annotation_id: u64,
    next_sequence_number: u32,
    text_edit: Option<TextEdit>,
    text_edit_annotation: Option<AnnotationId>,
    preview: Option<Arc<RenderImage>>,
    selection_drag: SelectionDrag,
    hover_pixel: Option<PhysicalPoint>,
    inspection_target: Option<InspectionTarget>,
    // The current smart-selection preference is session-scoped. Control mode follows the
    // automatic deepest UI Automation hit; Window mode uses the containing top-level window.
    smart_target_kind: InspectionKind,
    pending_click_target: Option<InspectionTarget>,
    // Acceptance-only override keeps a one-pixel geometry probe independent of smart-target discovery.
    selection_acceptance_disable_smart_target_once: bool,
    inspection_request: Option<PhysicalPoint>,
    inspection_in_flight: bool,
    manual_scroll: crate::scroll::ManualScrollCapture,
    manual_scroll_selection: Option<crate::domain::geometry::PhysicalRect>,
    manual_scroll_capture_in_flight: bool,
    manual_scroll_finish_in_flight: bool,
    manual_scroll_auto_capture: Option<PendingAutoScroll>,
    recording_control: Option<crate::recording::RecordingControl>,
    recording_exit_gate: crate::recording::RecordingExitGate,
    // Acceptance-only flag that renders live Record controls without starting an FFmpeg worker.
    recording_acceptance_active: bool,
    recording_progress: crate::recording::RecordingProgress,
    recording_start_in_flight: bool,
    recording_start_probe_cancellation: Option<crate::recording::ProbeCancellationSource>,
    recording_stopping: bool,
    recording_paused: bool,
    recording_support_check_in_flight: bool,
    recording_support_check_generation: u64,
    recording_support_probe_cancellation: Option<crate::recording::ProbeCancellationSource>,
    recording_audio: RecordingAudioSelection,
    recording_audio_discovery_in_flight: bool,
    recording_audio_probe_cancellation: Option<crate::recording::ProbeCancellationSource>,
    recording_display: RecordingDisplaySelection,
    recording_display_discovery_in_flight: bool,
    recording_directory_check_in_flight: bool,
    update_check_in_flight: bool,
    update_check_generation: u64,
    auto_start_enabled: bool,
    capture_delay_seconds: u8,
    delayed_capture_generation: Option<u64>,
    delayed_capture_remaining_seconds: Option<u8>,
    full_screen_copy_generation: Option<u64>,
    // A selection Copy owns the image-clipboard slot until its background task has stopped or
    // committed. Its id is independent from capture generations so normal tools may continue.
    selection_copy: Option<SelectionCopyLease>,
    // A single shared lease prevents independent UI surfaces from racing to replace clipboard
    // contents while their heavy image encoding remains off the UI thread.
    clipboard_write_sequence: u64,
    clipboard_write_lease: Option<ClipboardWriteLease>,
    full_screen_save_generation: Option<u64>,
    full_screen_pin_generation: Option<u64>,
    clipboard_pin_generation: Option<u64>,
    // One foreground history reader owns its file until the background task finishes.
    history_reader: Option<HistoryReaderLease>,
    // A generic file picker may still select a managed history image, so it reserves the history
    // file set until its async result returns to the UI for completion handling.
    generic_open_generation: Option<u64>,
    // One managed save owns the history index while recording it may prune an older PNG.
    history_write_generation: Option<u64>,
    history_write_sequence: u64,
    // A folder picker owns the history root until its result has either been applied or discarded.
    history_root_change_in_flight: bool,
    pinned_save_in_flight: bool,
    include_cursor: bool,
    recognition_result: Option<RecognitionResult>,
    recognition_retry: Option<RecognitionRetry>,
    recognition_in_flight: bool,
    recognition_generation: u64,
    ocr_recognition_cancellation: Option<crate::ocr::OcrCancellationSource>,
    #[cfg(feature = "dev-tools")]
    recognition_failure_once: bool,
    translation_service_test_in_flight: bool,
    translation_service_test_generation: u64,
    ocr_support_check_in_flight: bool,
    ocr_support_check_generation: u64,
    ocr_support_cancellation: Option<crate::ocr::OcrCancellationSource>,
    overlay_more_actions: bool,
    overlay_annotation_controls: bool,
    annotation_tool_group: Option<AnnotationToolGroup>,
    annotation_tool_group_owner: Option<String>,
    operation_generation: u64,
    overlay_windows: Vec<WindowHandle<overlay::CaptureOverlay>>,
    // Native opens are asynchronous; keep capture preflight closed until every result is handled.
    pending_window_opens: usize,
    // Deferred native window removal remains observable until the close callback has run.
    capture_teardown_pending: bool,
    capture_teardown_windows: HashSet<gpui::WindowId>,
    pinned_windows: Vec<WindowHandle<pinned::PinnedImage>>,
    scroll_window: Option<WindowHandle<scroll_control::ManualScrollControl>>,
    settings_window_handle: Option<crate::platform::settings_window::SettingsWindow>,
    focus_handle: FocusHandle,
    settings_navigation_focus: [FocusHandle; 4],
    capture_shortcut: String,
    capture_shortcut_enabled: bool,
    settings_section: SettingsSection,
    settings: UserSettings,
    settings_path: PathBuf,
    status: String,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    // Tracks the workflow that produced the current editable frame so managed quick saves keep
    // scrolling screenshots distinguishable from ordinary selections in history.
    history_source: crate::history::HistorySource,
    history_expanded: bool,
    history_filter: HistoryFilter,
    history_search: HistorySearch,
    history_clear_confirmation: bool,
    history_clear_scope: HistoryClearScope,
    history_clear_count: usize,
    history_clear_paths: Vec<PathBuf>,
    quick_save_directory_check_in_flight: bool,
    history_selected_paths: HashSet<PathBuf>,
    history_keyboard_focus: Option<PathBuf>,
    history_clear_in_flight: bool,
    history_retention_target: Option<u16>,
    history_deletions_in_flight: HashSet<PathBuf>,
    history_thumbnails: HashMap<PathBuf, Arc<RenderImage>>,
    history_thumbnail_loading: HashSet<PathBuf>,
    // Keeps a large Library expansion from queuing one full PNG decode per saved capture.
    history_thumbnail_pending: VecDeque<PathBuf>,
    history_thumbnail_failed: HashSet<PathBuf>,
    // Invalidates best-effort thumbnail reads when a file mutation starts or completes.
    history_thumbnail_revision: u64,
    image_clipboard: Arc<dyn ClipboardService + Send + Sync>,
    #[cfg(windows)]
    system_services: SystemServices,
    _shutdown: Subscription,
    _window_closed: Subscription,
    _shortcut: Option<GlobalShortcutService>,
    _tray: Option<TrayService>,
    #[cfg(target_os = "macos")]
    _mac_status: Option<crate::platform::macos_status::MacStatusItem>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SystemServices {
    Production,
    DisabledForAcceptance,
}

/// Owns one selection Copy while its background preparation and clipboard commit are active.
///
/// The cancellation state crosses the UI/background boundary so Escape can stop a copy before
/// it reaches the irreversible native clipboard write.
pub(super) struct SelectionCopyLease {
    pub(super) id: u64,
    pub(super) status_generation: u64,
    pub(super) recognition_generation: u64,
    pub(super) cancellation: Arc<SelectionCopyCancellation>,
    pub(super) cancel_requested: bool,
}

impl SelectionCopyLease {
    /// Lets only the first Escape belong to Copy; a later Escape closes the editor normally.
    pub(super) const fn owns_escape(&self) -> bool {
        !self.cancel_requested
    }
}

/// Identifies the one asynchronous task that currently owns an image clipboard write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct ClipboardWriteLease {
    pub(super) id: u64,
}

/// Coordinates the last cancellable point before a selection Copy changes the system clipboard.
pub(super) struct SelectionCopyCancellation {
    state: AtomicU8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SelectionCopyCancelRequest {
    CancelledBeforeCommit,
    AlreadyCancelled,
    ClipboardCommitStarted,
}

const SELECTION_COPY_PREPARING: u8 = 0;
const SELECTION_COPY_CANCELLED: u8 = 1;
const SELECTION_COPY_COMMITTING: u8 = 2;
const SELECTION_COPY_COMMITTED: u8 = 3;

impl Default for SelectionCopyCancellation {
    fn default() -> Self {
        Self {
            state: AtomicU8::new(SELECTION_COPY_PREPARING),
        }
    }
}

impl SelectionCopyCancellation {
    /// Claims the native clipboard write only if cancellation has not already won the race.
    pub(super) fn begin_clipboard_commit(&self) -> bool {
        self.state
            .compare_exchange(
                SELECTION_COPY_PREPARING,
                SELECTION_COPY_COMMITTING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    /// Marks the clipboard call as finished, including a failed call that may have emptied it.
    pub(super) fn finish_clipboard_commit(&self) {
        self.state
            .store(SELECTION_COPY_COMMITTED, Ordering::Release);
    }

    /// Requests cancellation while pixel preparation is still reversible.
    pub(super) fn request_cancel(&self) -> SelectionCopyCancelRequest {
        loop {
            match self.state.load(Ordering::Acquire) {
                SELECTION_COPY_PREPARING => {
                    if self
                        .state
                        .compare_exchange(
                            SELECTION_COPY_PREPARING,
                            SELECTION_COPY_CANCELLED,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok()
                    {
                        return SelectionCopyCancelRequest::CancelledBeforeCommit;
                    }
                }
                SELECTION_COPY_CANCELLED => return SelectionCopyCancelRequest::AlreadyCancelled,
                SELECTION_COPY_COMMITTING | SELECTION_COPY_COMMITTED => {
                    return SelectionCopyCancelRequest::ClipboardCommitStarted;
                }
                _ => unreachable!("selection Copy cancellation state is valid"),
            }
        }
    }

    /// Checks whether Escape cancelled the task before it begins expensive pixel preparation.
    pub(super) fn is_cancelled(&self) -> bool {
        self.state.load(Ordering::Acquire) == SELECTION_COPY_CANCELLED
    }
}

impl crate::platform::clipboard::ClipboardCommitGate for SelectionCopyCancellation {
    fn is_cancelled(&self) -> bool {
        self.is_cancelled()
    }

    fn begin_clipboard_commit(&self) -> bool {
        self.begin_clipboard_commit()
    }

    fn finish_clipboard_commit(&self) {
        self.finish_clipboard_commit();
    }
}

/// The settings window is intentionally segmented so the capture service has
/// no always-visible command surface and each configuration task stays small.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum SettingsSection {
    #[default]
    Capture,
    Files,
    Recording,
    System,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum HistoryFilter {
    #[default]
    All,
    Selection,
    Scrolling,
    FullScreen,
    Pinned,
}

/// Names which part of the history list a destructive clear request targets.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum HistoryClearScope {
    #[default]
    All,
    Filtered,
    Selected,
    Single,
}

/// Identifies the user-visible history action that currently owns one saved PNG.
///
/// Open, Copy, and Pin all decode the same managed file asynchronously, so they share one lease
/// instead of relying on unrelated session state or clipboard flags.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HistoryReaderKind {
    Open,
    Copy,
    Pin,
}

/// Keeps the active history reader tied to the exact request that started it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct HistoryReaderLease {
    pub(super) kind: HistoryReaderKind,
    pub(super) generation: u64,
    pub(super) path: PathBuf,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct HistorySearch {
    content: String,
    selected_range: Range<usize>,
    marked_range: Option<Range<usize>>,
    active: bool,
}

impl HistoryFilter {
    pub(super) const ALL: [Self; 5] = [
        Self::All,
        Self::Selection,
        Self::Scrolling,
        Self::FullScreen,
        Self::Pinned,
    ];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Selection => "Selections",
            Self::Scrolling => "Scrolling",
            Self::FullScreen => "Full screen",
            Self::Pinned => "Pinned",
        }
    }

    pub(super) const fn matches(self, source: crate::history::HistorySource) -> bool {
        match self {
            Self::All => true,
            Self::Selection => matches!(source, crate::history::HistorySource::Selection),
            Self::Scrolling => matches!(source, crate::history::HistorySource::Scrolling),
            Self::FullScreen => matches!(source, crate::history::HistorySource::FullScreen),
            Self::Pinned => matches!(source, crate::history::HistorySource::Pinned),
        }
    }
}

/// Applies the same source and filename rules to rendering and filtered deletion.
pub(super) fn history_entry_matches(
    entry: &crate::history::HistoryEntry,
    filter: HistoryFilter,
    query: &str,
    locale: Locale,
) -> bool {
    if !filter.matches(entry.source) {
        return false;
    }
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let localized_source_label = entry.source.localized_label(locale).to_lowercase();
    let stable_source_label = entry.source.stable_label().to_lowercase();
    entry
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_lowercase().contains(&query))
        || localized_source_label.contains(&query)
        || stable_source_label.contains(&query)
}

/// Returns selected history paths that still belong to the current filtered list.
/// Keeping this snapshot derived from the history store prevents a stale selection from
/// widening a later batch deletion after files or filters have changed.
pub(super) fn selected_history_paths(
    entries: &std::collections::VecDeque<crate::history::HistoryEntry>,
    selected: &HashSet<PathBuf>,
    filter: HistoryFilter,
    query: &str,
    locale: Locale,
) -> Vec<PathBuf> {
    entries
        .iter()
        .filter(|entry| selected.contains(&entry.path))
        .filter(|entry| history_entry_matches(entry, filter, query, locale))
        .map(|entry| entry.path.clone())
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct TextEdit {
    pub(super) origin: PhysicalPoint,
    pub(super) content: String,
    pub(super) selected_range: Range<usize>,
    pub(super) marked_range: Option<Range<usize>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct RecognitionResult {
    pub(super) title: String,
    pub(super) text: String,
}

/// Identifies the failed selection workflow that can be rerun without losing the overlay.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RecognitionRetry {
    Ocr,
    Translation,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) enum RecordingAudioSelection {
    #[default]
    Automatic,
    Disabled,
    Source(crate::recording::AudioSource),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) enum RecordingDisplaySelection {
    #[default]
    Primary,
    Display {
        id: String,
        index: usize,
        width: u32,
        height: u32,
    },
}

impl TextEdit {
    pub(super) fn new(origin: PhysicalPoint) -> Self {
        Self::with_content(origin, String::new(), false)
    }

    pub(super) fn with_content(origin: PhysicalPoint, content: String, select_all: bool) -> Self {
        let selected_range = if select_all { 0..content.len() } else { 0..0 };
        Self {
            origin,
            content,
            selected_range,
            marked_range: None,
        }
    }
}

impl FlashShotApp {
    #[cfg(feature = "dev-tools")]
    pub(crate) fn inject_recognition_failure_for_acceptance(&mut self) {
        self.recognition_failure_once = true;
    }

    pub(crate) fn set_settings_window_handle(
        &mut self,
        handle: crate::platform::settings_window::SettingsWindow,
    ) {
        self.settings_window_handle = Some(handle);
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn install_mac_status(
        &mut self,
        status: crate::platform::macos_status::MacStatusItem,
        events: async_channel::Receiver<TrayEvent>,
        cx: &mut Context<Self>,
    ) {
        self._mac_status = Some(status);
        Self::listen_for_tray(events, cx);
    }

    pub(super) fn notify_user(&self, title: &str, body: &str) {
        let Some(tray) = self._tray.as_ref() else {
            return;
        };
        if let Err(error) = tray.notify(TrayNotification::new(title, body)) {
            log::warn!(target: "flash_shot::tray", "user_notification_failed error={error}");
        }
    }

    /// Mirrors the recording lifecycle into the independent Windows tray thread.
    ///
    /// A missing tray is harmless: recording continues, while notification-area commands remain
    /// unavailable on platforms that do not support them.
    pub(super) fn set_tray_recording_state(&self, state: TrayRecordingState) {
        if let Some(tray) = self._tray.as_ref() {
            tray.set_recording_state(state);
        }
    }

    /// Mirrors the active UI language into the native tray before its next menu opens.
    pub(super) fn set_tray_locale(&self, locale: crate::i18n::Locale) {
        #[cfg(target_os = "macos")]
        if let Some(status) = self._mac_status.as_ref() {
            status.set_locale(locale);
        }
        if let Some(tray) = self._tray.as_ref() {
            tray.set_locale(match locale {
                crate::i18n::Locale::English => TrayLocale::English,
                crate::i18n::Locale::SimplifiedChinese => TrayLocale::SimplifiedChinese,
            });
        }
    }

    /// Mirrors the active recording target into the tray's pause and stop labels.
    pub(super) fn set_tray_recording_target(&self, target: TrayRecordingTarget) {
        if let Some(tray) = self._tray.as_ref() {
            tray.set_recording_target(target);
        }
    }

    /// Returns tray controls to their display-recording idle state without relabeling an active
    /// region or window recording during the state transition.
    pub(super) fn reset_tray_recording_to_idle(&self) {
        self.set_tray_recording_state(TrayRecordingState::Idle);
        self.set_tray_recording_target(TrayRecordingTarget::Display);
    }

    /// Mirrors Windows sign-in ownership into the tray so unsafe entry replacement is impossible.
    pub(super) fn set_tray_auto_start_state(&self, state: AutoStartState) {
        let state = match state {
            AutoStartState::Enabled => TrayAutoStartState::Enabled,
            AutoStartState::Disabled => TrayAutoStartState::Disabled,
            AutoStartState::ManagedByAnotherExecutable => {
                TrayAutoStartState::ManagedByAnotherExecutable
            }
        };
        if let Some(tray) = self._tray.as_ref() {
            tray.set_auto_start_state(state);
        }
    }

    /// Mirrors the saved cursor preference into the tray check mark for capture commands.
    pub(super) fn set_tray_capture_cursor_enabled(&self, enabled: bool) {
        if let Some(tray) = self._tray.as_ref() {
            tray.set_capture_cursor_enabled(enabled);
        }
    }

    /// Mirrors the live global-hotkey registration into the native tray check mark.
    pub(super) fn set_tray_capture_shortcut_enabled(&self, enabled: bool) {
        if let Some(tray) = self._tray.as_ref() {
            tray.set_capture_shortcut_enabled(enabled);
        }
    }

    /// Lets the isolated input runner refuse before sending keys when F24 registration failed.
    pub(crate) const fn capture_shortcut_active_for_acceptance(&self) -> bool {
        self.capture_shortcut_enabled
    }

    /// Verifies that an acceptance app owns no process-wide shortcut or tray integration.
    #[cfg(windows)]
    pub(crate) fn system_services_disabled_for_acceptance(&self) -> bool {
        self.system_services == SystemServices::DisabledForAcceptance
            && self._shortcut.is_none()
            && self._tray.is_none()
            && !self.capture_shortcut_enabled
    }

    pub fn new(
        performance: PerformanceRecorder,
        history: ScreenshotHistory,
        settings: UserSettings,
        settings_path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_system_services(
            performance,
            history,
            settings,
            settings_path,
            Arc::new(SystemClipboard),
            SystemServices::Production,
            cx,
        )
    }

    /// Builds an isolated acceptance app without registering hotkeys, tray icons, or autostart.
    pub(crate) fn new_for_acceptance(
        performance: PerformanceRecorder,
        history: ScreenshotHistory,
        settings: UserSettings,
        settings_path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_system_services(
            performance,
            history,
            settings,
            settings_path,
            Arc::new(SystemClipboard),
            SystemServices::DisabledForAcceptance,
            cx,
        )
    }

    /// Builds the production shortcut workflow with a disposable selection-copy destination.
    ///
    /// Native input acceptance still exercises the real global shortcut and overlay lifecycle,
    /// while the injected sink prevents its Copy action from replacing the user's clipboard.
    pub(crate) fn new_for_overlay_interaction(
        performance: PerformanceRecorder,
        history: ScreenshotHistory,
        settings: UserSettings,
        settings_path: PathBuf,
        image_clipboard: Arc<dyn ClipboardService + Send + Sync>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_system_services(
            performance,
            history,
            settings,
            settings_path,
            image_clipboard,
            SystemServices::Production,
            cx,
        )
    }

    /// Initializes shared workflow state while making system-wide services an explicit boundary.
    fn new_with_system_services(
        performance: PerformanceRecorder,
        history: ScreenshotHistory,
        settings: UserSettings,
        settings_path: PathBuf,
        image_clipboard: Arc<dyn ClipboardService + Send + Sync>,
        system_services: SystemServices,
        cx: &mut Context<Self>,
    ) -> Self {
        let shutdown = cx.on_app_quit(|this, cx| {
            this.shutdown(cx);
            async {}
        });
        let app = cx.entity().downgrade();
        cx.set_global(RecordingQuitTarget(app.clone()));
        let window_closed = cx.on_window_closed(move |cx, window_id| {
            if let Some(app) = app.upgrade() {
                app.update(cx, |app, cx| {
                    app.unregister_capture_overlay(window_id, cx);
                    app.unregister_pinned_window(window_id, cx);
                });
            }
        });
        let production_services = system_services == SystemServices::Production;
        let secondary_shortcuts = [
            settings.full_screen_shortcut.as_deref(),
            settings.focused_window_shortcut.as_deref(),
        ];
        let capture_shortcut = if production_services {
            match settings
                .capture_shortcut
                .as_deref()
                .map(str::parse)
                .transpose()
            {
                Ok(Some(shortcut)) => shortcut,
                Ok(None) => match crate::platform::shortcut::capture_shortcut_from_environment(
                    secondary_shortcuts,
                ) {
                    Ok(shortcut) => shortcut,
                    Err(error) => {
                        log::warn!(target: "flash_shot::shortcut", "capture_hotkey_config_invalid error={error}");
                        crate::platform::shortcut::default_capture_shortcut_avoiding(
                            secondary_shortcuts,
                        )
                    }
                },
                Err(error) => {
                    log::warn!(target: "flash_shot::shortcut", "saved_capture_hotkey_invalid error={error}");
                    crate::platform::shortcut::default_capture_shortcut_avoiding(
                        secondary_shortcuts,
                    )
                }
            }
        } else {
            crate::platform::shortcut::default_capture_shortcut()
        };
        let capture_shortcut_label = capture_shortcut.to_string();
        let mut shortcut_error = None;
        let shortcut = if production_services && settings.capture_shortcut_enabled {
            match register_global_shortcuts(capture_shortcut, &settings) {
                Ok((service, events)) => {
                    Self::listen_for_shortcut(events, cx);
                    Some(service)
                }
                Err(error) => {
                    log::warn!(target: "flash_shot::shortcut", "capture_hotkey_unavailable error={error}");
                    shortcut_error = Some(error.to_string());
                    None
                }
            }
        } else {
            None
        };
        let capture_shortcut_enabled = shortcut.is_some();
        let locale = settings.locale;
        let status = if !production_services {
            locale
                .text(UiText::ReadySystemServicesDisabledForAcceptance)
                .to_owned()
        } else if capture_shortcut_enabled {
            locale.ready_with_shortcut(&capture_shortcut_label)
        } else if let Some(error) = shortcut_error.as_deref() {
            locale.format_template(UiText::GlobalShortcutsRegisterFailed, &[("error", error)])
        } else {
            locale.text(UiText::ReadyGlobalShortcutDisabled).to_owned()
        };
        let tray = if production_services {
            match TrayService::start() {
                Ok((service, events)) => {
                    Self::listen_for_tray(events, cx);
                    Some(service)
                }
                Err(error) => {
                    log::warn!(target: "flash_shot::tray", "tray_unavailable error={error}");
                    None
                }
            }
        } else {
            None
        };
        let auto_start_enabled = if production_services {
            match std::env::current_exe()
                .ok()
                .map(|executable| SystemAutoStart.state(&executable))
            {
                Some(Ok(AutoStartState::Enabled)) => true,
                Some(Ok(AutoStartState::Disabled | AutoStartState::ManagedByAnotherExecutable)) => {
                    false
                }
                Some(Err(error)) => {
                    log::warn!(target: "flash_shot::autostart", "auto_start_state_read_failed error={error}");
                    false
                }
                None => false,
            }
        } else {
            false
        };
        if let (Some(tray), Ok(executable)) = (tray.as_ref(), std::env::current_exe())
            && let Ok(state) = SystemAutoStart.state(&executable)
        {
            let state = match state {
                AutoStartState::Enabled => TrayAutoStartState::Enabled,
                AutoStartState::Disabled => TrayAutoStartState::Disabled,
                AutoStartState::ManagedByAnotherExecutable => {
                    TrayAutoStartState::ManagedByAnotherExecutable
                }
            };
            tray.set_auto_start_state(state);
        }
        if let Some(tray) = tray.as_ref() {
            tray.set_locale(match settings.locale {
                crate::i18n::Locale::English => TrayLocale::English,
                crate::i18n::Locale::SimplifiedChinese => TrayLocale::SimplifiedChinese,
            });
            tray.set_capture_cursor_enabled(settings.include_cursor);
            tray.set_capture_shortcut_enabled(capture_shortcut_enabled);
        }

        Self {
            colors: ThemeColors::for_mode(settings.theme_mode),
            session: CaptureSession::default(),
            frame: None,
            annotation_document: None,
            annotation_history: CommandHistory::default(),
            annotation_editor: AnnotationEditor::default(),
            annotation_tool: None,
            annotation_style: AnnotationStyle::default(),
            selected_annotation: None,
            next_annotation_id: 1,
            next_sequence_number: 1,
            text_edit: None,
            text_edit_annotation: None,
            preview: None,
            selection_drag: SelectionDrag::default(),
            hover_pixel: None,
            inspection_target: None,
            smart_target_kind: InspectionKind::Control,
            pending_click_target: None,
            selection_acceptance_disable_smart_target_once: false,
            inspection_request: None,
            inspection_in_flight: false,
            manual_scroll: crate::scroll::ManualScrollCapture::default(),
            manual_scroll_selection: None,
            manual_scroll_capture_in_flight: false,
            manual_scroll_finish_in_flight: false,
            manual_scroll_auto_capture: None,
            recording_control: None,
            recording_exit_gate: crate::recording::RecordingExitGate::default(),
            recording_acceptance_active: false,
            recording_progress: Default::default(),
            recording_start_in_flight: false,
            recording_start_probe_cancellation: None,
            recording_stopping: false,
            recording_paused: false,
            recording_support_check_in_flight: false,
            recording_support_check_generation: 0,
            recording_support_probe_cancellation: None,
            recording_audio: RecordingAudioSelection::Automatic,
            recording_audio_discovery_in_flight: false,
            recording_audio_probe_cancellation: None,
            recording_display: RecordingDisplaySelection::Primary,
            recording_display_discovery_in_flight: false,
            recording_directory_check_in_flight: false,
            update_check_in_flight: false,
            update_check_generation: 0,
            auto_start_enabled,
            capture_delay_seconds: settings.capture_delay_seconds,
            delayed_capture_generation: None,
            delayed_capture_remaining_seconds: None,
            full_screen_copy_generation: None,
            selection_copy: None,
            clipboard_write_sequence: 0,
            clipboard_write_lease: None,
            full_screen_save_generation: None,
            full_screen_pin_generation: None,
            clipboard_pin_generation: None,
            history_reader: None,
            generic_open_generation: None,
            history_write_generation: None,
            history_write_sequence: 0,
            history_root_change_in_flight: false,
            pinned_save_in_flight: false,
            include_cursor: settings.include_cursor,
            recognition_result: None,
            recognition_retry: None,
            recognition_in_flight: false,
            recognition_generation: 0,
            ocr_recognition_cancellation: None,
            #[cfg(feature = "dev-tools")]
            recognition_failure_once: false,
            translation_service_test_in_flight: false,
            translation_service_test_generation: 0,
            ocr_support_check_in_flight: false,
            ocr_support_check_generation: 0,
            ocr_support_cancellation: None,
            overlay_more_actions: false,
            overlay_annotation_controls: false,
            annotation_tool_group: None,
            annotation_tool_group_owner: None,
            operation_generation: 0,
            overlay_windows: Vec::new(),
            pending_window_opens: 0,
            capture_teardown_pending: false,
            capture_teardown_windows: HashSet::new(),
            pinned_windows: Vec::new(),
            scroll_window: None,
            settings_window_handle: None,
            focus_handle: cx.focus_handle(),
            settings_navigation_focus: std::array::from_fn(|_| cx.focus_handle()),
            capture_shortcut: capture_shortcut_label,
            capture_shortcut_enabled,
            settings_section: SettingsSection::default(),
            settings,
            settings_path,
            status,
            performance,
            history,
            history_source: crate::history::HistorySource::Selection,
            history_expanded: false,
            history_filter: HistoryFilter::All,
            history_search: HistorySearch::default(),
            history_clear_confirmation: false,
            history_clear_scope: HistoryClearScope::default(),
            history_clear_count: 0,
            history_clear_paths: Vec::new(),
            quick_save_directory_check_in_flight: false,
            history_selected_paths: HashSet::new(),
            history_keyboard_focus: None,
            history_clear_in_flight: false,
            history_retention_target: None,
            history_deletions_in_flight: HashSet::new(),
            history_thumbnails: HashMap::new(),
            history_thumbnail_loading: HashSet::new(),
            history_thumbnail_pending: VecDeque::new(),
            history_thumbnail_failed: HashSet::new(),
            history_thumbnail_revision: 0,
            image_clipboard,
            #[cfg(windows)]
            system_services,
            _shutdown: shutdown,
            _window_closed: window_closed,
            _shortcut: shortcut,
            _tray: tray,
            #[cfg(target_os = "macos")]
            _mac_status: None,
        }
    }

    fn overlay_recording_state(&self) -> crate::OverlayInteractionRecordingState {
        let target = self.recording_control.as_ref().map(|control| {
            match control.target() {
                crate::recording::RecordingTarget::Display { .. } => "display",
                crate::recording::RecordingTarget::Window { .. } => "window",
                crate::recording::RecordingTarget::Region { .. } => "selected area",
            }
            .to_owned()
        });
        let target_bounds = self
            .recording_control
            .as_ref()
            .map(|control| match control.target() {
                crate::recording::RecordingTarget::Display { bounds }
                | crate::recording::RecordingTarget::Window { bounds, .. }
                | crate::recording::RecordingTarget::Region { bounds } => *bounds,
            });
        #[cfg(all(windows, feature = "dev-tools"))]
        let probe_pid = [
            self.recording_support_probe_cancellation.as_ref(),
            self.recording_audio_probe_cancellation.as_ref(),
        ]
        .into_iter()
        .flatten()
        .find_map(|source| source.token().acceptance_live_child_pid());
        #[cfg(not(all(windows, feature = "dev-tools")))]
        let probe_pid = None;
        crate::OverlayInteractionRecordingState {
            active: self.recording_control.is_some(),
            starting: self.recording_start_in_flight,
            stopping: self.recording_stopping,
            paused: self.recording_paused,
            support_probe: self.recording_support_check_in_flight,
            audio_probe: self.recording_audio_discovery_in_flight,
            probe_pid,
            target,
            target_bounds,
            progress_frame: self.recording_progress.frame.unwrap_or_default(),
            progress_time_us: self.recording_progress.output_time_us.unwrap_or_default(),
            status: self.status.clone(),
        }
    }

    /// Bridges the isolated input runner to observable state without bypassing product UI actions.
    ///
    /// Snapshot replies are process-local and bounded. Native recording Quit acceptance also
    /// observes and requests the production Stop/Quit handlers in one entity update.
    pub(crate) fn listen_for_overlay_interaction_commands(
        commands: async_channel::Receiver<crate::OverlayInteractionAcceptanceCommand>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                while let Ok(command) = commands.recv().await {
                    let Some(this) = this.upgrade() else {
                        break;
                    };
                    this.update(&mut cx, |this, cx| match command {
                        crate::OverlayInteractionAcceptanceCommand::Snapshot(reply) => {
                            let _ = reply.send(this.overlay_recording_state());
                        }
                        crate::OverlayInteractionAcceptanceCommand::CaptureSnapshot(reply) => {
                            let pinned_source_bounds = this.pinned_windows.last().and_then(|pin| {
                                pin.update(cx, |pin, _, _| pin.source_bounds_for_acceptance())
                                    .ok()
                            });
                            let pinned_locked_states = this
                                .pinned_windows
                                .iter()
                                .filter_map(|pin| {
                                    pin.read_with(cx, |pin, _| pin.locked_for_acceptance())
                                        .ok()
                                })
                                .collect();
                            let action_toolbar_bounds = this.overlay_windows.iter().find_map(|overlay| {
                                overlay
                                    .update(cx, |overlay, _, _| {
                                        overlay.action_toolbar_bounds_for_acceptance()
                                    })
                                    .ok()
                                    .flatten()
                            });
                            let secondary_menu_bounds = this.overlay_windows.iter().find_map(|overlay| {
                                overlay
                                    .update(cx, |overlay, _, _| {
                                        overlay.secondary_menu_bounds_for_acceptance()
                                    })
                                    .ok()
                                    .flatten()
                            });
                            let session_state = match this.session.state() {
                                crate::domain::session::CaptureSessionState::Idle => "idle",
                                crate::domain::session::CaptureSessionState::Capturing => {
                                    "capturing"
                                }
                                crate::domain::session::CaptureSessionState::Selecting => {
                                    "selecting"
                                }
                                crate::domain::session::CaptureSessionState::Exporting => {
                                    "exporting"
                                }
                                crate::domain::session::CaptureSessionState::Completed => {
                                    "completed"
                                }
                                crate::domain::session::CaptureSessionState::Cancelled => {
                                    "cancelled"
                                }
                                crate::domain::session::CaptureSessionState::Failed => "failed",
                            };
                            let annotations = this
                                .annotation_document
                                .as_ref()
                                .map(|document| {
                                    document
                                        .annotations()
                                        .iter()
                                        .map(|annotation| {
                                            let (kind, origin, start, end, content) =
                                                match &annotation.kind {
                                                    crate::domain::annotation::AnnotationKind::Watermark {
                                                        origin,
                                                        content,
                                                    } => ("watermark", Some(*origin), None, None, Some(content.clone())),
                                                    crate::domain::annotation::AnnotationKind::Text {
                                                        origin,
                                                        content,
                                                    } => ("text", Some(*origin), None, None, Some(content.clone())),
                                                    crate::domain::annotation::AnnotationKind::Line {
                                                        start,
                                                        end,
                                                    } => ("line", None, Some(*start), Some(*end), None),
                                                    crate::domain::annotation::AnnotationKind::Arrow {
                                                        start,
                                                        end,
                                                    } => ("arrow", None, Some(*start), Some(*end), None),
                                                    crate::domain::annotation::AnnotationKind::Number { center, .. } => {
                                                        ("number", Some(*center), None, None, None)
                                                    }
                                                    crate::domain::annotation::AnnotationKind::Blur { bounds } => (
                                                        "blur",
                                                        None,
                                                        Some(PhysicalPoint { x: bounds.left, y: bounds.top }),
                                                        Some(PhysicalPoint { x: bounds.right, y: bounds.bottom }),
                                                        None,
                                                    ),
                                                    crate::domain::annotation::AnnotationKind::Mosaic { bounds } => (
                                                        "mosaic",
                                                        None,
                                                        Some(PhysicalPoint { x: bounds.left, y: bounds.top }),
                                                        Some(PhysicalPoint { x: bounds.right, y: bounds.bottom }),
                                                        None,
                                                    ),
                                                    crate::domain::annotation::AnnotationKind::Highlight { bounds } => (
                                                        "highlight",
                                                        None,
                                                        Some(PhysicalPoint { x: bounds.left, y: bounds.top }),
                                                        Some(PhysicalPoint { x: bounds.right, y: bounds.bottom }),
                                                        None,
                                                    ),
                                                    crate::domain::annotation::AnnotationKind::Rectangle { bounds } => (
                                                        "rectangle",
                                                        None,
                                                        Some(PhysicalPoint { x: bounds.left, y: bounds.top }),
                                                        Some(PhysicalPoint { x: bounds.right, y: bounds.bottom }),
                                                        None,
                                                    ),
                                                    crate::domain::annotation::AnnotationKind::Ellipse { bounds } => (
                                                        "ellipse",
                                                        None,
                                                        Some(PhysicalPoint { x: bounds.left, y: bounds.top }),
                                                        Some(PhysicalPoint { x: bounds.right, y: bounds.bottom }),
                                                        None,
                                                    ),
                                                    crate::domain::annotation::AnnotationKind::Freehand { points } => (
                                                        "freehand",
                                                        None,
                                                        points.first().copied(),
                                                        points.last().copied(),
                                                        None,
                                                    ),
                                                };
                                            crate::OverlayInteractionAnnotationState {
                                                id: annotation.id.value(),
                                                kind: kind.to_owned(),
                                                origin,
                                                start,
                                                end,
                                                content,
                                            }
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            let _ = reply.send(crate::OverlayInteractionCaptureState {
                                session_state: session_state.to_owned(),
                                // Report the committed session rectangle used by Save, Pin, and
                                // Copy, never an in-flight mouse-move preview awaiting mouse-up.
                                selection: this.session.selection(),
                                inspection_target_kind: this.inspection_target.map(|target| {
                                    match target.kind {
                                        crate::platform::window_inspector::InspectionKind::Control => {
                                            "control"
                                        }
                                        crate::platform::window_inspector::InspectionKind::Window => {
                                            "window"
                                        }
                                    }
                                    .to_owned()
                                }),
                                inspection_target_bounds: this
                                    .inspection_target
                                    .map(|target| target.bounds),
                                smart_target_preference: match this.smart_target_kind {
                                    crate::platform::window_inspector::InspectionKind::Control => {
                                        "control"
                                    }
                                    crate::platform::window_inspector::InspectionKind::Window => {
                                        "window"
                                    }
                                }
                                .to_owned(),
                                annotations,
                                selection_copy_active: this.selection_copy_is_active(),
                                clipboard_write_active: this.clipboard_write_lease.is_some(),
                                recognition_in_flight: this.recognition_in_flight,
                                recognition_result_length: this
                                    .recognition_result
                                    .as_ref()
                                    .map(|result| result.text.chars().count()),
                                recognition_retry: this.recognition_retry.map(|retry| match retry {
                                    RecognitionRetry::Ocr => "ocr",
                                    RecognitionRetry::Translation => "translation",
                                }.to_owned()),
                                manual_scroll_state: manual_scroll_state_label(
                                    this.manual_scroll.state(),
                                )
                                .to_owned(),
                                manual_scroll_frame_count: this.manual_scroll.frame_count(),
                                manual_scroll_can_finish: this.manual_scroll.can_finish(),
                                manual_scroll_capture_in_flight: this
                                    .manual_scroll_capture_in_flight,
                                manual_scroll_finish_in_flight: this.manual_scroll_finish_in_flight,
                                manual_scroll_auto_capture_pending: this
                                    .manual_scroll_auto_capture
                                    .is_some(),
                                manual_scroll_selection: this.manual_scroll_selection,
                                overlay_count: this.overlay_windows.len(),
                                action_toolbar_bounds,
                                secondary_menu_bounds,
                                more_actions_visible: this.overlay_more_actions,
                                annotation_controls_visible: this.overlay_annotation_controls,
                                annotation_tool_group_visible: this.annotation_tool_group.is_some(),
                                pinned_count: this.pinned_windows.len(),
                                pinned_source_bounds,
                                pinned_locked_states,
                                capture_teardown_pending: this.capture_teardown_pending,
                                operation_generation: this.operation_generation,
                                background_tasks_idle: this.capture_background_tasks_idle(),
                                capture_preflight_ready: this.capture_preflight_ready(),
                                status: this.status.clone(),
                            });
                        }
                        crate::OverlayInteractionAcceptanceCommand::CaptureContent(reply) => {
                            let selection = this.session.selection().and_then(|selection| {
                                this.frame
                                    .as_ref()
                                    .and_then(|frame| frame.crop(selection).ok())
                            });
                            let pins = this
                                .pinned_windows
                                .iter()
                                .filter_map(|pin| {
                                    pin.update(cx, |pin, _, _| pin.frame_for_acceptance()).ok()
                                })
                                .collect();
                            let _ = reply
                                .send(crate::OverlayInteractionCaptureContent { selection, pins });
                        }
                        crate::OverlayInteractionAcceptanceCommand::OpenHistoryImage {
                            path,
                            reply,
                        } => {
                            let result = this
                                .history
                                .record_with_source(
                                    path.clone(),
                                    crate::history::HistorySource::Selection,
                                )
                                .map_err(|error| error.to_string());
                            if result.is_ok() {
                                this.open_history_image(path, cx);
                            }
                            let _ = reply.send(result);
                        }
                        crate::OverlayInteractionAcceptanceCommand::ShowCaptureSettings => {
                            this.select_settings_section(SettingsSection::Capture, cx);
                            this.show_settings_window(cx);
                        }
                        crate::OverlayInteractionAcceptanceCommand::PrepareOnePixelSelection => {
                            // One-pixel acceptance checks selection geometry, not click-to-window behavior.
                            this.hover_pixel = None;
                            this.inspection_request = None;
                            this.inspection_target = None;
                            this.pending_click_target = None;
                            this.selection_acceptance_disable_smart_target_once = true;
                        }
                        crate::OverlayInteractionAcceptanceCommand::ShowRecordingSettings => {
                            this.select_settings_section(SettingsSection::Recording, cx);
                            this.show_settings_window(cx);
                        }
                        #[cfg(feature = "dev-tools")]
                        crate::OverlayInteractionAcceptanceCommand::BeginRecordingProbe { phase, reply } => {
                            let state = this.overlay_recording_state();
                            if !phase.is_probe() || state.active || state.starting || state.stopping
                                || state.paused || state.support_probe || state.audio_probe
                            {
                                let _ = reply.send(Err("probe acceptance requires an idle Record page".into()));
                                return;
                            }
                            match phase {
                                crate::RecordingQuitPhase::Support => this.check_recording_support(cx),
                                crate::RecordingQuitPhase::Audio => this.cycle_recording_audio(cx),
                                _ => unreachable!("checked probe phase"),
                            }
                            let state = this.overlay_recording_state();
                            let started = match phase {
                                crate::RecordingQuitPhase::Support => state.support_probe,
                                crate::RecordingQuitPhase::Audio => state.audio_probe,
                                _ => false,
                            };
                            let _ = reply.send(if started {
                                Ok(())
                            } else {
                                Err(format!("production probe was not admitted: {}", state.status))
                            });
                        }
                        #[cfg(feature = "dev-tools")]
                        crate::OverlayInteractionAcceptanceCommand::QuitRecording { phase, reply } => {
                            // For the short stopping state, issue the production
                            // Stop and Quit in one entity update. Observe the
                            // actual state before invoking the common coordinator.
                            if phase == crate::RecordingQuitPhase::Stopping {
                                if !crate::RecordingQuitPhase::Active.matches(&this.overlay_recording_state()) {
                                    let _ = reply.send(Err("recording was not active before Stop".into()));
                                    return;
                                }
                                this.toggle_display_recording(cx);
                            }
                            let state = this.overlay_recording_state();
                            if !phase.matches(&state) {
                                let _ = reply.send(Err(format!("Quit phase {} not observed: {state:?}", phase.label())));
                                return;
                            }
                            if phase != crate::RecordingQuitPhase::Starting
                                && !phase.is_probe()
                                && !this.recording_control.as_ref().is_some_and(|control| control.is_running_for_acceptance())
                            {
                                let _ = reply.send(Err("recording worker had already completed before Quit".into()));
                                return;
                            }
                            // The snapshot belongs to this exact entity update;
                            // the worker cannot substitute a later idle state.
                            let _ = reply.send(Ok(state));
                            this.request_recording_quit(cx);
                        }
                    });
                }
            }
        })
        .detach();
    }

    /// Bridges real settings navigation input to a bounded state snapshot for the native probe.
    ///
    /// The probe can only observe the selected page and persisted appearance choices; all page
    /// transitions still pass through the same focusable controls and production handlers used by
    /// the settings window.
    pub(crate) fn listen_for_settings_interaction_commands(
        commands: async_channel::Receiver<crate::SettingsInteractionAcceptanceCommand>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                while let Ok(command) = commands.recv().await {
                    let Some(this) = this.upgrade() else {
                        break;
                    };
                    this.update(&mut cx, |this, cx| match command {
                        crate::SettingsInteractionAcceptanceCommand::Snapshot(reply) => {
                            let section = match this.settings_section {
                                SettingsSection::Capture => "capture",
                                SettingsSection::Files => "library",
                                SettingsSection::Recording => "record",
                                SettingsSection::System => "app",
                            };
                            let recording_target = this.recording_control.as_ref().map(|control| {
                                match control.target() {
                                    crate::recording::RecordingTarget::Display { .. } => "display",
                                    crate::recording::RecordingTarget::Window { .. } => "window",
                                    crate::recording::RecordingTarget::Region { .. } => {
                                        "selected area"
                                    }
                                }
                                .to_owned()
                            });
                            #[cfg(windows)]
                            let pinned_appearances = this.pin_appearance_states_for_acceptance(cx);
                            #[cfg(not(windows))]
                            let pinned_appearances = Vec::new();
                            let history_search_query = this.history_search_query().to_owned();
                            let history_search_normalized =
                                history_search_query.trim().to_lowercase();
                            let history_filtered_entry_count = this
                                .history
                                .entries()
                                .iter()
                                .filter(|entry| {
                                    history_entry_matches(
                                        entry,
                                        this.history_filter,
                                        &history_search_normalized,
                                        this.settings.locale,
                                    )
                                })
                                .count();
                            let _ = reply.send(crate::SettingsInteractionState {
                                section: section.to_owned(),
                                locale: this.settings.locale.label().to_owned(),
                                theme: this.settings.theme_mode.label().to_owned(),
                                history_entry_count: this.history.entries().len(),
                                history_filtered_entry_count,
                                history_selected_count: this.history_selected_paths.len(),
                                history_filter: this.history_filter.label().to_ascii_lowercase(),
                                history_search_query,
                                history_search_active: this.history_search_is_active(),
                                history_limit: this.settings.history_limit,
                                history_retention_target: this.history_retention_target,
                                history_clear_confirmation: this.history_clear_confirmation,
                                history_clear_scope: match this.history_clear_scope {
                                    HistoryClearScope::All => "all",
                                    HistoryClearScope::Filtered => "filtered",
                                    HistoryClearScope::Selected => "selected",
                                    HistoryClearScope::Single => "single",
                                }
                                .to_owned(),
                                capture_session_state: format!("{:?}", this.session.state()),
                                capture_selection_bounds: this.session.selection().map(|bounds| {
                                    (bounds.left, bounds.top, bounds.right, bounds.bottom)
                                }),
                                overlay_window_count: this.overlay_windows.len(),
                                pinned_window_count: this.pinned_windows.len(),
                                pinned_appearances,
                                update_check_in_flight: this.update_check_in_flight,
                                recording_start_in_flight: this.recording_start_in_flight,
                                recording_support_check_in_flight: this
                                    .recording_support_check_in_flight,
                                recording_active: this.recording_control.is_some()
                                    && !this.recording_stopping,
                                recording_paused: this.recording_paused,
                                recording_stopping: this.recording_stopping,
                                recording_target,
                                recording_progress_frames: this
                                    .recording_progress
                                    .frame
                                    .unwrap_or_default(),
                                recording_gain: workflow::recording_audio_gain_view(
                                    this.settings.locale,
                                    &this.recording_audio,
                                    &this.settings,
                                ),
                                recording_gain_values: [
                                    this.settings.recording_microphone_gain_db,
                                    this.settings.recording_system_audio_gain_db,
                                ],
                                recording_gain_targets: {
                                    #[cfg(feature = "dev-tools")]
                                    {
                                        view::recording_gain_acceptance_targets()
                                    }
                                    #[cfg(not(feature = "dev-tools"))]
                                    {
                                        None
                                    }
                                },
                                recording_audio_label: workflow::recording_audio_selection_label(
                                    this.settings.locale,
                                    &this.recording_audio,
                                ),
                                recording_audio_kind: match &this.recording_audio {
                                    RecordingAudioSelection::Automatic => "automatic",
                                    RecordingAudioSelection::Disabled => "disabled",
                                    RecordingAudioSelection::Source(
                                        crate::recording::AudioSource::Microphone { .. },
                                    ) => "microphone",
                                    RecordingAudioSelection::Source(
                                        crate::recording::AudioSource::SystemAudio { .. },
                                    ) => "system",
                                },
                                recording_audio_explicit_device: match &this.recording_audio {
                                    RecordingAudioSelection::Source(
                                        crate::recording::AudioSource::Microphone { device }
                                        | crate::recording::AudioSource::SystemAudio { device },
                                    ) => Some(device.clone()),
                                    _ => None,
                                },
                                recording_audio_discovery_in_flight: this
                                    .recording_audio_discovery_in_flight,
                                recording_audio_target: {
                                    #[cfg(feature = "dev-tools")]
                                    {
                                        view::recording_audio_acceptance_target()
                                    }
                                    #[cfg(not(feature = "dev-tools"))]
                                    {
                                        None
                                    }
                                },
                                export_format: this.export_format_label().to_owned(),
                                status: this.status.clone(),
                            });
                        }
                        crate::SettingsInteractionAcceptanceCommand::Quit(reply) => {
                            let _ = reply.send(());
                            this.request_recording_quit(cx);
                        }
                    });
                }
            }
        })
        .detach();
    }

    /// Bridges no-input Library resource probes to the real thumbnail queue without exposing
    /// mutable production state. Every reply is a bounded snapshot taken on the GPUI thread.
    pub(crate) fn listen_for_history_resource_commands(
        commands: async_channel::Receiver<crate::HistoryResourceAcceptanceCommand>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                while let Ok(command) = commands.recv().await {
                    let Some(this) = this.upgrade() else {
                        break;
                    };
                    this.update(&mut cx, |this, cx| match command {
                        crate::HistoryResourceAcceptanceCommand::Snapshot(reply) => {
                            let _ = reply.send(this.history_resource_acceptance_state());
                        }
                        crate::HistoryResourceAcceptanceCommand::SetExpanded {
                            expanded,
                            reply,
                        } => {
                            this.history_expanded = expanded;
                            cx.notify();
                            let _ = reply.send(this.history_resource_acceptance_state());
                        }
                        crate::HistoryResourceAcceptanceCommand::ResetThumbnailCache(reply) => {
                            let state = this.reset_history_thumbnail_cache_for_acceptance(cx);
                            let _ = reply.send(state);
                        }
                        crate::HistoryResourceAcceptanceCommand::RetryThumbnail { path, reply } => {
                            this.retry_history_thumbnail(path, cx);
                            let _ = reply.send(this.history_resource_acceptance_state());
                        }
                        crate::HistoryResourceAcceptanceCommand::ReplaceHistory {
                            history,
                            reply,
                        } => {
                            let result = this.replace_history_for_acceptance(history, cx);
                            let _ = reply.send(result);
                        }
                        crate::HistoryResourceAcceptanceCommand::RemoveHistory { path, reply } => {
                            let result = this.remove_history_for_acceptance(path, cx);
                            let _ = reply.send(result);
                        }
                        crate::HistoryResourceAcceptanceCommand::ClearHistory { paths, reply } => {
                            let result = this.clear_history_for_acceptance(paths, cx);
                            let _ = reply.send(result);
                        }
                        crate::HistoryResourceAcceptanceCommand::CloseWindow(reply) => {
                            this.hide_settings_window();
                            let _ = reply.send(this.history_resource_acceptance_state());
                        }
                        crate::HistoryResourceAcceptanceCommand::ReopenWindow(reply) => {
                            this.show_settings_window(cx);
                            let _ = reply.send(this.history_resource_acceptance_state());
                        }
                        crate::HistoryResourceAcceptanceCommand::Quit(reply) => {
                            let _ = reply.send(());
                            this.request_recording_quit(cx);
                        }
                    });
                }
            }
        })
        .detach();
    }

    /// Reports the visible history count and thumbnail queue ownership for resource evidence.
    fn history_resource_acceptance_state(&self) -> crate::HistoryResourceAcceptanceState {
        let filtered_entries = self
            .history
            .entries()
            .iter()
            .filter(|entry| {
                history_entry_matches(
                    entry,
                    self.history_filter,
                    self.history_search_query(),
                    self.settings.locale,
                )
            })
            .count();
        crate::HistoryResourceAcceptanceState {
            total_entries: self.history.entries().len(),
            visible_entries: if self.history_expanded {
                filtered_entries
            } else {
                filtered_entries.min(5)
            },
            expanded: self.history_expanded,
            thumbnails_cached: self.history_thumbnails.len(),
            thumbnails_loading: self.history_thumbnail_loading.len(),
            thumbnails_pending: self.history_thumbnail_pending.len(),
            thumbnails_failed: self.history_thumbnail_failed.len(),
            history_mutation_in_flight: self.history_mutation_pending(),
            history_file_read_in_flight: self.history_file_read_in_flight(),
        }
    }

    /// Starts the production single-entry deletion workflow and returns its initial busy state.
    /// The acceptance runner polls later snapshots for the asynchronous completion.
    fn remove_history_for_acceptance(
        &mut self,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Result<crate::HistoryResourceAcceptanceState, String> {
        if !self.history_mutation_can_start() {
            return Err("history workflow is busy".to_owned());
        }
        if !self
            .history
            .entries()
            .iter()
            .any(|entry| entry.path == path)
        {
            return Err("history entry is not managed by the active history root".to_owned());
        }
        self.remove_history_image(path.clone(), cx);
        if !self.history_deletions_in_flight.contains(&path) {
            return Err("history deletion could not be started".to_owned());
        }
        Ok(self.history_resource_acceptance_state())
    }

    /// Starts the production batch-clear workflow from an explicit deletion snapshot.
    /// Validation keeps the acceptance-only command from widening its destructive scope.
    fn clear_history_for_acceptance(
        &mut self,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Result<crate::HistoryResourceAcceptanceState, String> {
        if paths.is_empty() {
            return Err("history deletion snapshot is empty".to_owned());
        }
        if !self.history_mutation_can_start() {
            return Err("history workflow is busy".to_owned());
        }
        let unique_paths = paths.iter().cloned().collect::<HashSet<_>>();
        if unique_paths.len() != paths.len()
            || paths.iter().any(|path| {
                !self
                    .history
                    .entries()
                    .iter()
                    .any(|entry| entry.path == *path)
            })
        {
            return Err(
                "history deletion snapshot is not retained by the active history root".to_owned(),
            );
        }
        self.history_clear_scope = HistoryClearScope::Selected;
        self.history_clear_count = paths.len();
        self.history_clear_paths = paths;
        self.history_clear_confirmation = true;
        self.clear_history(cx);
        if !self.history_clear_in_flight {
            return Err("history batch deletion could not be started".to_owned());
        }
        Ok(self.history_resource_acceptance_state())
    }

    /// Clears all preview state for a deterministic fault-injection run, but only while the
    /// production history workflow is idle so no background completion can be stranded.
    fn reset_history_thumbnail_cache_for_acceptance(
        &mut self,
        cx: &mut Context<Self>,
    ) -> crate::HistoryResourceAcceptanceState {
        if self.session.state() != CaptureSessionState::Idle
            || self.history_file_read_in_flight()
            || self.history_mutation_pending()
        {
            log::warn!(
                target: "flash_shot::history",
                "history_acceptance_reset_rejected reason=history_busy"
            );
            return self.history_resource_acceptance_state();
        }
        self.invalidate_history_thumbnails();
        self.history_thumbnails.clear();
        self.history_thumbnail_failed.clear();
        cx.notify();
        self.history_resource_acceptance_state()
    }

    /// Swaps the isolated history root only after all readers and mutations have released their
    /// leases, then invalidates previews so the next render belongs to the new directory.
    fn replace_history_for_acceptance(
        &mut self,
        history: crate::history::ScreenshotHistory,
        cx: &mut Context<Self>,
    ) -> Result<crate::HistoryResourceAcceptanceState, String> {
        if self.session.state() != CaptureSessionState::Idle
            || self.history_file_read_in_flight()
            || self.history_mutation_pending()
        {
            return Err("history workflow is busy".to_owned());
        }
        self.invalidate_history_thumbnails();
        self.history = history;
        self.history_thumbnails.clear();
        self.history_thumbnail_failed.clear();
        self.history_thumbnail_pending.clear();
        self.history_expanded = true;
        self.synchronize_history_preview_cache();
        cx.notify();
        Ok(self.history_resource_acceptance_state())
    }

    fn listen_for_shortcut(events: async_channel::Receiver<ShortcutEvent>, cx: &mut Context<Self>) {
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                while let Ok(event) = events.recv().await {
                    if let Some(this) = this.upgrade() {
                        this.update(&mut cx, |this, cx| match event {
                            ShortcutEvent::CaptureRequested => this.start_capture(cx),
                            ShortcutEvent::FullScreenRequested => {
                                this.start_full_screen_capture(cx)
                            }
                            ShortcutEvent::FocusedWindowRequested => {
                                this.start_focused_window_capture(cx)
                            }
                        });
                    } else {
                        break;
                    }
                }
            }
        })
        .detach();
    }

    fn listen_for_tray(events: async_channel::Receiver<TrayEvent>, cx: &mut Context<Self>) {
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                while let Ok(event) = events.recv().await {
                    let Some(this) = this.upgrade() else {
                        break;
                    };
                    match event {
                        TrayEvent::CaptureRequested => {
                            this.update(&mut cx, |this, cx| this.start_capture(cx));
                        }
                        TrayEvent::FullScreenCaptureRequested => {
                            this.update(&mut cx, |this, cx| this.start_full_screen_capture(cx));
                        }
                        TrayEvent::FocusedWindowCaptureRequested => {
                            this.update(&mut cx, |this, cx| this.start_focused_window_capture(cx));
                        }
                        TrayEvent::FullScreenCopyRequested => {
                            this.update(&mut cx, |this, cx| this.copy_full_screen(cx));
                        }
                        TrayEvent::FullScreenSaveRequested => {
                            this.update(&mut cx, |this, cx| this.quick_save_full_screen(cx));
                        }
                        TrayEvent::FullScreenPinRequested => {
                            this.update(&mut cx, |this, cx| this.pin_full_screen(cx));
                        }
                        TrayEvent::PinClipboardImageRequested => {
                            this.update(&mut cx, |this, cx| this.pin_clipboard_image(cx));
                        }
                        TrayEvent::DelayedCaptureRequested(seconds) => {
                            this.update(&mut cx, |this, cx| {
                                this.start_delayed_capture(seconds, cx)
                            });
                        }
                        TrayEvent::ToggleDisplayRecordingRequested => {
                            this.update(&mut cx, |this, cx| this.toggle_display_recording(cx));
                        }
                        TrayEvent::ToggleRecordingPauseRequested => {
                            this.update(&mut cx, |this, cx| this.toggle_recording_pause(cx));
                        }
                        TrayEvent::ToggleAutoStartRequested => {
                            this.update(&mut cx, |this, cx| this.toggle_auto_start(cx));
                        }
                        TrayEvent::ToggleCaptureCursorRequested => {
                            this.update(&mut cx, |this, cx| this.toggle_capture_cursor(cx));
                        }
                        TrayEvent::ToggleCaptureShortcutRequested => {
                            this.update(&mut cx, |this, cx| this.toggle_capture_shortcut(cx));
                        }
                        TrayEvent::OpenHistoryDirectoryRequested => {
                            this.update(&mut cx, |this, cx| this.open_history_directory(cx));
                        }
                        TrayEvent::OpenImageRequested => {
                            this.update(&mut cx, |this, cx| this.open_image(cx));
                        }
                        TrayEvent::OpenProjectRequested => {
                            this.update(&mut cx, |this, cx| this.open_editable_project(cx));
                        }
                        TrayEvent::HistoryRequested => {
                            this.update(&mut cx, |this, cx| this.show_history_window(cx));
                        }
                        TrayEvent::SettingsRequested => {
                            this.update(&mut cx, |this, cx| this.show_settings_window(cx));
                        }
                        TrayEvent::CheckUpdatesRequested => {
                            this.update(&mut cx, |this, cx| this.check_for_updates(cx));
                        }
                        TrayEvent::QuitRequested => {
                            this.update(&mut cx, |this, cx| this.request_recording_quit(cx));
                        }
                    }
                }
            }
        })
        .detach();
    }
}

/// Converts persisted optional action keys into one atomic native registration request.
fn register_global_shortcuts(
    capture: CaptureShortcut,
    settings: &UserSettings,
) -> std::io::Result<(
    GlobalShortcutService,
    async_channel::Receiver<ShortcutEvent>,
)> {
    let mut bindings = vec![ShortcutBinding {
        action: ShortcutAction::Capture,
        shortcut: capture,
    }];
    for (action, configured) in [
        (
            ShortcutAction::FullScreen,
            settings.full_screen_shortcut.as_deref(),
        ),
        (
            ShortcutAction::FocusedWindow,
            settings.focused_window_shortcut.as_deref(),
        ),
    ] {
        if let Some(configured) = configured {
            let shortcut = configured.parse().map_err(std::io::Error::other)?;
            bindings.push(ShortcutBinding { action, shortcut });
        }
    }
    GlobalShortcutService::register(&bindings)
}

impl EntityInputHandler for FlashShotApp {
    fn text_for_range(
        &mut self,
        range_utf16: std::ops::Range<usize>,
        actual_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let content = self
            .text_edit
            .as_ref()
            .map(|edit| edit.content.as_str())
            .or_else(|| {
                self.history_search
                    .active
                    .then_some(self.history_search.content.as_str())
            })?;
        let range = utf16_range_to_byte_range(content, &range_utf16);
        *actual_range = Some(byte_range_to_utf16_range(content, &range));
        Some(content[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let (content, selected_range) = if let Some(edit) = self.text_edit.as_ref() {
            (&edit.content, &edit.selected_range)
        } else if self.history_search.active {
            (
                &self.history_search.content,
                &self.history_search.selected_range,
            )
        } else {
            return None;
        };
        Some(UTF16Selection {
            range: byte_range_to_utf16_range(content, selected_range),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        let (content, marked_range) = if let Some(edit) = self.text_edit.as_ref() {
            (&edit.content, edit.marked_range.as_ref())
        } else if self.history_search.active {
            (
                &self.history_search.content,
                self.history_search.marked_range.as_ref(),
            )
        } else {
            return None;
        };
        marked_range
            .as_ref()
            .map(|range| byte_range_to_utf16_range(content, range))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.unmark_text_edit(cx) {
            self.unmark_history_search(cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.replace_text_edit(range_utf16.clone(), text, None, cx) {
            self.replace_history_search(range_utf16, text, None, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<std::ops::Range<usize>>,
        text: &str,
        selected_range_utf16: Option<std::ops::Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.replace_text_edit(range_utf16.clone(), text, selected_range_utf16.clone(), cx) {
            self.replace_history_search(range_utf16, text, selected_range_utf16, cx);
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        (self.text_edit.is_some() || self.history_search.active).then_some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.text_edit
            .as_ref()
            .map(|edit| edit.content.as_str())
            .or_else(|| {
                self.history_search
                    .active
                    .then_some(self.history_search.content.as_str())
            })
            .map(|content| content.chars().map(char::len_utf16).sum::<usize>())
    }

    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        self.text_edit.is_some() || self.history_search.active
    }
}

fn byte_range_to_utf16_range(text: &str, range: &std::ops::Range<usize>) -> std::ops::Range<usize> {
    let utf16_offset = |offset| text[..offset].chars().map(char::len_utf16).sum();
    utf16_offset(range.start)..utf16_offset(range.end)
}

fn utf16_range_to_byte_range(text: &str, range: &std::ops::Range<usize>) -> std::ops::Range<usize> {
    let byte_offset = |target| {
        let mut units = 0;
        let mut bytes = 0;
        for character in text.chars() {
            if units >= target {
                break;
            }
            units += character.len_utf16();
            bytes += character.len_utf8();
        }
        bytes
    };
    byte_offset(range.start)..byte_offset(range.end)
}

/// Converts the internal manual-scroll lifecycle into a stable acceptance-facing label.
fn manual_scroll_state_label(state: crate::scroll::ManualScrollState) -> &'static str {
    match state {
        crate::scroll::ManualScrollState::Idle => "idle",
        crate::scroll::ManualScrollState::Collecting => "collecting",
        crate::scroll::ManualScrollState::Finishing => "finishing",
        crate::scroll::ManualScrollState::Completed => "completed",
        crate::scroll::ManualScrollState::Cancelled => "cancelled",
        crate::scroll::ManualScrollState::Failed => "failed",
    }
}

impl Focusable for FlashShotApp {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HistoryFilter, byte_range_to_utf16_range, history_entry_matches, manual_scroll_state_label,
        selected_history_paths, utf16_range_to_byte_range,
    };
    use crate::history::{HistoryEntry, HistorySource};
    use crate::i18n::Locale;
    use crate::scroll::ManualScrollState;
    use std::{
        collections::{HashSet, VecDeque},
        path::PathBuf,
    };

    #[test]
    fn utf16_ranges_round_trip_for_mixed_language_and_surrogate_pair_text() {
        let text = "Hello, 中文 👋";
        let chinese_start = text.find('中').unwrap();
        let emoji_start = text.find('👋').unwrap();
        let range = chinese_start..emoji_start;

        let utf16 = byte_range_to_utf16_range(text, &range);
        assert_eq!(&text[utf16_range_to_byte_range(text, &utf16)], "中文 ");

        let emoji_utf16 = byte_range_to_utf16_range(text, &(emoji_start..text.len()));
        assert_eq!(emoji_utf16.end - emoji_utf16.start, 2);
        assert_eq!(
            utf16_range_to_byte_range(text, &emoji_utf16),
            emoji_start..text.len()
        );
    }

    #[test]
    fn selected_history_paths_keep_only_current_matches_in_history_order() {
        let first = PathBuf::from("F:/captures/invoice.png");
        let second = PathBuf::from("F:/captures/pinned.png");
        let stale = PathBuf::from("F:/captures/removed.png");
        let entries = VecDeque::from([
            HistoryEntry {
                path: first.clone(),
                created_at_ms: 3,
                source: HistorySource::Selection,
            },
            HistoryEntry {
                path: second,
                created_at_ms: 2,
                source: HistorySource::Pinned,
            },
        ]);
        let selected = HashSet::from([first.clone(), stale]);

        assert_eq!(
            selected_history_paths(
                &entries,
                &selected,
                HistoryFilter::All,
                "invoice",
                Locale::English,
            ),
            vec![first]
        );
    }

    #[test]
    fn scrolling_history_filter_matches_only_scrolling_captures() {
        let entry = HistoryEntry {
            path: PathBuf::from("F:/captures/long-page.png"),
            created_at_ms: 1,
            source: HistorySource::Scrolling,
        };

        assert!(history_entry_matches(
            &entry,
            HistoryFilter::Scrolling,
            "",
            Locale::English,
        ));
        assert!(!history_entry_matches(
            &entry,
            HistoryFilter::Selection,
            "",
            Locale::English,
        ));
        assert_eq!(
            HistorySource::Scrolling.stable_label(),
            "Scrolling screenshot"
        );
        assert_eq!(
            HistorySource::Pinned.localized_label(Locale::English),
            "Pinned image"
        );
        assert_eq!(
            HistorySource::Pinned.localized_label(Locale::SimplifiedChinese),
            "贴图"
        );
    }

    #[test]
    fn manual_scroll_state_labels_are_stable_for_acceptance_reports() {
        assert_eq!(manual_scroll_state_label(ManualScrollState::Idle), "idle");
        assert_eq!(
            manual_scroll_state_label(ManualScrollState::Collecting),
            "collecting"
        );
        assert_eq!(
            manual_scroll_state_label(ManualScrollState::Completed),
            "completed"
        );
        assert_eq!(
            manual_scroll_state_label(ManualScrollState::Cancelled),
            "cancelled"
        );
        assert_eq!(
            manual_scroll_state_label(ManualScrollState::Failed),
            "failed"
        );
    }
}
