//! GPUI window orchestration and multi-display capture previews.

use super::*;
use crate::i18n::UiText;

// Keeps every scrolling-screenshot command on one stable row without squeezing labels.
const MANUAL_SCROLL_CONTROL_WIDTH: f32 = 520.0;
// Leaves room for the title bar, one action row, and a wrapped failure status.
const MANUAL_SCROLL_CONTROL_HEIGHT: f32 = 176.0;
const MANUAL_SCROLL_CONTROL_GAP: i32 = 12;

fn capture_open_is_current(app: &FlashShotApp, generation: u64) -> bool {
    capture_window_completion_is_current(app.operation_generation, generation, app.session.state())
}

fn capture_window_completion_is_current(
    current_generation: u64,
    requested_generation: u64,
    state: CaptureSessionState,
) -> bool {
    current_generation == requested_generation && state == CaptureSessionState::Selecting
}

#[cfg(test)]
#[test]
fn async_capture_window_completion_rejects_cancelled_or_replaced_session() {
    assert!(capture_window_completion_is_current(
        3,
        3,
        CaptureSessionState::Selecting
    ));
    assert!(!capture_window_completion_is_current(
        4,
        3,
        CaptureSessionState::Selecting
    ));
    for state in [
        CaptureSessionState::Idle,
        CaptureSessionState::Capturing,
        CaptureSessionState::Exporting,
        CaptureSessionState::Completed,
        CaptureSessionState::Cancelled,
        CaptureSessionState::Failed,
    ] {
        assert!(!capture_window_completion_is_current(3, 3, state));
    }
}

pub(super) fn open_capture_overlays(
    app: gpui::Entity<FlashShotApp>,
    displays: Vec<CapturedDisplayPreview>,
    pipeline: CapturePipelineMeasurement,
    cx: &mut gpui::App,
) {
    if app.read(cx).session.state() != CaptureSessionState::Selecting {
        return;
    }
    let operation_generation = app.read(cx).operation_generation;
    app.update(cx, |app, cx| {
        app.pending_window_opens += 1;
        cx.notify();
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        for display in displays {
            if !cx.update(|cx| capture_open_is_current(app.read(cx), operation_generation)) {
                break;
            }
            let bounds = display_window_bounds(&display.display);
            let display_id = DisplayId::new(display.display.platform_id);
            let info = display.display;
            let primary = info.primary;
            let preview = display.preview;
            let performance = cx.update(|cx| app.read(cx).performance.clone());
            let primary_pipeline = primary.then_some(pipeline);
            let result = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: None,
                        focus: primary,
                        show: true,
                        kind: WindowKind::PopUp,
                        is_movable: false,
                        is_resizable: false,
                        is_minimizable: false,
                        display_id: Some(display_id),
                        window_background: WindowBackgroundAppearance::Opaque,
                        window_min_size: None,
                        ..Default::default()
                    },
                    {
                        let app = app.clone();
                        move |window, cx| {
                            if let Some(pipeline) = primary_pipeline {
                                window.on_next_frame(move |_, _| {
                                    performance
                                        .record_capture_pipeline(pipeline.finish(Instant::now()));
                                });
                            }
                            let overlay = cx.new(|cx| {
                                CaptureOverlay::new(
                                    app,
                                    info,
                                    preview,
                                    operation_generation,
                                    true,
                                    cx,
                                )
                            });
                            if primary {
                                overlay.read(cx).focus_handle(cx).focus(window, cx);
                            }
                            overlay
                        }
                    },
                )
                .await;
            let continue_opening = cx.update(|cx| {
                if !capture_open_is_current(app.read(cx), operation_generation) {
                    if let Ok(window) = result {
                        close_overlay_windows(vec![window], cx);
                    }
                    return false;
                }
                match result {
                    Ok(window) => {
                        app.update(cx, |app, cx| {
                            app.overlay_windows.push(window);
                            cx.notify();
                        });
                        true
                    }
                    Err(error) => {
                        app.update(cx, |app, cx| {
                            let message = app.settings.locale.format_template(
                                UiText::CaptureOverlayOpenFailed,
                                &[("error", &error.to_string())],
                            );
                            app.close_capture_overlays(cx);
                            let _ = app.session.fail(message.clone());
                            app.status = message;
                            app.return_to_background();
                            cx.notify();
                        });
                        log::warn!(target: "flash_shot::overlay", "overlay_open_failed error={error}");
                        false
                    }
                }
            });
            if !continue_opening {
                break;
            }
        }
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.pending_window_opens -= 1;
                if capture_open_is_current(app, operation_generation) {
                    app.hide_settings_window();
                }
                cx.notify();
            })
        });
    })
    .detach();
}

pub(super) fn open_image_overlay(
    app: gpui::Entity<FlashShotApp>,
    bounds: PhysicalRect,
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
    let window_size = pinned_size(bounds.width() as f32, bounds.height() as f32);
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
            kind: WindowKind::PopUp,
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

pub(super) fn open_manual_scroll_control(app: gpui::Entity<FlashShotApp>, cx: &mut gpui::App) {
    if app.read(cx).manual_scroll.state() != crate::scroll::ManualScrollState::Collecting {
        return;
    }
    let control_bounds = app
        .read(cx)
        .manual_scroll_selection
        .and_then(|selection| {
            SystemDisplayProvider
                .displays()
                .ok()
                .and_then(|displays| manual_scroll_control_bounds(selection, &displays))
        })
        .map(WindowBounds::Windowed)
        .unwrap_or_else(|| {
            WindowBounds::centered(
                None,
                size(
                    px(MANUAL_SCROLL_CONTROL_WIDTH),
                    px(MANUAL_SCROLL_CONTROL_HEIGHT),
                ),
                cx,
            )
        });
    let control_app = app.clone();
    let locale = app.read(cx).settings.locale;
    let operation_generation = app.read(cx).operation_generation;
    let task = cx.open_window(
        WindowOptions {
            window_bounds: Some(control_bounds),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(locale.text(UiText::ScrollingScreenshotTitle).into()),
                ..Default::default()
            }),
            focus: true,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: true,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Opaque,
            ..Default::default()
        },
        move |window, cx| {
            let close_app = control_app.clone();
            window.on_window_should_close(cx, move |_, cx| {
                close_app.update(cx, |app, cx| {
                    if app.operation_generation == operation_generation {
                        app.manual_scroll_control_closed(cx);
                    }
                });
                true
            });
            let control = cx.new(|cx| ManualScrollControl::new(control_app, cx));
            control.read(cx).focus_handle(cx).focus(window, cx);
            control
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
            if app.read(cx).operation_generation != operation_generation
                || app.read(cx).manual_scroll.state() != crate::scroll::ManualScrollState::Collecting
            {
                if let Ok(window) = result {
                    let _ = window.update(cx, |_, window, _| window.remove_window());
                }
                return;
            }
            match result {
                Ok(window) => app.update(cx, |app, _| app.scroll_window = Some(window)),
                Err(error) => {
                    app.update(cx, |app, cx| {
                        let _ = app.manual_scroll.cancel();
                        let _ = app.manual_scroll.reset();
                        app.manual_scroll_selection = None;
                        app.manual_scroll_capture_in_flight = false;
                        app.manual_scroll_auto_capture = None;
                        app.status = app.settings.locale.format_template(
                            UiText::ScrollingControlOpenFailed,
                            &[("error", &error.to_string())],
                        );
                        app.return_to_background();
                        cx.notify();
                    });
                    log::warn!(target: "flash_shot::scroll", "manual_scroll_control_open_failed error={error}");
                }
            }
        });
    }).detach();
}

/// Places the movable scroll controller beside the selected viewport when its display is known.
///
/// The controller must stay out of the captured pixels; otherwise a later frame could contain
/// the controls instead of the page that the user scrolled.
pub(super) fn manual_scroll_control_bounds(
    selection: PhysicalRect,
    displays: &[crate::platform::display::DisplayInfo],
) -> Option<Bounds<Pixels>> {
    let target = scroll_control_display(selection, displays)?;
    let scale = target.scale_factor.max(1.0);
    let width = (MANUAL_SCROLL_CONTROL_WIDTH * scale).round() as i32;
    let height = (MANUAL_SCROLL_CONTROL_HEIGHT * scale).round() as i32;
    let bounds = manual_scroll_control_rect(selection, target.work_area, width, height);

    Some(Bounds::new(
        point(
            px(bounds.left as f32 / scale),
            px(bounds.top as f32 / scale),
        ),
        size(
            px(bounds.width() as f32 / scale),
            px(bounds.height() as f32 / scale),
        ),
    ))
}

/// Chooses the display containing the selection center, falling back to the largest overlap.
fn scroll_control_display(
    selection: PhysicalRect,
    displays: &[crate::platform::display::DisplayInfo],
) -> Option<&crate::platform::display::DisplayInfo> {
    let center = PhysicalPoint {
        x: selection.left + selection.width() as i32 / 2,
        y: selection.top + selection.height() as i32 / 2,
    };
    displays
        .iter()
        .find(|display| display.work_area.contains(center))
        .or_else(|| {
            displays
                .iter()
                .max_by_key(|display| rect_overlap_area(selection, display.work_area))
        })
}

/// Picks the nearest work-area-clamped control position with the least selected-pixel overlap.
pub(super) fn manual_scroll_control_rect(
    selection: PhysicalRect,
    work_area: PhysicalRect,
    requested_width: i32,
    requested_height: i32,
) -> PhysicalRect {
    let width = requested_width.clamp(1, work_area.width() as i32);
    let height = requested_height.clamp(1, work_area.height() as i32);
    let centered_x = selection.left + (selection.width() as i32 - width) / 2;
    let centered_y = selection.top + (selection.height() as i32 - height) / 2;
    let candidates = [
        PhysicalPoint {
            x: centered_x,
            y: selection.bottom.saturating_add(MANUAL_SCROLL_CONTROL_GAP),
        },
        PhysicalPoint {
            x: centered_x,
            y: selection
                .top
                .saturating_sub(height + MANUAL_SCROLL_CONTROL_GAP),
        },
        PhysicalPoint {
            x: selection.right.saturating_add(MANUAL_SCROLL_CONTROL_GAP),
            y: centered_y,
        },
        PhysicalPoint {
            x: selection
                .left
                .saturating_sub(width + MANUAL_SCROLL_CONTROL_GAP),
            y: centered_y,
        },
    ];

    candidates
        .into_iter()
        .map(|origin| clamp_scroll_control_rect(origin, work_area, width, height))
        .min_by_key(|candidate| rect_overlap_area(*candidate, selection))
        .expect("manual scroll control has placement candidates")
}

/// Keeps a controller fully inside the target display's work area, excluding taskbar space.
fn clamp_scroll_control_rect(
    origin: PhysicalPoint,
    work_area: PhysicalRect,
    width: i32,
    height: i32,
) -> PhysicalRect {
    let max_left = work_area.right.saturating_sub(width).max(work_area.left);
    let max_top = work_area.bottom.saturating_sub(height).max(work_area.top);
    let left = origin.x.clamp(work_area.left, max_left);
    let top = origin.y.clamp(work_area.top, max_top);
    PhysicalRect {
        left,
        top,
        right: left.saturating_add(width),
        bottom: top.saturating_add(height),
    }
}

/// Returns the shared physical-pixel area used to rank control positions and displays.
fn rect_overlap_area(left: PhysicalRect, right: PhysicalRect) -> i64 {
    let width = left
        .right
        .min(right.right)
        .saturating_sub(left.left.max(right.left));
    let height = left
        .bottom
        .min(right.bottom)
        .saturating_sub(left.top.max(right.top));
    i64::from(width.max(0)) * i64::from(height.max(0))
}

pub(super) fn close_overlay_windows(
    windows: Vec<gpui::WindowHandle<CaptureOverlay>>,
    cx: &mut gpui::App,
) {
    for window in windows {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
}

/// Extracts the HWND of a GPUI window for the small set of native visibility controls.
pub(super) fn native_window_handle(window: &gpui::Window) -> Option<isize> {
    HasWindowHandle::window_handle(window)
        .ok()
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        })
}

pub(super) struct CapturedDesktopPreview {
    pub(super) capture: crate::platform::capture::VirtualDesktopCapture,
    pub(super) workspace_preview: crate::app::render_image::CaptureRenderImage,
    pub(super) displays: Vec<CapturedDisplayPreview>,
    pub(super) render_upload_copy_count: u32,
}

#[derive(Clone, Copy)]
pub(super) struct CapturePipelineMeasurement {
    pub(super) started_at: Instant,
    pub(super) frame_ready_at: Instant,
    pub(super) platform_capture: std::time::Duration,
    pub(super) display_count: usize,
    pub(super) frame_width: u32,
    pub(super) frame_height: u32,
    pub(super) capture_cpu_copy_count: u32,
    pub(super) render_upload_copy_count: u32,
    pub(super) overlay_image_count: usize,
    pub(super) overlay_upload_bytes: usize,
    pub(super) workspace_upload_bytes: usize,
}

impl CapturePipelineMeasurement {
    fn finish(self, overlay_frame_at: Instant) -> CapturePipelineSample {
        CapturePipelineSample {
            shortcut_to_frame_ready: self.frame_ready_at.duration_since(self.started_at),
            shortcut_to_overlay_frame: overlay_frame_at.duration_since(self.started_at),
            platform_capture: self.platform_capture,
            display_count: self.display_count,
            frame_width: self.frame_width,
            frame_height: self.frame_height,
            capture_cpu_copy_count: self.capture_cpu_copy_count,
            render_upload_copy_count: self.render_upload_copy_count,
            overlay_image_count: self.overlay_image_count,
            overlay_upload_bytes: self.overlay_upload_bytes,
            workspace_upload_bytes: self.workspace_upload_bytes,
        }
    }
}

pub(super) struct CapturedDisplayPreview {
    pub(super) display: crate::platform::display::DisplayInfo,
    pub(super) preview: Arc<RenderImage>,
    pub(super) upload_bytes: usize,
}

pub(super) fn capture_virtual_desktop_preview(
    include_cursor: bool,
) -> std::io::Result<CapturedDesktopPreview> {
    let display_captures = capture_displays_with_options(CaptureOptions { include_cursor })?;
    let frame = compose_captured_displays(&display_captures)?;
    let displays = display_captures
        .into_iter()
        .map(|capture| {
            let preview = render_image_from_capture(&capture.frame)?;
            Ok(CapturedDisplayPreview {
                display: capture.display,
                preview: preview.image,
                upload_bytes: preview.upload_bytes,
            })
        })
        .collect::<std::io::Result<Vec<_>>>()?;
    let workspace_preview = if displays.len() == 1 {
        // The main workspace and the only overlay show identical pixels. Reuse
        // the decoded image instead of allocating and uploading it a second time.
        crate::app::render_image::CaptureRenderImage {
            image: displays[0].preview.clone(),
            upload_bytes: 0,
        }
    } else {
        render_image_from_capture(&frame)?
    };
    let render_upload_copy_count =
        displays.len() as u32 + u32::from(workspace_preview.upload_bytes != 0);
    Ok(CapturedDesktopPreview {
        capture: crate::platform::capture::VirtualDesktopCapture {
            display_count: displays.len(),
            frame,
        },
        workspace_preview,
        displays,
        render_upload_copy_count,
    })
}

pub(super) fn capture_virtual_desktop_frame(include_cursor: bool) -> std::io::Result<CaptureFrame> {
    let display_captures = capture_displays_with_options(CaptureOptions { include_cursor })?;
    compose_captured_displays(&display_captures)
}

pub(super) fn compose_captured_displays(
    display_captures: &[DisplayCapture],
) -> std::io::Result<CaptureFrame> {
    match display_captures {
        [capture] => Ok(capture.frame.clone()),
        captures => compose_virtual_desktop(captures),
    }
}

pub(super) fn display_window_bounds(
    display: &crate::platform::display::DisplayInfo,
) -> Bounds<Pixels> {
    let scale = display.scale_factor.max(1.0);
    // GPUI 的 macOS 后端在指定 display_id 时将窗口原点解释为该屏局部坐标。
    // Windows 使用全局坐标，保留其原有定位方式。
    #[cfg(target_os = "macos")]
    let origin = point(px(0.0), px(0.0));
    #[cfg(not(target_os = "macos"))]
    let origin = point(
        px(display.physical_bounds.left as f32 / scale),
        px(display.physical_bounds.top as f32 / scale),
    );
    Bounds::new(
        origin,
        size(
            px(display.physical_bounds.width() as f32 / scale),
            px(display.physical_bounds.height() as f32 / scale),
        ),
    )
}
