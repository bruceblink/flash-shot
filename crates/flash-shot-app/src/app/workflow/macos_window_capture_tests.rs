//! 单窗口采集路由和编辑会话测试，不访问系统窗口。

use super::{CaptureFrame, CaptureOptions, capture_target, initialize_session};
use flash_shot_domain::domain::{geometry::PhysicalRect, session::CaptureSession};
use flash_shot_infra_macos::WindowTarget;
use flash_shot_platform::capture::PixelFormat;
use std::{cell::Cell, io, time::Duration};

fn target() -> WindowTarget {
    WindowTarget {
        window_id: 12,
        owner_pid: 34,
        x: -100.0,
        y: 50.0,
        width: 2.0,
        height: 1.0,
    }
}

fn frame() -> CaptureFrame {
    CaptureFrame {
        bounds: PhysicalRect {
            left: 0,
            top: 0,
            right: 4,
            bottom: 2,
        },
        width: 4,
        height: 2,
        stride: 16,
        format: PixelFormat::Bgra8,
        pixels: vec![255; 32].into(),
        capture_duration: Duration::ZERO,
        cpu_copy_count: 0,
    }
}

#[test]
fn missing_or_failed_resolution_never_captures() {
    let called = Cell::new(false);
    for failure in [false, true] {
        let result = capture_target(
            || {
                if failure {
                    Err(io::Error::from(io::ErrorKind::PermissionDenied))
                } else {
                    Ok(None)
                }
            },
            |_, _| {
                called.set(true);
                Ok(frame())
            },
            CaptureOptions::default(),
        );
        assert_eq!(result.is_err(), failure);
        assert!(!called.get());
    }
}

#[test]
fn captures_only_the_resolved_target_and_forwards_cursor() {
    let calls = Cell::new(0);
    let result = capture_target(
        || Ok(Some(target())),
        |actual, options| {
            calls.set(calls.get() + 1);
            assert_eq!(actual, target());
            assert!(options.include_cursor);
            Ok(frame())
        },
        CaptureOptions {
            include_cursor: true,
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(calls.get(), 1);
    assert_eq!(result.0, target());
    assert_eq!(result.1.bounds, frame().bounds);
}

#[test]
fn capture_failure_is_returned_without_fallback() {
    let calls = Cell::new(0);
    let result = capture_target(
        || Ok(Some(target())),
        |_, _| {
            calls.set(calls.get() + 1);
            Err(io::Error::from(io::ErrorKind::NotFound))
        },
        CaptureOptions::default(),
    );
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(calls.get(), 1);
}

#[test]
fn local_frame_bounds_match_selection_and_annotation_canvas() {
    let bounds = frame().bounds;
    let mut session = CaptureSession::default();
    session.begin().unwrap();
    let document = initialize_session(&mut session, bounds).unwrap();
    assert_eq!((bounds.left, bounds.top), (0, 0));
    assert_eq!(session.selection(), Some(bounds));
    assert_eq!(document.canvas_bounds(), bounds);
}
