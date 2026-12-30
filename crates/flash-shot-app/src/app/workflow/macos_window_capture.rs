//! macOS 独立窗口截图的尺寸和失败处理。

use super::*;
use gpui::{Pixels, Size, px, size};
use std::io;

/// 以窗口点尺寸决定初始编辑器大小，保留标题栏和桌面空间。
pub(super) fn editor_size(width: f64, height: f64) -> Size<Pixels> {
    let scale = (900.0 / width).min(600.0 / height).min(1.0);
    size(
        px((width * scale).max(480.0) as f32),
        px((height * scale).max(360.0) as f32),
    )
}

fn missing_target(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound
}

/// 隐藏设置窗口后获取焦点。找不到窗口时不请求桌面截图。
pub(super) fn start(app: &mut FlashShotApp, generation: u64, cx: &mut Context<FlashShotApp>) {
    let include_cursor = app.include_cursor;
    cx.spawn(move |this: WeakEntity<FlashShotApp>, cx: &mut AsyncApp| {
        let mut cx = cx.clone();
        async move {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let result = cx
                .background_executor()
                .spawn(async move {
                    let Some((target, frame)) = capture_target(
                        SystemWindowInspector::focused_capture_target,
                        flash_shot_infra_macos::capture_window,
                        CaptureOptions { include_cursor },
                    )?
                    else {
                        return Ok(None);
                    };
                    let preview = render_image_from_capture(&frame)?.image;
                    Ok(Some((target, frame, preview)))
                })
                .await;
            if let Some(this) = this.upgrade() {
                this.update(&mut cx, |app, cx| finish(app, generation, result, cx));
            }
        }
    })
    .detach();
}

type WindowCapture = (
    flash_shot_infra_macos::WindowTarget,
    CaptureFrame,
    Arc<RenderImage>,
);

/// 先解析唯一目标，再调用单窗口采集。缺少目标或采集失败时直接返回。
fn capture_target(
    resolve: impl FnOnce() -> io::Result<Option<flash_shot_infra_macos::WindowTarget>>,
    capture: impl FnOnce(
        flash_shot_infra_macos::WindowTarget,
        CaptureOptions,
    ) -> io::Result<CaptureFrame>,
    options: CaptureOptions,
) -> io::Result<Option<(flash_shot_infra_macos::WindowTarget, CaptureFrame)>> {
    let Some(target) = resolve()? else {
        return Ok(None);
    };
    let frame = capture(target, options)?;
    Ok(Some((target, frame)))
}

/// 从捕获状态进入选区状态，标注画布与选区使用相同的窗口本地边界。
fn initialize_session(
    session: &mut crate::domain::session::CaptureSession,
    bounds: PhysicalRect,
) -> io::Result<AnnotationDocument> {
    let document = AnnotationDocument::new(bounds).map_err(io::Error::other)?;
    session.frames_ready().map_err(io::Error::other)?;
    session.select(bounds).map_err(io::Error::other)?;
    Ok(document)
}

/// 只接受本次截图结果，使用窗口本地坐标初始化编辑器。
fn finish(
    app: &mut FlashShotApp,
    generation: u64,
    result: io::Result<Option<WindowCapture>>,
    cx: &mut Context<FlashShotApp>,
) {
    if !is_current_operation(app.operation_generation, generation)
        || app.session.state() != CaptureSessionState::Capturing
    {
        return;
    }
    let result = match result {
        Err(error) if missing_target(&error) => Ok(None),
        other => other,
    };
    let (target, frame, preview) = match result {
        Ok(Some(capture)) => capture,
        Ok(None) => {
            app.status =
                capture::fail_unavailable_focused_window(&mut app.session, app.settings.locale);
            app.show_settings_window(cx);
            cx.notify();
            return;
        }
        Err(error) => {
            app.status = capture::macos_capture_failure_status(app.settings.locale, &error);
            let _ = app.session.fail(app.status.clone());
            log::warn!(target: "flash_shot::capture", "focused_window_capture_failed error={error}");
            app.show_settings_window(cx);
            cx.notify();
            return;
        }
    };
    let bounds = frame.bounds;
    let initialized = initialize_session(&mut app.session, bounds);
    let document = match initialized {
        Ok(document) => document,
        Err(error) => {
            app.status = localized_error_status(
                app.settings.locale,
                crate::i18n::UiText::CaptureFailed,
                error,
            );
            let _ = app.session.fail(app.status.clone());
            app.show_settings_window(cx);
            cx.notify();
            return;
        }
    };
    app.history_source = crate::history::HistorySource::Selection;
    app.frame = Some(frame);
    app.preview = Some(preview);
    app.annotation_document = Some(document);
    app.next_annotation_id = 1;
    app.next_sequence_number = 1;
    app.selection_drag.select(bounds);
    app.status = focused_window_status(app.settings.locale, bounds.width(), bounds.height());
    let entity = cx.entity();
    cx.defer(move |cx| {
        open_focused_window_editor(entity, bounds, target.width, target.height, cx);
    });
    cx.notify();
}

#[cfg(test)]
#[path = "macos_window_capture_tests.rs"]
mod route_tests;

#[cfg(test)]
mod tests {
    use super::{editor_size, missing_target};
    use std::io;

    #[test]
    fn retina_and_large_windows_fit_the_editor_limits() {
        let size = editor_size(1728.0, 1117.0);
        assert!(f32::from(size.width) <= 900.0);
        assert!(f32::from(size.height) <= 600.0);
        let small = editor_size(640.0, 400.0);
        assert_eq!(f32::from(small.width), 640.0);
        assert_eq!(f32::from(small.height), 400.0);
    }

    #[test]
    fn only_missing_windows_are_reported_as_unavailable() {
        assert!(missing_target(&io::Error::from(io::ErrorKind::NotFound)));
        assert!(!missing_target(&io::Error::from(
            io::ErrorKind::PermissionDenied
        )));
        assert!(!missing_target(&io::Error::from(io::ErrorKind::WouldBlock)));
    }
}
