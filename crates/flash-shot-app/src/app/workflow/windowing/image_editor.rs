//! 在普通窗口内编辑图片和独立窗口截图。

use super::*;

pub(in crate::app::workflow) fn open_image_overlay(
    app: gpui::Entity<FlashShotApp>,
    bounds: PhysicalRect,
    cx: &mut gpui::App,
) {
    open_editor(app, bounds, None, cx);
}

/// 在普通窗口内编辑从 macOS 单独捕获的窗口图像。
#[cfg(target_os = "macos")]
pub(in crate::app::workflow) fn open_focused_window_editor(
    app: gpui::Entity<FlashShotApp>,
    bounds: PhysicalRect,
    width: f64,
    height: f64,
    cx: &mut gpui::App,
) {
    open_editor(app, bounds, Some((width, height)), cx);
}

fn open_editor(
    app: gpui::Entity<FlashShotApp>,
    bounds: PhysicalRect,
    window_points: Option<(f64, f64)>,
    cx: &mut gpui::App,
) {
    if app.read(cx).session.state() != CaptureSessionState::Selecting {
        return;
    }
    let Some(preview) = app.read(cx).preview.clone() else {
        return;
    };
    let operation_generation = app.read(cx).operation_generation;
    let locale = app.read(cx).settings.locale;
    let display = crate::platform::display::DisplayInfo {
        id: "opened-image".to_owned(),
        platform_id: 0,
        physical_bounds: bounds,
        work_area: bounds,
        dpi_x: 96,
        dpi_y: 96,
        scale_factor: 1.0,
        rotation: crate::platform::display::DisplayRotation::Landscape,
        bits_per_pixel: 32,
        primary: true,
    };
    #[cfg(target_os = "macos")]
    let image_scale = if window_points.is_none() {
        crate::platform::display::primary_display_metrics().0
    } else {
        1.0
    };
    #[cfg(not(target_os = "macos"))]
    let image_scale = 1.0;
    let window_size = editor_window_size(bounds, window_points, image_scale);
    let overlay_app = app.clone();
    let task = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, window_size, cx)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(locale.text(UiText::ImageEditorTitle).into()),
                ..Default::default()
            }),
            focus: true,
            show: true,
            kind: editor_window_kind(window_points),
            is_movable: true,
            is_resizable: true,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Opaque,
            window_min_size: Some(size(px(480.0), px(360.0))),
            ..Default::default()
        },
        move |window, cx| {
            let overlay = cx.new(|cx| {
                CaptureOverlay::new(
                    overlay_app,
                    display,
                    preview,
                    operation_generation,
                    false,
                    cx,
                )
            });
            overlay.read(cx).focus_handle(cx).focus(window, cx);
            overlay
        },
    );
    app.update(cx, |app, cx| {
        app.pending_window_opens += 1;
        cx.notify();
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await;
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.pending_window_opens -= 1;
                cx.notify();
            });
            if !capture_open_is_current(app.read(cx), operation_generation) {
                if let Ok(window) = result {
                    close_overlay_windows(vec![window], cx);
                }
                return;
            }
            match result {
                Ok(window) => {
                    app.update(cx, |app, _| app.overlay_windows = vec![window]);
                    // The editor requests focus through WindowOptions and its root focus handle. Avoid a
                    // second application-wide activation that could restore the settings HWND.
                    app.update(cx, |app, _| app.hide_settings_window());
                }
                Err(error) => {
                    app.update(cx, |app, cx| {
                        let message = app.settings.locale.format_template(
                            UiText::ImageEditorOpenFailed,
                            &[("error", &error.to_string())],
                        );
                        let _ = app.session.fail(message.clone());
                        app.status = message;
                        app.return_to_background();
                        cx.notify();
                    });
                    log::warn!(target: "flash_shot::image", "image_editor_open_failed error={error}");
                }
            }
        });
    })
    .detach();
}

/// Selects the initial content size for an opened image or a captured window.
fn editor_window_size(
    bounds: PhysicalRect,
    window_points: Option<(f64, f64)>,
    image_scale: f64,
) -> gpui::Size<Pixels> {
    #[cfg(target_os = "macos")]
    {
        let (width, height) = window_points.unwrap_or((
            f64::from(bounds.width()) / image_scale,
            f64::from(bounds.height()) / image_scale,
        ));
        crate::app::workflow::macos_window_capture::editor_size(width, height)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window_points, image_scale);
        pinned_size(bounds.width() as f32, bounds.height() as f32)
    }
}

fn editor_window_kind(window_points: Option<(f64, f64)>) -> WindowKind {
    if cfg!(target_os = "macos") || window_points.is_some() {
        WindowKind::Normal
    } else {
        WindowKind::PopUp
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::{PhysicalRect, WindowKind, editor_window_kind, editor_window_size};

    #[test]
    fn opened_images_use_bounded_normal_windows() {
        assert!(matches!(editor_window_kind(None), WindowKind::Normal));
        for (width, height) in [(1, 1), (3840, 2160), (300, 8000), (3456, 2234)] {
            let bounds = PhysicalRect {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            let size = editor_window_size(bounds, None, 2.0);
            assert!((480.0..=900.0).contains(&f32::from(size.width)));
            assert!((360.0..=600.0).contains(&f32::from(size.height)));
        }
    }

    #[test]
    fn focused_window_keeps_its_point_dimensions() {
        let bounds = PhysicalRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 800,
        };
        let size = editor_window_size(bounds, Some((640.0, 400.0)), 2.0);
        assert!(matches!(
            editor_window_kind(Some((640.0, 400.0))),
            WindowKind::Normal
        ));
        assert_eq!(
            (f32::from(size.width), f32::from(size.height)),
            (640.0, 400.0)
        );
    }

    #[test]
    fn opened_image_sizes_follow_display_scale() {
        let bounds = PhysicalRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 800,
        };
        let retina = editor_window_size(bounds, None, 2.0);
        let standard = editor_window_size(bounds, None, 1.0);
        assert_eq!(
            (f32::from(retina.width), f32::from(retina.height)),
            (640.0, 400.0)
        );
        assert_eq!(
            (f32::from(standard.width), f32::from(standard.height)),
            (900.0, 562.5)
        );
    }
}
