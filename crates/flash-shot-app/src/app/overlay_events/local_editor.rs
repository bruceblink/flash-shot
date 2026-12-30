//! 本地图片编辑器的操作范围。

use super::{
    ObjectFit, PhysicalPoint, PhysicalRect, Pixels, PreviewTransform, SecondaryAction,
    WorkspaceInlineAction, selection_point_from_view_or_screen,
};
use gpui::Point;

/// Windowed editors use the same centered image rectangle as the selection transform.
pub(in crate::app::overlay) fn preview_fit(windowed: bool) -> ObjectFit {
    if windowed {
        ObjectFit::Contain
    } else {
        ObjectFit::Fill
    }
}

/// Resolves the first pointer sample before a selection gesture begins.
pub(in crate::app::overlay) fn selection_start_point(
    transform: PreviewTransform,
    position: Point<Pixels>,
    allow_cross_display_drag: bool,
    screen_pointer: Option<PhysicalPoint>,
    bounds: PhysicalRect,
) -> Option<PhysicalPoint> {
    if !allow_cross_display_drag
        && !transform
            .fitted_view()
            .contains(super::view_point(position))
    {
        return None;
    }
    selection_point_from_view_or_screen(
        transform,
        position,
        allow_cross_display_drag,
        screen_pointer,
        bounds,
    )
}

/// Determines whether a move belongs to a selection gesture in this overlay.
pub(in crate::app::overlay) fn selection_drag_allowed(
    dragging: bool,
    allow_cross_display_drag: bool,
    selection_started: bool,
) -> bool {
    dragging && (allow_cross_display_drag || selection_started)
}

/// 本地图片编辑器不支持依赖桌面坐标的操作。
pub(in crate::app::overlay) fn secondary_action_available(
    action: SecondaryAction,
    local: bool,
) -> bool {
    !local
        || !matches!(
            action,
            SecondaryAction::ScrollShot
                | SecondaryAction::RecordArea
                | SecondaryAction::RecordWindow
        )
}

pub(in crate::app::overlay) fn inline_action_available(
    action: WorkspaceInlineAction,
    local: bool,
) -> bool {
    !local
        || !matches!(
            action,
            WorkspaceInlineAction::Scroll
                | WorkspaceInlineAction::RecordArea
                | WorkspaceInlineAction::RecordWindow
        )
}

#[cfg(test)]
mod local_editor_tests {
    use super::super::ViewRect;
    use super::{
        PhysicalPoint, PhysicalRect, PreviewTransform, SecondaryAction, WorkspaceInlineAction,
        inline_action_available, preview_fit, secondary_action_available, selection_drag_allowed,
        selection_start_point,
    };
    use gpui::{Bounds, DevicePixels, point, px, size};

    #[test]
    fn preview_paint_bounds_match_the_selection_transform() {
        for (width, height, view_width, view_height) in [
            (1600, 400, 600.0, 400.0),
            (400, 1600, 600.0, 400.0),
            (2880, 1800, 900.0, 600.0),
            (800, 600, 400.0, 300.0),
        ] {
            let image = PhysicalRect {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            let transform = PreviewTransform::contain(
                image,
                ViewRect {
                    left: 0.0,
                    top: 0.0,
                    width: view_width,
                    height: view_height,
                },
            )
            .unwrap();
            let painted = preview_fit(true).get_bounds(
                Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(view_width), px(view_height)),
                ),
                size(DevicePixels(width), DevicePixels(height)),
            );
            let fitted = transform.fitted_view();
            for (actual, expected) in [
                (f32::from(painted.origin.x), fitted.left),
                (f32::from(painted.origin.y), fitted.top),
                (f32::from(painted.size.width), fitted.width),
                (f32::from(painted.size.height), fitted.height),
            ] {
                assert!(
                    (actual - expected).abs() < 0.01,
                    "{width}x{height}: {actual} != {expected}"
                );
            }
            let quarter = point(
                painted.origin.x + painted.size.width / 4.0,
                painted.origin.y + painted.size.height / 4.0,
            );
            let expected = PhysicalPoint {
                x: width / 4,
                y: height / 4,
            };
            assert_eq!(
                selection_start_point(transform, quarter, false, None, image),
                Some(expected)
            );
            assert_eq!(
                transform.view_to_pixel(super::super::view_point(quarter)),
                Some(expected)
            );
        }
    }

    #[test]
    fn cross_display_preview_and_pointer_keep_their_existing_coordinates() {
        let bounds = PhysicalRect {
            left: -800,
            top: 0,
            right: 800,
            bottom: 400,
        };
        let viewport = Bounds::new(point(px(0.0), px(0.0)), size(px(600.0), px(400.0)));
        assert_eq!(
            preview_fit(false).get_bounds(viewport, size(DevicePixels(1600), DevicePixels(400))),
            viewport
        );
        let transform =
            PreviewTransform::contain(bounds, super::super::view_rect(viewport)).unwrap();
        let screen = PhysicalPoint { x: 700, y: 100 };
        assert_eq!(
            selection_start_point(
                transform,
                point(px(300.0), px(20.0)),
                true,
                Some(screen),
                bounds
            ),
            Some(screen)
        );
    }

    #[test]
    fn local_selection_cannot_start_in_letterbox() {
        let bounds = PhysicalRect {
            left: 0,
            top: 0,
            right: 1600,
            bottom: 400,
        };
        let transform = PreviewTransform::contain(
            bounds,
            ViewRect {
                left: 0.0,
                top: 0.0,
                width: 600.0,
                height: 400.0,
            },
        )
        .unwrap();
        assert_eq!(
            selection_start_point(transform, point(px(300.0), px(20.0)), false, None, bounds),
            None
        );
        assert_eq!(
            selection_start_point(transform, point(px(300.0), px(200.0)), false, None, bounds),
            Some(PhysicalPoint { x: 800, y: 200 })
        );
    }

    #[test]
    fn local_drags_require_a_started_gesture_but_cross_display_drags_do_not() {
        assert!(!selection_drag_allowed(false, false, false));
        assert!(!selection_drag_allowed(true, false, false));
        assert!(selection_drag_allowed(true, false, true));
        assert!(selection_drag_allowed(true, true, false));
        assert!(!selection_drag_allowed(false, true, true));
    }

    #[test]
    fn started_local_drag_clamps_to_the_image_edge() {
        let bounds = PhysicalRect {
            left: 0,
            top: 0,
            right: 1600,
            bottom: 400,
        };
        let transform = PreviewTransform::contain(
            bounds,
            ViewRect {
                left: 0.0,
                top: 0.0,
                width: 600.0,
                height: 400.0,
            },
        )
        .unwrap();
        assert_eq!(
            super::selection_point_from_view_or_screen(
                transform,
                point(px(700.0), px(20.0)),
                false,
                None,
                bounds,
            ),
            Some(PhysicalPoint { x: 1600, y: 0 })
        );
    }

    #[test]
    fn desktop_actions_are_hidden_only_in_local_editors() {
        for action in [
            SecondaryAction::ScrollShot,
            SecondaryAction::RecordArea,
            SecondaryAction::RecordWindow,
        ] {
            assert!(!secondary_action_available(action, true));
            assert!(secondary_action_available(action, false));
        }
        for action in [
            WorkspaceInlineAction::Scroll,
            WorkspaceInlineAction::RecordArea,
            WorkspaceInlineAction::RecordWindow,
        ] {
            assert!(!inline_action_available(action, true));
            assert!(inline_action_available(action, false));
        }
        for action in [
            SecondaryAction::SaveAnnotations,
            SecondaryAction::QuickSave,
            SecondaryAction::Ocr,
        ] {
            assert!(secondary_action_available(action, true));
        }
        assert!(inline_action_available(WorkspaceInlineAction::Ocr, true));
    }
}
