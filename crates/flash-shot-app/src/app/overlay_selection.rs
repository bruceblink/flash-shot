//! Selection coordinate and boundary helpers for the capture overlay.

use super::*;

pub(super) fn view_rect(bounds: Bounds<Pixels>) -> ViewRect {
    ViewRect {
        left: f32::from(bounds.origin.x),
        top: f32::from(bounds.origin.y),
        width: f32::from(bounds.size.width),
        height: f32::from(bounds.size.height),
    }
}

pub(super) fn local_viewport(window: &Window) -> Bounds<Pixels> {
    Bounds::new(point(px(0.0), px(0.0)), window.bounds().size)
}

pub(super) fn view_point(position: gpui::Point<Pixels>) -> ViewPoint {
    ViewPoint {
        x: f32::from(position.x),
        y: f32::from(position.y),
    }
}

pub(super) fn clamp_to_view(
    transform: PreviewTransform,
    position: gpui::Point<Pixels>,
) -> ViewPoint {
    let fitted = transform.fitted_view();
    ViewPoint {
        x: f32::from(position.x).clamp(fitted.left, fitted.right()),
        y: f32::from(position.y).clamp(fitted.top, fitted.bottom()),
    }
}

/// Uses global physical pixels for full-display overlays so off-screen Win32 client insets do not
/// shift selection edges; windowed image editors continue to use their local preview transform.
pub(super) fn selection_point_from_view_or_screen(
    transform: PreviewTransform,
    position: gpui::Point<Pixels>,
    allow_cross_display_drag: bool,
    screen_pointer: Option<PhysicalPoint>,
    selection_bounds: PhysicalRect,
) -> Option<PhysicalPoint> {
    let view = view_point(position);
    if allow_cross_display_drag {
        let display_bounds = transform.image_bounds();
        // Display transforms already produce global physical coordinates. The selection
        // bounds describe the union of displays in the same grid, not a scaled image.
        let local_point = transform.view_to_physical(clamp_to_view(transform, position));
        let screen_point = screen_pointer;
        match (screen_pointer, screen_point, local_point) {
            (Some(raw_screen), Some(screen), Some(local)) => Some(PhysicalPoint {
                // Prefer the local GPUI edge sample when the native pointer is just inside a
                // borderless client inset; keep the global point for interior/cross-display drag.
                x: if raw_screen.x >= display_bounds.left
                    && raw_screen.x < display_bounds.right
                    && (local.x == display_bounds.right
                        || raw_screen.x >= display_bounds.right.saturating_sub(8))
                {
                    local.x
                } else {
                    screen.x
                },
                y: if raw_screen.y >= display_bounds.top
                    && raw_screen.y < display_bounds.bottom
                    && (local.y == display_bounds.bottom
                        || raw_screen.y >= display_bounds.bottom.saturating_sub(8))
                {
                    local.y
                } else {
                    screen.y
                },
            }),
            (_, Some(point), None) | (None, None, Some(point)) => Some(point),
            (None, Some(point), Some(_)) => Some(point),
            (Some(_), None, Some(point)) => Some(point),
            (Some(_), None, None) => None,
            (None, None, None) => None,
        }
        .map(|point| snap_selection_pointer_to_frame_edge(point, selection_bounds))
    } else if transform.fitted_view().contains(view) {
        transform.view_to_physical(view)
    } else {
        transform.view_to_physical(clamp_to_view(transform, position))
    }
}

/// Treats the final addressable pixel as the exclusive edge when a physical drag reaches a frame border.
pub(super) fn snap_selection_pointer_to_frame_edge(
    point: PhysicalPoint,
    bounds: PhysicalRect,
) -> PhysicalPoint {
    PhysicalPoint {
        x: if point.x == bounds.right.saturating_sub(1) {
            bounds.right
        } else {
            point.x
        },
        y: if point.y == bounds.bottom.saturating_sub(1) {
            bounds.bottom
        } else {
            point.y
        },
    }
}

pub(super) fn intersect(left: PhysicalRect, right: PhysicalRect) -> Option<PhysicalRect> {
    let result = PhysicalRect {
        left: left.left.max(right.left),
        top: left.top.max(right.top),
        right: left.right.min(right.right),
        bottom: left.bottom.min(right.bottom),
    };
    (result.width() > 0 && result.height() > 0).then_some(result)
}

pub(super) fn visible_selection(
    drag: SelectionDrag,
    committed_selection: Option<PhysicalRect>,
) -> Option<PhysicalRect> {
    // The local drag retains the editing bounds after mouse-up. Prefer it so
    // switching to an annotation tool cannot make the selection frame vanish.
    drag.selection()
        .filter(|selection| selection.width() > 0 && selection.height() > 0)
        .or(committed_selection)
}

/// Limits the fast completion gesture to the platform's second left-button click.
pub(super) fn capture_double_click(click_count: usize) -> bool {
    click_count == 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_display_selection_keeps_global_pixels_in_both_directions() {
        let desktop = PhysicalRect {
            left: -2000,
            top: -1200,
            right: 2000,
            bottom: 1200,
        };
        for (display, screen, local, expected) in [
            (
                PhysicalRect {
                    left: 0,
                    top: 0,
                    right: 2000,
                    bottom: 1200,
                },
                PhysicalPoint { x: 100, y: 100 },
                point(px(50.0), px(50.0)),
                PhysicalPoint { x: 100, y: 100 },
            ),
            (
                PhysicalRect {
                    left: -2000,
                    top: -1200,
                    right: 0,
                    bottom: 0,
                },
                PhysicalPoint { x: -1800, y: -1000 },
                point(px(100.0), px(100.0)),
                PhysicalPoint { x: -1800, y: -1000 },
            ),
            (
                PhysicalRect {
                    left: 0,
                    top: 0,
                    right: 2000,
                    bottom: 1200,
                },
                PhysicalPoint { x: -1500, y: -800 },
                point(px(-10.0), px(-10.0)),
                PhysicalPoint { x: -1500, y: -800 },
            ),
        ] {
            let transform = PreviewTransform::contain(
                display,
                ViewRect {
                    left: 0.0,
                    top: 0.0,
                    width: 1000.0,
                    height: 600.0,
                },
            )
            .unwrap();
            assert_eq!(
                selection_point_from_view_or_screen(transform, local, true, Some(screen), desktop),
                Some(expected)
            );
        }
    }

    #[test]
    fn local_fallback_and_windowed_editor_use_the_preview_transform() {
        let image = PhysicalRect {
            left: -400,
            top: 100,
            right: 1600,
            bottom: 1100,
        };
        let desktop = PhysicalRect {
            left: -2400,
            top: 100,
            right: 1600,
            bottom: 1100,
        };
        let transform = PreviewTransform::contain(
            image,
            ViewRect {
                left: 0.0,
                top: 0.0,
                width: 1000.0,
                height: 500.0,
            },
        )
        .unwrap();
        let position = point(px(50.0), px(50.0));
        let expected = Some(PhysicalPoint { x: -300, y: 200 });
        assert_eq!(
            selection_point_from_view_or_screen(transform, position, true, None, desktop),
            expected
        );
        assert_eq!(
            selection_point_from_view_or_screen(
                transform,
                position,
                false,
                Some(PhysicalPoint { x: -2000, y: 0 }),
                desktop
            ),
            expected
        );
    }
}
