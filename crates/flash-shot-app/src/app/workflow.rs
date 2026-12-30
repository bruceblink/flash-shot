//! Capture, selection, and clipboard workflow orchestration.

mod annotation;
mod capture;
mod exporting;
mod file_io;
mod images;
#[cfg(target_os = "macos")]
mod macos_window_capture;
mod pinning;
mod recognition;
mod recording;
mod scrolling;
mod settings;
mod support;
mod windowing;

pub(super) use super::capture_core::{
    prepare_selection_frame, prepare_selection_frame_cancellable,
};
use file_io::*;
pub(in crate::app) use images::retain_history_thumbnail_pending;
pub(super) use settings::shortcut_option_label;
pub(super) use support::*;
use windowing::*;

#[cfg(test)]
pub(in crate::app::workflow) use capture::{
    capture_session_can_restart, capture_start_conflict_status,
};
#[cfg(test)]
pub(super) use recognition::recognition_start_conflict_status;
pub(super) use recording::{
    format_recording_audio_gain, recording_audio_gain_view, recording_audio_selection_label,
    recording_directory_for_display, recording_display_selection_label,
};
#[cfg(test)]
use recording::{
    format_recording_progress, format_recording_stopping, next_recording_audio_selection,
    next_recording_display_selection, recording_directory_candidates,
    recording_discovery_conflict_status, recording_discovery_result_is_applicable,
    recording_output_path_from_candidates, recording_start_cancellation_generation,
    recording_start_conflict_status, recording_start_failure_status,
    recording_start_result_is_applicable, recording_support_check_conflict_status,
    recording_support_status, recording_target_label,
};
#[cfg(test)]
pub(super) use settings::update_check_status;

use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use gpui::{
    AppContext, AsyncApp, Bounds, Context, DisplayId, Focusable, KeyDownEvent, Keystroke,
    PathPromptOptions, Pixels, RenderImage, WeakEntity, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, point, px, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::{
    ClipboardWriteLease, FlashShotApp, HistoryFilter, HistoryReaderKind, HistoryReaderLease,
    RecognitionResult, RecognitionRetry, RecordingAudioSelection, RecordingDisplaySelection,
    SelectionCopyCancelRequest, SelectionCopyCancellation, SelectionCopyLease, SettingsSection,
    overlay::CaptureOverlay,
    pinned::PinnedImage,
    render_image::{history_thumbnail_frame, render_image_from_capture},
    scroll_control::ManualScrollControl,
};
use crate::{
    domain::{
        annotation::{
            Annotation, AnnotationCommand, AnnotationDocument, AnnotationId, AnnotationKind,
            AnnotationTool,
        },
        geometry::{PhysicalPoint, PhysicalRect},
        session::CaptureSessionState,
    },
    performance::CapturePipelineSample,
    platform::{
        autostart::{AutoStartService, AutoStartState, SystemAutoStart},
        capture::{
            CaptureBackend, CaptureFrame, CaptureOptions, DisplayCapture, SystemCaptureBackend,
            capture_displays_with_options, compose_virtual_desktop,
        },
        clipboard::{ClipboardService, SystemClipboard},
        directory,
        display::{DisplayProvider, SystemDisplayProvider},
        window_inspector::{
            InspectionKind, InspectionTarget, SystemWindowInspector, WindowInspector,
        },
        window_visibility,
    },
    recording::{
        AudioSource, RecordingAudioConfig, RecordingEvent, RecordingProgress, RecordingRequest,
        RecordingTarget, discover_audio_sources_cancellable, discover_cancellable,
    },
    settings::UserSettings,
    update::{UpdateAvailability, UpdateConfig},
};

impl FlashShotApp {
    /// Persists one of the supported delayed-capture choices selected in settings.
    pub(super) fn set_capture_delay(&mut self, delay_seconds: u8, cx: &mut Context<Self>) {
        let next_delay = UserSettings::normalize_capture_delay(delay_seconds);
        if next_delay != delay_seconds || self.capture_delay_seconds == next_delay {
            return;
        }
        let previous_delay = self.capture_delay_seconds;
        self.capture_delay_seconds = next_delay;
        self.settings.capture_delay_seconds = next_delay;
        if let Err(error) = self.settings.save(&self.settings_path) {
            self.capture_delay_seconds = previous_delay;
            self.settings.capture_delay_seconds = previous_delay;
            let error_detail = error.to_string();
            self.status = self.settings.locale.format_template(
                crate::i18n::UiText::CaptureDelaySaveFailed,
                &[("error", &error_detail)],
            );
            cx.notify();
            return;
        }
        let seconds = self.capture_delay_seconds.to_string();
        self.status = if self.capture_delay_seconds == 0 {
            self.settings
                .locale
                .text(crate::i18n::UiText::CaptureDelayDisabled)
                .to_owned()
        } else {
            self.settings.locale.format_template(
                crate::i18n::UiText::CaptureDelaySet,
                &[("seconds", &seconds)],
            )
        };
        cx.notify();
    }

    pub(super) fn toggle_capture_cursor(&mut self, cx: &mut Context<Self>) {
        let previous_value = self.include_cursor;
        self.include_cursor = !previous_value;
        self.settings.include_cursor = self.include_cursor;
        if let Err(error) = self.settings.save(&self.settings_path) {
            self.include_cursor = previous_value;
            self.settings.include_cursor = previous_value;
            let error_detail = error.to_string();
            self.status = self.settings.locale.format_template(
                crate::i18n::UiText::CaptureCursorSaveFailed,
                &[("error", &error_detail)],
            );
            cx.notify();
            return;
        }
        self.set_tray_capture_cursor_enabled(self.include_cursor);
        self.status = if self.include_cursor {
            self.settings
                .locale
                .text(crate::i18n::UiText::CaptureCursorIncluded)
                .to_owned()
        } else {
            self.settings
                .locale
                .text(crate::i18n::UiText::CaptureCursorOmitted)
                .to_owned()
        };
        cx.notify();
    }

    pub(super) fn cycle_history_limit(&mut self, cx: &mut Context<Self>) {
        if !self.history_mutation_can_start() {
            return;
        }
        let next_limit = next_history_limit(self.settings.history_limit);
        self.history_retention_target = Some(next_limit);
        self.invalidate_history_thumbnails();
        let count = next_limit.to_string();
        self.status = self.settings.locale.format_template(
            crate::i18n::UiText::HistoryRetentionUpdating,
            &[("count", &count)],
        );
        cx.notify();
        self.continue_history_retention(cx);
    }

    fn continue_history_retention(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.history_retention_target else {
            return;
        };
        let candidates = self.history.retention_candidates(usize::from(target));
        if candidates.is_empty() {
            self.finish_history_retention(cx);
            return;
        }
        let snapshot = self.history.clone();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let deletion = cx
                    .background_executor()
                    .spawn(async move { snapshot.delete_managed_paths(candidates) })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_history_retention_deletion(deletion, cx)
                    });
                }
            }
        })
        .detach();
    }

    fn finish_history_retention_deletion(
        &mut self,
        deletion: crate::history::HistoryFileDeletion,
        cx: &mut Context<Self>,
    ) {
        if self.history_retention_target.is_none() {
            return;
        }
        for (path, error) in &deletion.failures {
            log::warn!(target: "flash_shot::history", "history_retention_delete_failed path={} error={error}", path.display());
        }
        if let Err(error) = self.history.forget_deleted(&deletion.deleted) {
            self.history_retention_target = None;
            let error_detail = error.to_string();
            self.status = self.settings.locale.format_template(
                crate::i18n::UiText::HistoryFilesRemovedIndexFailed,
                &[("error", &error_detail)],
            );
            cx.notify();
            return;
        }
        self.synchronize_history_preview_cache();
        if !deletion.failures.is_empty() {
            let failure_count = deletion.failures.len();
            self.history_retention_target = None;
            let count = failure_count.to_string();
            self.status = self.settings.locale.format_template(
                crate::i18n::UiText::HistoryRetentionDeleteFailed,
                &[("count", &count)],
            );
            cx.notify();
            return;
        }
        self.continue_history_retention(cx);
    }

    fn finish_history_retention(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.history_retention_target.take() else {
            return;
        };
        if let Err(error) = self.history.set_limit_after_prune(usize::from(target)) {
            let error_detail = error.to_string();
            self.status = self.settings.locale.format_template(
                crate::i18n::UiText::HistoryRetentionUpdateFailed,
                &[("error", &error_detail)],
            );
            cx.notify();
            return;
        }
        self.settings.history_limit = target;
        let count = target.to_string();
        self.status = match self.settings.save(&self.settings_path) {
            Ok(()) => self.settings.locale.format_template(
                crate::i18n::UiText::HistoryRetentionUpdated,
                &[("count", &count)],
            ),
            Err(error) => {
                let error_detail = error.to_string();
                self.settings.locale.format_template(
                    crate::i18n::UiText::HistoryRetentionSaveFailed,
                    &[("count", &count), ("error", &error_detail)],
                )
            }
        };
        cx.notify();
    }

    pub(super) fn copy_recognition_result(&mut self, cx: &mut Context<Self>) {
        let Some(result) = self.recognition_result.as_ref() else {
            return;
        };
        let title = result.title.clone();
        let text = result.text.clone();
        let Some(write_id) =
            self.try_begin_clipboard_write(crate::i18n::UiText::ClipboardActionRecognizedText, cx)
        else {
            return;
        };
        let locale = self.settings.locale;
        self.status = match SystemClipboard.copy_text(&text) {
            Ok(()) => locale.format_template(
                crate::i18n::UiText::RecognitionResultCopied,
                &[("title", &title)],
            ),
            Err(error) => locale.format_template(
                crate::i18n::UiText::RecognitionResultCopyFailed,
                &[("title", &title), ("error", &error.to_string())],
            ),
        };
        self.finish_clipboard_write(write_id);
        cx.notify();
    }

    /// Copies the current physical-pixel sample without changing the capture or annotation state.
    pub(super) fn copy_hover_color(&mut self, cx: &mut Context<Self>) {
        let locale = self.settings.locale;
        let format = ColorFormat::from_setting(self.settings.color_format);
        let Some(color) = hovered_color(self.frame.as_ref(), self.hover_pixel, format) else {
            self.status = locale
                .text(crate::i18n::UiText::ColorCopyAreaRequired)
                .to_owned();
            cx.notify();
            return;
        };
        let Some(write_id) =
            self.try_begin_clipboard_write(crate::i18n::UiText::ClipboardActionColor, cx)
        else {
            return;
        };
        self.status = match SystemClipboard.copy_text(&color) {
            Ok(()) => locale.format_template(
                crate::i18n::UiText::ColorCopiedToClipboard,
                &[("color", &color)],
            ),
            Err(error) => {
                let error_detail = error.to_string();
                locale.format_template(
                    crate::i18n::UiText::ColorCopyFailed,
                    &[("color", &color), ("error", &error_detail)],
                )
            }
        };
        self.finish_clipboard_write(write_id);
        cx.notify();
    }

    /// Cycles the saved output syntax used by the overlay's pixel color copy action.
    pub(super) fn cycle_color_format(&mut self, cx: &mut Context<Self>) {
        let previous = self.settings.color_format;
        let next = ColorFormat::from_setting(previous).next();
        self.settings.color_format = next.setting_value();
        if let Err(error) = self.settings.save(&self.settings_path) {
            self.settings.color_format = previous;
            let error_detail = error.to_string();
            self.status = self.settings.locale.format_template(
                crate::i18n::UiText::ColorCopyFormatSaveFailed,
                &[("error", &error_detail)],
            );
            cx.notify();
            return;
        }
        self.status = self.settings.locale.format_template(
            crate::i18n::UiText::ColorCopyFormatChanged,
            &[("format", next.label())],
        );
        cx.notify();
    }

    pub(super) fn color_format_label(&self) -> &'static str {
        ColorFormat::from_setting(self.settings.color_format).label()
    }

    /// Cycles the suggested extension for interactive screenshot exports and persists it locally.
    pub(super) fn cycle_export_format(&mut self, cx: &mut Context<Self>) {
        let previous = self.settings.export_format;
        let next = UserSettings::next_export_format(previous);
        self.settings.export_format = next;
        if let Err(error) = self.settings.save(&self.settings_path) {
            self.settings.export_format = previous;
            let error_detail = error.to_string();
            self.status = self.settings.locale.format_template(
                crate::i18n::UiText::ExportFormatSaveFailed,
                &[("error", &error_detail)],
            );
            cx.notify();
            return;
        }
        self.status = self.settings.locale.format_template(
            crate::i18n::UiText::ExportFormatChanged,
            &[("format", self.export_format_label())],
        );
        cx.notify();
    }

    pub(super) fn export_format_label(&self) -> &'static str {
        match self.settings.export_format {
            1 => "JPEG",
            2 => "WebP",
            _ => "PNG",
        }
    }

    pub(super) fn clear_recognition_result(&mut self, cx: &mut Context<Self>) {
        self.recognition_result = None;
        self.recognition_retry = None;
        cx.notify();
    }

    /// Repeats the last failed OCR or translation request while the original selection is intact.
    pub(super) fn retry_recognition(&mut self, retry: RecognitionRetry, cx: &mut Context<Self>) {
        self.recognition_retry = None;
        match retry {
            RecognitionRetry::Ocr => self.recognize_text_selection(cx),
            RecognitionRetry::Translation => self.translate_selection(cx),
        }
    }

    pub(super) fn show_settings_window(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        super::macos_settings::request_window(self, super::macos_settings::WindowRequest::Show, cx);
        #[cfg(not(target_os = "macos"))]
        {
            if let Some(handle) = self.settings_window_handle.as_ref()
                && let Err(error) = handle.restore()
            {
                let error_detail = error.to_string();
                self.status = self.settings.locale.format_template(
                    crate::i18n::UiText::SettingsOpenFailed,
                    &[("error", &error_detail)],
                );
                log::warn!(target: "flash_shot::settings", "settings_window_restore_failed error={error}");
            }
            cx.notify();
        }
    }

    pub(super) fn show_history_window(&mut self, cx: &mut Context<Self>) {
        self.select_settings_section(SettingsSection::Files, cx);
        self.show_settings_window(cx);
    }

    pub(super) fn open_history_directory(&mut self, cx: &mut Context<Self>) {
        let path = self.history.root().to_owned();
        let locale = self.settings.locale;
        self.status = match directory::open(&path).map(|()| path) {
            Ok(path) => {
                let path_detail = path.display().to_string();
                locale.format_template(
                    crate::i18n::UiText::HistoryFolderOpened,
                    &[("path", &path_detail)],
                )
            }
            Err(error) => {
                log::warn!(target: "flash_shot::history", "history_directory_open_failed error={error}");
                let error_detail = error.to_string();
                locale.format_template(
                    crate::i18n::UiText::HistoryFolderOpenFailed,
                    &[("error", &error_detail)],
                )
            }
        };
        cx.notify();
    }

    pub(crate) fn hide_settings_window(&mut self) {
        #[cfg(target_os = "macos")]
        super::macos_settings::cancel_show(self);
        if let Some(handle) = self.settings_window_handle.as_ref()
            && let Err(error) = handle.hide(true)
        {
            log::warn!(target: "flash_shot::settings", "settings_window_hide_failed error={error}");
        }
    }

    pub(super) fn toggle_overlay_more_actions(&mut self, cx: &mut Context<Self>) {
        if !self.overlay_more_actions {
            self.close_annotation_tool_group();
        }
        self.overlay_more_actions = !self.overlay_more_actions;
        cx.notify();
    }

    /// Closes the More surface without toggling another transient workspace state.
    pub(super) fn close_overlay_more_actions(&mut self) {
        self.overlay_more_actions = false;
    }

    pub(super) fn toggle_overlay_annotation_controls(&mut self, cx: &mut Context<Self>) {
        if self.overlay_annotation_controls {
            self.close_annotation_tool_group();
        }
        self.overlay_annotation_controls = !self.overlay_annotation_controls;
        cx.notify();
    }

    /// Opens one tool-group popover for the owning display, replacing any other transient group.
    ///
    /// The display id is kept with the group so multiple capture windows cannot render duplicate
    /// popovers. Opening a group also closes More because both surfaces use the same workspace
    /// ownership slot.
    pub(in crate::app) fn toggle_annotation_tool_group(
        &mut self,
        owner: &str,
        group: super::AnnotationToolGroup,
        cx: &mut Context<Self>,
    ) {
        let same_owner = self.annotation_tool_group_owner.as_deref() == Some(owner);
        if same_owner && self.annotation_tool_group == Some(group) {
            self.close_annotation_tool_group();
        } else {
            self.annotation_tool_group = Some(group);
            self.annotation_tool_group_owner = Some(owner.to_owned());
            self.overlay_more_actions = false;
        }
        cx.notify();
    }

    /// Clears the transient tool-group owner during outside-click, reset, or teardown paths.
    pub(in crate::app) fn close_annotation_tool_group(&mut self) {
        self.annotation_tool_group = None;
        self.annotation_tool_group_owner = None;
    }

    /// Reserves the native clipboard for one writer without blocking unrelated capture actions.
    ///
    /// The returned id must be released by the same async completion, even when that completion
    /// is stale for the current capture session. This prevents an older writer from unlocking a
    /// newer clipboard operation.
    pub(in crate::app) fn try_begin_clipboard_write(
        &mut self,
        action: crate::i18n::UiText,
        cx: &mut Context<Self>,
    ) -> Option<u64> {
        if self.clipboard_write_lease.is_some() {
            let action_label = self.settings.locale.text(action);
            self.status = self.settings.locale.format_template(
                crate::i18n::UiText::ClipboardBusy,
                &[("action", action_label)],
            );
            cx.notify();
            return None;
        }
        self.clipboard_write_sequence = self.clipboard_write_sequence.wrapping_add(1);
        let id = self.clipboard_write_sequence;
        self.clipboard_write_lease = Some(ClipboardWriteLease { id });
        Some(id)
    }

    /// Releases a clipboard reservation only when the matching writer has completed.
    pub(in crate::app) fn finish_clipboard_write(&mut self, id: u64) -> bool {
        release_clipboard_write_lease(&mut self.clipboard_write_lease, id)
    }

    fn return_to_background(&mut self) {
        self.hide_settings_window();
    }
}

/// Clears a clipboard lease only for the worker that originally acquired it.
///
/// A stale completion must leave a newer writer's reservation intact, otherwise two background
/// clipboard jobs could overlap and the older job could publish pixels last.
fn release_clipboard_write_lease(lease: &mut Option<ClipboardWriteLease>, id: u64) -> bool {
    if lease.is_some_and(|active| active.id == id) {
        *lease = None;
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests;
