//! 截图会话重置和应用退出。

use super::*;

impl FlashShotApp {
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
}
