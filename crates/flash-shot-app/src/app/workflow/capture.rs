//! Screenshot capture lifecycle and overlay-selection workflows.

use super::*;
#[cfg(target_os = "macos")]
use crate::i18n::{Locale, UiText};

const CAPTURE_TEARDOWN_RETRY_INTERVAL: Duration = Duration::from_millis(1);

/// 结束未找到前台窗口的截图会话，并生成可供界面显示的原因。
pub(super) fn fail_unavailable_focused_window(
    session: &mut crate::domain::session::CaptureSession,
    locale: crate::i18n::Locale,
) -> String {
    let message = locale
        .text(crate::i18n::UiText::CaptureFocusedWindowUnavailable)
        .to_owned();
    let _ = session.fail(message.clone());
    message
}

/// 将 Mac 权限错误转换为可操作的提示，其他错误保留原始诊断信息。
#[cfg(target_os = "macos")]
pub(super) fn macos_capture_failure_status(locale: Locale, error: &std::io::Error) -> String {
    if crate::platform::window_inspector::is_accessibility_permission_error(error) {
        locale
            .text(UiText::CaptureAccessibilityPermissionRequired)
            .to_owned()
    } else if error.kind() == std::io::ErrorKind::PermissionDenied {
        locale
            .text(UiText::CaptureScreenPermissionRequired)
            .to_owned()
    } else {
        localized_error_status(locale, UiText::CaptureFailed, error)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod failure_feedback_tests {
    use super::macos_capture_failure_status;
    use crate::i18n::Locale;
    use std::io;

    #[test]
    fn permission_denial_explains_how_to_retry_in_each_language() {
        let error = io::Error::new(io::ErrorKind::PermissionDenied, "screen capture denied");
        let english = macos_capture_failure_status(Locale::English, &error);
        let chinese = macos_capture_failure_status(Locale::SimplifiedChinese, &error);
        assert!(english.contains("Privacy & Security"));
        assert!(english.contains("Screen Recording"));
        assert!(chinese.contains("隐私与安全性"));
        assert!(chinese.contains("屏幕录制"));
    }

    #[test]
    fn accessibility_denial_explains_the_correct_permission() {
        let error = crate::platform::window_inspector::accessibility_permission_error_for_test();
        let english = macos_capture_failure_status(Locale::English, &error);
        let chinese = macos_capture_failure_status(Locale::SimplifiedChinese, &error);
        assert!(english.contains("Accessibility"));
        assert!(!english.contains("Screen Recording"));
        assert!(chinese.contains("辅助功能"));
        assert!(!chinese.contains("屏幕录制"));
    }

    #[test]
    fn other_capture_failures_keep_the_original_error() {
        let error = io::Error::other("display disconnected");
        assert_eq!(
            macos_capture_failure_status(Locale::SimplifiedChinese, &error),
            "截图失败：display disconnected"
        );
    }
}

impl FlashShotApp {
    pub(in crate::app) fn start_capture(&mut self, cx: &mut Context<Self>) {
        self.start_capture_with_options(self.capture_delay_seconds, false, cx);
    }

    pub(in crate::app) fn start_delayed_capture(
        &mut self,
        delay_seconds: u8,
        cx: &mut Context<Self>,
    ) {
        self.start_capture_with_options(delay_seconds, false, cx);
    }

    pub(in crate::app) fn start_full_screen_capture(&mut self, cx: &mut Context<Self>) {
        self.start_capture_with_options(0, true, cx);
    }

    /// Hides Flash Shot, captures the active external window, and opens it as an editable selection.
    pub(in crate::app) fn start_focused_window_capture(&mut self, cx: &mut Context<Self>) {
        if self.delayed_capture_generation.is_some() {
            return;
        }
        if !self.capture_restart_operations_idle() {
            return;
        }
        if self.capture_teardown_pending {
            self.defer_capture_until_teardown(0, false, true, cx);
            return;
        }
        if let Some(status) = capture_start_conflict_status(
            self.recording_control.is_some() || self.recording_acceptance_active,
            self.recording_start_in_flight,
            self.recording_stopping,
        ) {
            self.status = self.settings.locale.text(status).to_owned();
            cx.notify();
            return;
        }
        if !self.prepare_capture_restart(cx) {
            return;
        }
        self.start_capture_immediately(false, true, cx);
    }

    pub(in crate::app) fn copy_full_screen(&mut self, cx: &mut Context<Self>) {
        if self.full_screen_copy_generation.is_some()
            || self.full_screen_save_generation.is_some()
            || self.full_screen_pin_generation.is_some()
            || self.clipboard_pin_generation.is_some()
            || self.history_reader.is_some()
            || self.delayed_capture_generation.is_some()
            || self.session.state() != CaptureSessionState::Idle
        {
            return;
        }
        if let Some(status) = capture_start_conflict_status(
            self.recording_control.is_some() || self.recording_acceptance_active,
            self.recording_start_in_flight,
            self.recording_stopping,
        ) {
            self.status = self.settings.locale.text(status).to_owned();
            cx.notify();
            return;
        }
        let Some(clipboard_write_id) =
            self.try_begin_clipboard_write(crate::i18n::UiText::ClipboardActionFullScreen, cx)
        else {
            return;
        };
        let generation = self.operation_generation;
        self.full_screen_copy_generation = Some(generation);
        self.status = self
            .settings
            .locale
            .text(crate::i18n::UiText::FullScreenCopyInProgress)
            .to_owned();
        self.hide_settings_window();
        cx.notify();

        let include_cursor = self.include_cursor;
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let frame = capture_virtual_desktop_frame(include_cursor)?;
                        SystemClipboard.copy_image(&frame)
                    })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_full_screen_copy(result, generation, clipboard_write_id, cx)
                    });
                }
            }
        })
        .detach();
    }

    /// Captures the virtual desktop and saves it through the managed screenshot-history path.
    ///
    /// This has no overlay or selection: it is the tray equivalent of a one-step full-screen save.
    pub(in crate::app) fn quick_save_full_screen(&mut self, cx: &mut Context<Self>) {
        if self.full_screen_copy_generation.is_some()
            || self.full_screen_save_generation.is_some()
            || self.full_screen_pin_generation.is_some()
            || self.clipboard_pin_generation.is_some()
            || self.history_reader.is_some()
            || self.delayed_capture_generation.is_some()
            || self.session.state() != CaptureSessionState::Idle
        {
            return;
        }
        if let Some(status) = capture_start_conflict_status(
            self.recording_control.is_some() || self.recording_acceptance_active,
            self.recording_start_in_flight,
            self.recording_stopping,
        ) {
            self.status = self.settings.locale.text(status).to_owned();
            cx.notify();
            return;
        }
        let Some(history_write_generation) = self.begin_history_write() else {
            self.status = self
                .settings
                .locale
                .text(crate::i18n::UiText::SaveHistoryBusy)
                .to_owned();
            cx.notify();
            return;
        };
        let generation = self.operation_generation;
        self.full_screen_save_generation = Some(generation);
        self.status = self
            .settings
            .locale
            .text(crate::i18n::UiText::FullScreenSaveInProgress)
            .to_owned();
        self.hide_settings_window();
        cx.notify();

        let include_cursor = self.include_cursor;
        let directory = self.history.root().to_owned();
        let prefix = self.settings.quick_save_prefix.clone();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let frame = capture_virtual_desktop_frame(include_cursor)?;
                        let fallback = managed_history_fallback(&directory);
                        quick_save_full_screen_frame_with_fallback(
                            &frame,
                            &directory,
                            fallback.as_deref(),
                            &prefix,
                        )
                    })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_full_screen_save(
                            result,
                            generation,
                            history_write_generation,
                            cx,
                        )
                    });
                }
            }
        })
        .detach();
    }

    /// Captures the virtual desktop into a pinned reference window without using the clipboard.
    pub(in crate::app) fn pin_full_screen(&mut self, cx: &mut Context<Self>) {
        if self.full_screen_copy_generation.is_some()
            || self.full_screen_save_generation.is_some()
            || self.full_screen_pin_generation.is_some()
            || self.clipboard_pin_generation.is_some()
            || self.history_reader.is_some()
            || self.delayed_capture_generation.is_some()
            || self.session.state() != CaptureSessionState::Idle
        {
            return;
        }
        if let Some(status) = capture_start_conflict_status(
            self.recording_control.is_some() || self.recording_acceptance_active,
            self.recording_start_in_flight,
            self.recording_stopping,
        ) {
            self.status = self.settings.locale.text(status).to_owned();
            cx.notify();
            return;
        }
        let generation = self.operation_generation;
        self.full_screen_pin_generation = Some(generation);
        self.status = self
            .settings
            .locale
            .text(crate::i18n::UiText::FullScreenPinInProgress)
            .to_owned();
        self.hide_settings_window();
        cx.notify();

        let include_cursor = self.include_cursor;
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        capture_virtual_desktop_frame(include_cursor)
                            .and_then(crate::app::workflow::pinning::prepare_pinned_frame)
                    })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_full_screen_pin(result, generation, cx)
                    });
                }
            }
        })
        .detach();
    }

    fn start_capture_with_options(
        &mut self,
        delay_seconds: u8,
        preselect_full_screen: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.capture_restart_operations_idle() {
            return;
        }
        if self.delayed_capture_generation.is_some() {
            self.cancel_delayed_capture(cx);
            return;
        }
        if self.capture_teardown_pending {
            self.defer_capture_until_teardown(delay_seconds, preselect_full_screen, false, cx);
            return;
        }
        if let Some(status) = capture_start_conflict_status(
            self.recording_control.is_some() || self.recording_acceptance_active,
            self.recording_start_in_flight,
            self.recording_stopping,
        ) {
            self.status = self.settings.locale.text(status).to_owned();
            cx.notify();
            return;
        }
        if !self.capture_preflight_ready() {
            return;
        }
        if !self.prepare_capture_restart(cx) {
            return;
        }
        if self.capture_teardown_pending {
            self.defer_capture_until_teardown(delay_seconds, preselect_full_screen, false, cx);
            return;
        }
        if delay_seconds == 0 {
            self.start_capture_immediately(preselect_full_screen, false, cx);
            return;
        }
        self.operation_generation = self.operation_generation.wrapping_add(1);
        let generation = self.operation_generation;
        self.delayed_capture_generation = Some(generation);
        self.delayed_capture_remaining_seconds = Some(delay_seconds);
        self.status = delayed_capture_status(self.settings.locale, delay_seconds);
        cx.notify();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                for remaining in (0..delay_seconds).rev() {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let Some(this) = this.upgrade() else {
                        break;
                    };
                    let started = this.update(&mut cx, |this, cx| {
                        this.advance_delayed_capture(
                            generation,
                            remaining,
                            preselect_full_screen,
                            cx,
                        )
                    });
                    if started {
                        break;
                    }
                }
            }
        })
        .detach();
    }

    /// Retries a capture after deferred native overlay teardown has quiesced.
    ///
    /// The retry owns an operation-generation token, so a newer shortcut, reset, or shutdown
    /// cancels the old task. The original delay and preselection mode stay intact until retry.
    fn defer_capture_until_teardown(
        &mut self,
        delay_seconds: u8,
        preselect_full_screen: bool,
        preselect_focused_window: bool,
        cx: &mut Context<Self>,
    ) {
        // Hide the settings window before waiting so a deferred shortcut still immediately
        // returns the desktop to the capture surface instead of leaving the controller visible.
        self.hide_settings_window();
        self.operation_generation = self.operation_generation.wrapping_add(1);
        let retry_generation = self.operation_generation;
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                loop {
                    cx.background_executor()
                        .timer(CAPTURE_TEARDOWN_RETRY_INTERVAL)
                        .await;
                    let Some(this) = this.upgrade() else {
                        break;
                    };
                    let finished = this.update(&mut cx, |this, cx| {
                        match capture_teardown_retry_decision(
                            this.capture_teardown_pending,
                            this.operation_generation,
                            retry_generation,
                        ) {
                            CaptureTeardownRetryDecision::Cancel => true,
                            CaptureTeardownRetryDecision::Wait => false,
                            CaptureTeardownRetryDecision::Start => {
                                // A managed export owns the selected pixels and keeps the
                                // capture request ignored, matching the normal start guard.
                                if !preselect_focused_window
                                    && !this.capture_restart_operations_idle()
                                {
                                    return true;
                                }
                                if this.delayed_capture_generation.is_some() {
                                    return true;
                                }
                                if preselect_focused_window {
                                    this.start_focused_window_capture(cx);
                                } else {
                                    this.start_capture_with_options(
                                        delay_seconds,
                                        preselect_full_screen,
                                        cx,
                                    );
                                }
                                true
                            }
                        }
                    });
                    if finished {
                        break;
                    }
                }
            }
        })
        .detach();
    }

    /// Returns the production start predicate without capturing the desktop or opening overlays.
    pub(in crate::app) fn capture_preflight_ready(&self) -> bool {
        !self.capture_teardown_pending
            && self.capture_restart_operations_idle()
            && self.delayed_capture_generation.is_none()
            && capture_start_conflict_status(
                self.recording_control.is_some() || self.recording_acceptance_active,
                self.recording_start_in_flight,
                self.recording_stopping,
            )
            .is_none()
            && (self.session.state() == CaptureSessionState::Idle
                || capture_session_can_restart(self.session.state()))
    }

    /// Groups async export owners that must finish before a fresh capture can replace the session.
    pub(super) fn capture_export_operations_idle(&self) -> bool {
        self.pending_window_opens == 0
            && self.full_screen_copy_generation.is_none()
            && self.full_screen_save_generation.is_none()
            && self.full_screen_pin_generation.is_none()
            && self.clipboard_pin_generation.is_none()
            && self.history_reader.is_none()
            && self.generic_open_generation.is_none()
            && self.history_write_generation.is_none()
            && !self.history_root_change_in_flight
    }

    /// Reports whether all capture-owned asynchronous work is quiescent for acceptance probes.
    ///
    /// This read-only aggregate intentionally includes workers that are independent from the
    /// restart guard, such as a frozen selection Copy or a Pin save, so a report cannot call a
    /// lifecycle clean while a late callback may still update the UI.
    pub(in crate::app) fn capture_background_tasks_idle(&self) -> bool {
        self.capture_restart_operations_idle()
            && self.delayed_capture_generation.is_none()
            && !self.manual_scroll_capture_in_flight
            && self.manual_scroll_auto_capture.is_none()
            && self.selection_copy.is_none()
            && self.clipboard_write_lease.is_none()
            && !self.pinned_save_in_flight
            && !self.recognition_in_flight
            && !self.translation_service_test_in_flight
            && !self.ocr_support_check_in_flight
            && !self.recording_start_in_flight
            && !self.recording_stopping
    }

    /// Starts a new capture only after tasks that still depend on the editable session finish.
    ///
    /// A selection Copy is intentionally absent: it owns a frozen clone and must not make Save,
    /// Pin, scroll capture, annotation editing, or a new selection wait for clipboard encoding.
    fn capture_restart_operations_idle(&self) -> bool {
        self.capture_export_operations_idle() && !self.manual_scroll_finish_in_flight
    }

    /// Clears a replaceable finished selection before a fresh capture request starts.
    ///
    /// A second screenshot shortcut should discard an editable or terminal overlay and immediately
    /// start over. It must not interrupt the short capture/upload phase or an export that already
    /// owns the selected pixels.
    fn prepare_capture_restart(&mut self, cx: &mut Context<Self>) -> bool {
        let state = self.session.state();
        if state == CaptureSessionState::Idle {
            return true;
        }
        if !capture_session_can_restart(state) {
            return false;
        }
        self.reset(cx);
        true
    }

    pub(in crate::app) fn cancel_delayed_capture(&mut self, cx: &mut Context<Self>) {
        if self.delayed_capture_generation.take().is_none() {
            return;
        }
        self.delayed_capture_remaining_seconds = None;
        self.operation_generation = self.operation_generation.wrapping_add(1);
        self.status = self
            .settings
            .locale
            .text(crate::i18n::UiText::DelayedCaptureCancelled)
            .to_owned();
        cx.notify();
    }

    fn advance_delayed_capture(
        &mut self,
        generation: u64,
        remaining_seconds: u8,
        preselect_full_screen: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.delayed_capture_generation != Some(generation)
            || !is_current_operation(self.operation_generation, generation)
        {
            return true;
        }
        if remaining_seconds > 0 {
            self.delayed_capture_remaining_seconds = Some(remaining_seconds);
            self.status = delayed_capture_status(self.settings.locale, remaining_seconds);
            cx.notify();
            return false;
        }
        self.delayed_capture_generation = None;
        self.delayed_capture_remaining_seconds = None;
        if self.capture_teardown_pending {
            self.defer_capture_until_teardown(0, preselect_full_screen, false, cx);
        } else {
            self.start_capture_immediately(preselect_full_screen, false, cx);
        }
        true
    }

    fn start_capture_immediately(
        &mut self,
        preselect_full_screen: bool,
        preselect_focused_window: bool,
        cx: &mut Context<Self>,
    ) {
        if self.capture_teardown_pending {
            self.defer_capture_until_teardown(
                0,
                preselect_full_screen,
                preselect_focused_window,
                cx,
            );
            return;
        }
        if self.session.state() != CaptureSessionState::Idle {
            return;
        }
        if let Some(status) = capture_start_conflict_status(
            self.recording_control.is_some() || self.recording_acceptance_active,
            self.recording_start_in_flight,
            self.recording_stopping,
        ) {
            self.status = self.settings.locale.text(status).to_owned();
            cx.notify();
            return;
        }
        if let Err(error) = self.session.begin() {
            self.status = localized_error_status(
                self.settings.locale,
                crate::i18n::UiText::CaptureSessionOperationFailed,
                error,
            );
            cx.notify();
            return;
        }
        self.operation_generation = self.operation_generation.wrapping_add(1);
        let generation = self.operation_generation;
        self.history_source = crate::history::HistorySource::Selection;
        self.frame = None;
        self.annotation_document = None;
        self.annotation_history = Default::default();
        self.annotation_editor = Default::default();
        self.annotation_tool = None;
        self.selected_annotation = None;
        self.preview = None;
        self.selection_drag.clear();
        self.hover_pixel = None;
        self.inspection_target = None;
        self.smart_target_kind = InspectionKind::Control;
        self.pending_click_target = None;
        self.selection_acceptance_disable_smart_target_once = false;
        self.inspection_request = None;
        self.manual_scroll = Default::default();
        self.manual_scroll_selection = None;
        self.manual_scroll_capture_in_flight = false;
        self.manual_scroll_finish_in_flight = false;
        self.manual_scroll_auto_capture = None;
        self.invalidate_recognition();
        self.translation_service_test_in_flight = false;
        self.translation_service_test_generation =
            self.translation_service_test_generation.wrapping_add(1);
        self.ocr_support_cancellation = None;
        self.ocr_support_check_in_flight = false;
        self.ocr_support_check_generation = self.ocr_support_check_generation.wrapping_add(1);
        self.recording_support_probe_cancellation = None;
        self.recording_support_check_in_flight = false;
        self.recording_support_check_generation =
            self.recording_support_check_generation.wrapping_add(1);
        self.update_check_in_flight = false;
        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        self.overlay_more_actions = false;
        self.overlay_annotation_controls = false;
        self.close_annotation_tool_group();
        self.status = self
            .settings
            .locale
            .text(crate::i18n::UiText::CaptureStarting)
            .to_owned();
        self.hide_settings_window();
        cx.notify();

        let started_at = Instant::now();
        let include_cursor = self.include_cursor;
        #[cfg(target_os = "macos")]
        if preselect_focused_window {
            super::macos_window_capture::start(self, generation, cx);
            return;
        }
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                // Let the hidden settings popup return foreground ownership before reading it.
                if preselect_focused_window {
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;
                }
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let focused_window = if preselect_focused_window {
                            SystemWindowInspector
                                .focused_window_target()?
                                .map(|target| target.bounds)
                        } else {
                            None
                        };
                        capture_virtual_desktop_preview(include_cursor)
                            .map(|capture| (capture, focused_window))
                    })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_capture(
                            result,
                            started_at,
                            generation,
                            preselect_full_screen,
                            preselect_focused_window,
                            cx,
                        )
                    });
                }
            }
        })
        .detach();
    }

    fn finish_capture(
        &mut self,
        result: std::io::Result<(CapturedDesktopPreview, Option<PhysicalRect>)>,
        started_at: Instant,
        generation: u64,
        preselect_full_screen: bool,
        preselect_focused_window: bool,
        cx: &mut Context<Self>,
    ) {
        if !is_current_operation(self.operation_generation, generation) {
            return;
        }
        if self.session.state() != CaptureSessionState::Capturing {
            return;
        }
        match result {
            Ok((capture, focused_window)) => {
                if let Err(error) = self.session.frames_ready() {
                    self.status = localized_error_status(
                        self.settings.locale,
                        crate::i18n::UiText::CaptureSessionOperationFailed,
                        error,
                    );
                    cx.notify();
                    return;
                }
                let frame_ready_at = Instant::now();
                self.performance.record_duration(
                    "shortcut_to_frame_ready",
                    frame_ready_at.duration_since(started_at),
                );
                self.status = capture_summary_status(
                    self.settings.locale,
                    capture.capture.frame.width,
                    capture.capture.frame.height,
                    capture.capture.display_count,
                    capture.capture.frame.capture_duration,
                    capture.capture.frame.cpu_copy_count,
                );
                let pipeline = CapturePipelineMeasurement {
                    started_at,
                    frame_ready_at,
                    platform_capture: capture.capture.frame.capture_duration,
                    display_count: capture.capture.display_count,
                    frame_width: capture.capture.frame.width,
                    frame_height: capture.capture.frame.height,
                    capture_cpu_copy_count: capture.capture.frame.cpu_copy_count,
                    render_upload_copy_count: capture.render_upload_copy_count,
                    overlay_image_count: capture.displays.len(),
                    overlay_upload_bytes: capture
                        .displays
                        .iter()
                        .map(|display| display.upload_bytes)
                        .sum(),
                    workspace_upload_bytes: capture.workspace_preview.upload_bytes,
                };
                let annotation_document =
                    match AnnotationDocument::new(capture.capture.frame.bounds) {
                        Ok(document) => document,
                        Err(error) => {
                            let error_detail = error.to_string();
                            let message = self.settings.locale.format_template(
                                crate::i18n::UiText::CaptureAnnotationDocumentCreateFailed,
                                &[("error", &error_detail)],
                            );
                            let _ = self.session.fail(message.clone());
                            self.status = message;
                            self.return_to_background();
                            cx.notify();
                            return;
                        }
                    };
                self.preview = Some(capture.workspace_preview.image);
                self.annotation_document = Some(annotation_document);
                self.annotation_history = Default::default();
                self.annotation_editor = Default::default();
                self.annotation_tool = None;
                self.text_edit = None;
                self.text_edit_annotation = None;
                self.next_annotation_id = 1;
                self.next_sequence_number = 1;
                let frame_bounds = capture.capture.frame.bounds;
                self.frame = Some(capture.capture.frame);
                if preselect_full_screen {
                    if let Err(error) = self.session.select(frame_bounds) {
                        self.status = localized_error_status(
                            self.settings.locale,
                            crate::i18n::UiText::CaptureSessionOperationFailed,
                            error,
                        );
                        cx.notify();
                        return;
                    }
                    self.selection_drag.select(frame_bounds);
                } else if preselect_focused_window {
                    let Some(selection) = focused_window_selection(focused_window, frame_bounds)
                    else {
                        self.status = fail_unavailable_focused_window(
                            &mut self.session,
                            self.settings.locale,
                        );
                        // Mac 菜单栏模式下显示设置窗口，确保用户能看到失败原因。
                        #[cfg(target_os = "macos")]
                        self.show_settings_window(cx);
                        #[cfg(not(target_os = "macos"))]
                        self.return_to_background();
                        cx.notify();
                        return;
                    };
                    if let Err(error) = self.session.select(selection) {
                        self.status = localized_error_status(
                            self.settings.locale,
                            crate::i18n::UiText::CaptureSessionOperationFailed,
                            error,
                        );
                        cx.notify();
                        return;
                    }
                    self.selection_drag.select(selection);
                    self.status = focused_window_status(
                        self.settings.locale,
                        selection.width(),
                        selection.height(),
                    );
                }
                let app = cx.entity();
                cx.defer(move |cx| open_capture_overlays(app, capture.displays, pipeline, cx));
            }
            Err(error) => {
                #[cfg(target_os = "macos")]
                let message = macos_capture_failure_status(self.settings.locale, &error);
                #[cfg(not(target_os = "macos"))]
                let error_detail = error.to_string();
                #[cfg(not(target_os = "macos"))]
                let message = self.settings.locale.format_template(
                    crate::i18n::UiText::CaptureFailed,
                    &[("error", &error_detail)],
                );
                let _ = self.session.fail(message.clone());
                self.status = message;
                log::warn!(target: "flash_shot::capture", "capture_failed error={error}");
                // Mac 的设置窗口是权限和失败信息的可见入口。
                #[cfg(target_os = "macos")]
                self.show_settings_window(cx);
                #[cfg(not(target_os = "macos"))]
                self.return_to_background();
            }
        }
        cx.notify();
    }

    pub(in crate::app) fn reset(&mut self, cx: &mut Context<Self>) {
        // A reset starts a new editing lifecycle. Its frozen Copy worker may still be encoding,
        // so ask it to stop before it reaches the irreversible native clipboard commit.
        if let Some(copy) = self.selection_copy.take() {
            let _ = copy.cancellation.request_cancel();
        }
        match self.session.state() {
            CaptureSessionState::Capturing
            | CaptureSessionState::Selecting
            | CaptureSessionState::Exporting => {
                let _ = self.session.cancel();
                let _ = self.session.reset();
            }
            CaptureSessionState::Completed
            | CaptureSessionState::Cancelled
            | CaptureSessionState::Failed => {
                let _ = self.session.reset();
            }
            CaptureSessionState::Idle => {}
        }
        self.operation_generation = self.operation_generation.wrapping_add(1);
        self.delayed_capture_generation = None;
        self.delayed_capture_remaining_seconds = None;
        self.full_screen_copy_generation = None;
        self.full_screen_save_generation = None;
        self.full_screen_pin_generation = None;
        self.clipboard_pin_generation = None;
        self.history_source = crate::history::HistorySource::Selection;
        self.frame = None;
        self.annotation_document = None;
        self.annotation_history = Default::default();
        self.annotation_editor = Default::default();
        self.annotation_tool = None;
        self.text_edit = None;
        self.text_edit_annotation = None;
        self.selected_annotation = None;
        self.preview = None;
        self.selection_drag.clear();
        self.hover_pixel = None;
        self.inspection_target = None;
        self.smart_target_kind = InspectionKind::Control;
        self.pending_click_target = None;
        self.selection_acceptance_disable_smart_target_once = false;
        self.inspection_request = None;
        self.manual_scroll = Default::default();
        self.manual_scroll_selection = None;
        self.manual_scroll_capture_in_flight = false;
        self.manual_scroll_finish_in_flight = false;
        self.manual_scroll_auto_capture = None;
        self.invalidate_recognition();
        self.translation_service_test_in_flight = false;
        self.translation_service_test_generation =
            self.translation_service_test_generation.wrapping_add(1);
        self.ocr_support_cancellation = None;
        self.ocr_support_check_in_flight = false;
        self.ocr_support_check_generation = self.ocr_support_check_generation.wrapping_add(1);
        self.overlay_more_actions = false;
        self.overlay_annotation_controls = false;
        self.close_annotation_tool_group();
        self.status = if self.capture_shortcut_enabled {
            self.settings
                .locale
                .ready_with_shortcut(&self.capture_shortcut)
        } else {
            self.settings
                .locale
                .text(crate::i18n::UiText::ReadyGlobalShortcutDisabled)
                .to_owned()
        };
        self.close_capture_overlays(cx);
        self.close_manual_scroll_window(cx);
        let recording_start_cancelled = self.recording_start_in_flight;
        self.recording_start_probe_cancellation = None;
        self.recording_start_in_flight = false;
        self.recording_audio_probe_cancellation = None;
        self.recording_audio_discovery_in_flight = false;
        self.recording_display_discovery_in_flight = false;
        self.recording_support_probe_cancellation = None;
        self.recording_support_check_in_flight = false;
        self.recording_support_check_generation =
            self.recording_support_check_generation.wrapping_add(1);
        if recording_start_cancelled && self.recording_control.is_none() && !self.recording_stopping
        {
            self.reset_tray_recording_to_idle();
        }
        self.update_check_in_flight = false;
        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        self.return_to_background();
        cx.notify();
    }

    pub(in crate::app) fn shutdown(&mut self, _cx: &mut Context<Self>) {
        // Ordinary menu/tray Quit already sealed and waited asynchronously.
        // For a platform-triggered quit that bypassed the coordinator, make
        // one bounded synchronous observation; GPUI cannot veto that exit.
        // Do not depend on its 200 ms async quit-future budget.
        self.recording_start_probe_cancellation = None;
        match self.recording_exit_gate.begin_shutdown().and_then(|_| {
            self.recording_exit_gate
                .wait_for_shutdown(crate::recording::RECORDING_QUIT_WAIT)
        }) {
            Ok(completion) => {
                log::info!(target: "flash_shot::recording", "shutdown_recording_confirmed completion={completion:?}")
            }
            Err(error) => {
                log::error!(target: "flash_shot::recording", "shutdown_recording_unconfirmed error={error}")
            }
        }
        // A shutdown cannot undo a native clipboard write already in progress, but it can still
        // prevent a prepared selection from committing after the app begins closing.
        if let Some(copy) = self.selection_copy.take() {
            let _ = copy.cancellation.request_cancel();
        }
        self.operation_generation = self.operation_generation.wrapping_add(1);
        self.invalidate_recognition();
        self.close_annotation_tool_group();
        self.delayed_capture_generation = None;
        self.delayed_capture_remaining_seconds = None;
        if self.session.state() != CaptureSessionState::Idle {
            let _ = self.session.cancel();
        }
        self.frame = None;
        self.annotation_document = None;
        self.annotation_history = Default::default();
        self.annotation_editor = Default::default();
        self.annotation_tool = None;
        self.text_edit = None;
        self.text_edit_annotation = None;
        self.preview = None;
        self.selection_drag.clear();
        self.hover_pixel = None;
        self.inspection_target = None;
        self.smart_target_kind = InspectionKind::Control;
        self.pending_click_target = None;
        self.selection_acceptance_disable_smart_target_once = false;
        self.inspection_request = None;
        self.manual_scroll = Default::default();
        self.manual_scroll_selection = None;
        self.manual_scroll_capture_in_flight = false;
        self.manual_scroll_finish_in_flight = false;
        self.manual_scroll_auto_capture = None;
        self.translation_service_test_in_flight = false;
        self.translation_service_test_generation =
            self.translation_service_test_generation.wrapping_add(1);
        self.ocr_support_cancellation = None;
        self.ocr_support_check_in_flight = false;
        self.ocr_support_check_generation = self.ocr_support_check_generation.wrapping_add(1);
        self.recording_control = None;
        self.recording_start_probe_cancellation = None;
        self.recording_start_in_flight = false;
        self.recording_stopping = false;
        self.recording_paused = false;
        self.recording_audio_probe_cancellation = None;
        self.recording_audio_discovery_in_flight = false;
        self.recording_display_discovery_in_flight = false;
        self.recording_support_probe_cancellation = None;
        self.recording_support_check_in_flight = false;
        self.recording_support_check_generation =
            self.recording_support_check_generation.wrapping_add(1);
        self.update_check_in_flight = false;
        self.update_check_generation = self.update_check_generation.wrapping_add(1);
        // GPUI has already removed native windows before invoking on_app_quit.
        // Keeping the handles untouched avoids issuing late operations on closed HWNDs.
        log::info!(target: "flash_shot::lifecycle", "capture_workflow_shutdown");
    }

    pub(in crate::app) fn begin_overlay_selection(
        &mut self,
        point: crate::domain::geometry::PhysicalPoint,
        resize_handle: Option<crate::domain::selection::ResizeHandle>,
        annotation_resize_handle: Option<crate::domain::selection::ResizeHandle>,
    ) {
        if self.annotation_tool.is_some() {
            self.begin_annotation(point);
            return;
        }
        if let (Some(document), Some(id), Some(handle)) = (
            self.annotation_document.as_ref(),
            self.selected_annotation,
            annotation_resize_handle,
        ) && self
            .annotation_editor
            .begin_resize(document, id, handle)
            .is_ok()
        {
            self.status = self
                .settings
                .locale
                .text(crate::i18n::UiText::AnnotationResizing)
                .to_owned();
            return;
        }
        if let Some(document) = self.annotation_document.as_ref()
            && let Some(annotation) = document.annotation_at(point, 6)
            && self
                .annotation_editor
                .begin_move(document, annotation.id, point)
                .is_ok()
        {
            self.selected_annotation = Some(annotation.id);
            self.annotation_style = annotation.style;
            self.status = self
                .settings
                .locale
                .text(crate::i18n::UiText::AnnotationMoving)
                .to_owned();
            return;
        }
        let disable_smart_target =
            std::mem::take(&mut self.selection_acceptance_disable_smart_target_once);
        self.pending_click_target = (!disable_smart_target)
            .then(|| {
                self.inspection_target
                    .filter(|target| target.bounds.contains(point))
            })
            .flatten();
        if let Some((selection, handle)) = self.selection_drag.selection().zip(resize_handle) {
            self.pending_click_target = None;
            self.selection_drag.begin_resize(selection, handle);
        } else if let Some(selection) = self
            .selection_drag
            .selection()
            .filter(|selection| selection.contains(point))
        {
            self.pending_click_target = None;
            self.selection_drag.begin_move(selection, point);
            self.status = self
                .settings
                .locale
                .text(crate::i18n::UiText::SelectionMoving)
                .to_owned();
        } else {
            self.selection_drag.begin(point);
        }
    }

    pub(in crate::app) fn update_overlay_selection(
        &mut self,
        point: crate::domain::geometry::PhysicalPoint,
        preserve_aspect_ratio: bool,
        resize_from_center: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(frame) = self.frame.as_ref() else {
            return;
        };
        if let Some(tool) = self.annotation_tool {
            let point = clamp_physical_point(point, frame.bounds);
            if let Some(document) = self.annotation_document.as_ref() {
                self.annotation_editor.update(document, point);
            }
            self.status = drawing_status(self.settings.locale, tool);
            cx.notify();
            return;
        }
        if self.annotation_editor.moving().is_some() || self.annotation_editor.resizing().is_some()
        {
            if let Some(document) = self.annotation_document.as_ref() {
                self.annotation_editor.update(document, point);
            }
            self.status = self
                .settings
                .locale
                .text(if self.annotation_editor.resizing().is_some() {
                    crate::i18n::UiText::AnnotationResizing
                } else {
                    crate::i18n::UiText::AnnotationMoving
                })
                .to_owned();
            cx.notify();
            return;
        }
        if self.selection_drag.is_moving() {
            self.selection_drag.update_move(point, frame.bounds);
            self.status = self
                .settings
                .locale
                .text(crate::i18n::UiText::SelectionMoving)
                .to_owned();
        } else {
            let point = clamp_physical_point(point, frame.bounds);
            if resize_from_center {
                self.selection_drag
                    .update_from_center(point, frame.bounds, preserve_aspect_ratio);
            } else if preserve_aspect_ratio {
                self.selection_drag
                    .update_with_aspect_ratio(point, frame.bounds);
            } else {
                self.selection_drag.update(point);
            }
        }
        if let Some(selection) = self.selection_drag.selection()
            && !self.selection_drag.is_moving()
        {
            self.status = selection_status(self.settings.locale, selection);
        }
        cx.notify();
    }

    pub(in crate::app) fn update_overlay_hover(
        &mut self,
        point: Option<crate::domain::geometry::PhysicalPoint>,
        inspect_desktop: bool,
        cx: &mut Context<Self>,
    ) {
        if self.hover_pixel == point {
            return;
        }
        self.hover_pixel = point;
        if inspect_desktop
            && let Some(point) = point
            && self.selection_drag.selection().is_none()
            && !self
                .inspection_target
                .is_some_and(|target| target.bounds.contains(point))
        {
            self.request_inspection(point, cx);
        }
        self.update_status_for_hover();
        cx.notify();
    }

    pub(in crate::app) fn finish_overlay_selection(
        &mut self,
        point: crate::domain::geometry::PhysicalPoint,
        preserve_aspect_ratio: bool,
        resize_from_center: bool,
        copy_on_double_click: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(frame) = self.frame.as_ref() else {
            return;
        };
        if self.text_edit.is_some() {
            return;
        }
        if self.annotation_tool.is_some() {
            let point = clamp_physical_point(point, frame.bounds);
            if let Some(document) = self.annotation_document.as_ref() {
                self.annotation_editor.update(document, point);
            }
            self.finish_annotation(cx);
            return;
        }
        if self.annotation_editor.moving().is_some() || self.annotation_editor.resizing().is_some()
        {
            if let Some(document) = self.annotation_document.as_ref() {
                self.annotation_editor
                    .update(document, clamp_physical_point(point, frame.bounds));
            }
            self.finish_annotation(cx);
            return;
        }
        if self.selection_drag.is_moving() {
            self.selection_drag.update_move(point, frame.bounds);
        } else {
            let point = clamp_physical_point(point, frame.bounds);
            if resize_from_center {
                self.selection_drag
                    .update_from_center(point, frame.bounds, preserve_aspect_ratio);
            } else if preserve_aspect_ratio {
                self.selection_drag
                    .update_with_aspect_ratio(point, frame.bounds);
            } else {
                self.selection_drag.update(point);
            }
        }
        let selection = self
            .selection_drag
            .selection()
            .and_then(|selection| resolve_pointer_selection(selection, self.pending_click_target));
        self.pending_click_target = None;
        if let Some(selection) = selection {
            self.selection_drag.select(selection);
            if let Err(error) = self.session.select(selection) {
                self.status = localized_error_status(
                    self.settings.locale,
                    crate::i18n::UiText::CaptureSessionOperationFailed,
                    error,
                );
                cx.notify();
                return;
            }
            // Snow Shot keeps the complete editing palette visible as soon as a region is
            // committed. This makes the screenshot workspace immediately legible and avoids
            // hiding the primary annotation tools behind a second More interaction.
            self.overlay_annotation_controls = true;
            self.close_annotation_tool_group();
            self.overlay_more_actions = false;
            self.status = selection_status(self.settings.locale, selection);
            if copy_on_double_click {
                self.copy_selection(cx);
                return;
            }
        }
        cx.notify();
    }
}

/// Keeps screenshot capture from starting while FFmpeg owns the desktop capture pipeline.
pub(super) fn capture_start_conflict_status(
    recording_active: bool,
    recording_starting: bool,
    recording_stopping: bool,
) -> Option<crate::i18n::UiText> {
    if recording_stopping {
        Some(crate::i18n::UiText::CaptureRecordingStoppingConflict)
    } else if recording_active {
        Some(crate::i18n::UiText::CaptureRecordingActiveConflict)
    } else if recording_starting {
        Some(crate::i18n::UiText::CaptureRecordingStartingConflict)
    } else {
        None
    }
}

/// Marks lifecycle states that a new screenshot command can safely replace.
///
/// Capturing and exporting keep asynchronous work in flight, so their requests remain ignored;
/// a visible selection or terminal state can be reset before capturing the desktop again.
pub(super) const fn capture_session_can_restart(state: CaptureSessionState) -> bool {
    matches!(
        state,
        CaptureSessionState::Selecting
            | CaptureSessionState::Completed
            | CaptureSessionState::Cancelled
            | CaptureSessionState::Failed
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureTeardownRetryDecision {
    Cancel,
    Wait,
    Start,
}

/// Decides whether a deferred retry still owns the capture request and whether teardown is done.
fn capture_teardown_retry_decision(
    teardown_pending: bool,
    current_generation: u64,
    retry_generation: u64,
) -> CaptureTeardownRetryDecision {
    if current_generation != retry_generation {
        CaptureTeardownRetryDecision::Cancel
    } else if teardown_pending {
        CaptureTeardownRetryDecision::Wait
    } else {
        CaptureTeardownRetryDecision::Start
    }
}

/// Clips the native foreground-window rectangle to the captured virtual desktop.
pub(super) fn focused_window_selection(
    focused_window: Option<PhysicalRect>,
    frame_bounds: PhysicalRect,
) -> Option<PhysicalRect> {
    focused_window.and_then(|target| intersect_rect(target, frame_bounds))
}

#[cfg(test)]
mod tests {
    use super::{
        CaptureTeardownRetryDecision, capture_teardown_retry_decision,
        fail_unavailable_focused_window,
    };
    use crate::{
        domain::session::{CaptureSession, CaptureSessionState},
        i18n::{Locale, UiText},
    };

    #[test]
    fn missing_focused_window_ends_session_and_allows_retry() {
        let mut session = CaptureSession::default();
        session.begin().unwrap();
        session.frames_ready().unwrap();
        let message = fail_unavailable_focused_window(&mut session, Locale::SimplifiedChinese);
        assert_eq!(
            message,
            Locale::SimplifiedChinese.text(UiText::CaptureFocusedWindowUnavailable)
        );
        assert_eq!(session.failure(), Some(message.as_str()));
        assert_eq!(session.state(), CaptureSessionState::Failed);
        session.reset().unwrap();
        session.begin().unwrap();
        assert_eq!(session.state(), CaptureSessionState::Capturing);
    }

    #[test]
    fn teardown_retry_waits_for_quiescence_and_rejects_stale_requests() {
        assert_eq!(
            capture_teardown_retry_decision(true, 8, 8),
            CaptureTeardownRetryDecision::Wait
        );
        assert_eq!(
            capture_teardown_retry_decision(false, 8, 8),
            CaptureTeardownRetryDecision::Start
        );
        assert_eq!(
            capture_teardown_retry_decision(false, 9, 8),
            CaptureTeardownRetryDecision::Cancel
        );
    }
}
