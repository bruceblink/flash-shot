//! 新截图会话开始时清理上一次编辑和后台任务状态。

use super::*;

impl FlashShotApp {
    /// 会话已进入 Capturing 后，清除旧帧和旧任务的结果。
    pub(super) fn prepare_capture_state(&mut self) {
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
    }
}
