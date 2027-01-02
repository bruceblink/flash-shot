//! 截图启动、延时、重试及结果处理。

use super::*;

#[cfg(target_os = "macos")]
pub(super) fn finish_user_stop(
    session: &mut crate::domain::session::CaptureSession,
    error: &std::io::Error,
) -> bool {
    error
        .get_ref()
        .is_some_and(|cause| cause.is::<flash_shot_infra_macos::CaptureStoppedByUser>())
        && session.cancel().and_then(|()| session.reset()).is_ok()
}

impl FlashShotApp {
    pub(super) fn start_capture_with_options(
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
    pub(super) fn defer_capture_until_teardown(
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
    pub(in crate::app::workflow) fn capture_export_operations_idle(&self) -> bool {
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
    pub(super) fn capture_restart_operations_idle(&self) -> bool {
        self.capture_export_operations_idle() && !self.manual_scroll_finish_in_flight
    }

    /// Clears a replaceable finished selection before a fresh capture request starts.
    ///
    /// A second screenshot shortcut should discard an editable or terminal overlay and immediately
    /// start over. It must not interrupt the short capture/upload phase or an export that already
    /// owns the selected pixels.
    pub(super) fn prepare_capture_restart(&mut self, cx: &mut Context<Self>) -> bool {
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

    pub(super) fn advance_delayed_capture(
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

    pub(super) fn start_capture_immediately(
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
        self.prepare_capture_state();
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
            crate::app::workflow::macos_window_capture::start(self, generation, cx);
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

    pub(super) fn finish_capture(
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
                if !self.apply_capture_preselection(
                    preselect_full_screen,
                    preselect_focused_window,
                    focused_window,
                    frame_bounds,
                    cx,
                ) {
                    return;
                }
                let app = cx.entity();
                cx.defer(move |cx| open_capture_overlays(app, capture.displays, pipeline, cx));
            }
            #[cfg(target_os = "macos")]
            Err(error) if finish_user_stop(&mut self.session, &error) => {
                self.status = self.settings.locale.text(UiText::CaptureStopped).to_owned();
                self.return_to_background();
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
}
