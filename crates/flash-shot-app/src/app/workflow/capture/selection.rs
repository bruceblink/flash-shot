//! 选区、标注和鼠标输入处理。

use super::*;

impl FlashShotApp {
    /// 预选全屏或窗口。失败时保留错误状态并停止打开覆盖层。
    pub(super) fn apply_capture_preselection(
        &mut self,
        preselect_full_screen: bool,
        preselect_focused_window: bool,
        focused_window: Option<PhysicalRect>,
        frame_bounds: PhysicalRect,
        cx: &mut Context<Self>,
    ) -> bool {
        if preselect_full_screen {
            if let Err(error) = self.session.select(frame_bounds) {
                self.status = localized_error_status(
                    self.settings.locale,
                    crate::i18n::UiText::CaptureSessionOperationFailed,
                    error,
                );
                cx.notify();
                return false;
            }
            self.selection_drag.select(frame_bounds);
        } else if preselect_focused_window {
            let Some(selection) = focused_window_selection(focused_window, frame_bounds) else {
                self.status =
                    fail_unavailable_focused_window(&mut self.session, self.settings.locale);
                // Mac 菜单栏模式下显示设置窗口，确保用户能看到失败原因。
                #[cfg(target_os = "macos")]
                self.show_settings_window(cx);
                #[cfg(not(target_os = "macos"))]
                self.return_to_background();
                cx.notify();
                return false;
            };
            if let Err(error) = self.session.select(selection) {
                self.status = localized_error_status(
                    self.settings.locale,
                    crate::i18n::UiText::CaptureSessionOperationFailed,
                    error,
                );
                cx.notify();
                return false;
            }
            self.selection_drag.select(selection);
            self.status =
                focused_window_status(self.settings.locale, selection.width(), selection.height());
        }
        true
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
