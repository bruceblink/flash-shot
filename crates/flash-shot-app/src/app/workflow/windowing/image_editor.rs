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
    let window_size = window_points
        .map(|(width, height)| {
            crate::app::workflow::macos_window_capture::editor_size(width, height)
        })
        .unwrap_or_else(|| pinned_size(bounds.width() as f32, bounds.height() as f32));
    #[cfg(not(target_os = "macos"))]
    let window_size = {
        let _ = window_points;
        pinned_size(bounds.width() as f32, bounds.height() as f32)
    };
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
            kind: if window_points.is_some() {
                WindowKind::Normal
            } else {
                WindowKind::PopUp
            },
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
