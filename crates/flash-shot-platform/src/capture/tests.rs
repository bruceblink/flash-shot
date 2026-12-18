use super::*;
use crate::display::DisplayRotation;
use std::cell::Cell;

fn rect(x: i32, y: i32, w: i32, h: i32) -> PhysicalRect {
    PhysicalRect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

fn display(id: &str, bounds: PhysicalRect) -> DisplayInfo {
    DisplayInfo {
        id: id.into(),
        platform_id: 0,
        physical_bounds: bounds,
        work_area: bounds,
        dpi_x: 96,
        dpi_y: 96,
        scale_factor: 1.0,
        rotation: DisplayRotation::Landscape,
        bits_per_pixel: 32,
        primary: false,
    }
}

fn frame(bounds: PhysicalRect, color: [u8; 4]) -> CaptureFrame {
    let width = bounds.width();
    let height = bounds.height();
    CaptureFrame {
        bounds,
        width,
        height,
        stride: width as usize * 4,
        format: PixelFormat::Bgra8,
        pixels: color.repeat(width as usize * height as usize).into(),
        capture_duration: Duration::ZERO,
        cpu_copy_count: 1,
    }
}

struct Provider {
    displays: Vec<DisplayInfo>,
    calls: Cell<usize>,
}
impl Provider {
    fn new(displays: Vec<DisplayInfo>) -> Self {
        Self {
            displays,
            calls: Cell::new(0),
        }
    }
}
impl DisplayProvider for Provider {
    fn displays(&self) -> io::Result<Vec<DisplayInfo>> {
        self.calls.set(self.calls.get() + 1);
        Ok(self.displays.clone())
    }
}

#[derive(Default)]
struct Backend {
    calls: Cell<usize>,
    cursor: Cell<bool>,
}
impl CaptureBackend for Backend {
    fn capture(&self, bounds: PhysicalRect) -> io::Result<CaptureFrame> {
        self.capture_with_options(bounds, CaptureOptions::default())
    }
    fn capture_with_options(
        &self,
        bounds: PhysicalRect,
        options: CaptureOptions,
    ) -> io::Result<CaptureFrame> {
        self.calls.set(self.calls.get() + 1);
        self.cursor.set(options.include_cursor);
        Ok(frame(bounds, [1, 2, 3, 255]))
    }
}

#[test]
fn ordered_capture_preserves_negative_coordinates_and_cursor_option() {
    let provider = Provider::new(vec![
        display("b", rect(-2, -1, 2, 1)),
        display("right", rect(2, 0, 1, 1)),
        display("a", rect(-2, -1, 2, 1)),
    ]);
    let backend = Backend::default();
    let captures = capture_displays_with_options(
        &provider,
        &backend,
        CaptureOptions {
            include_cursor: true,
        },
        || false,
    )
    .unwrap();
    assert_eq!(
        captures
            .iter()
            .map(|c| c.display.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b", "right"]
    );
    assert_eq!(captures[0].frame.bounds, rect(-2, -1, 2, 1));
    assert_eq!(backend.calls.get(), 3);
    assert!(backend.cursor.get());
    let default_frames = capture_displays_with(&provider, &backend).unwrap();
    assert_eq!(default_frames.len(), 3);
    assert!(!backend.cursor.get());
}

#[test]
fn cancel_before_enumeration_or_after_native_call_returns_no_partial_frames() {
    let provider = Provider::new(vec![
        display("a", rect(0, 0, 1, 1)),
        display("b", rect(1, 0, 1, 1)),
    ]);
    let backend = Backend::default();
    assert_eq!(
        capture_displays_with_options(&provider, &backend, CaptureOptions::default(), || true)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(provider.calls.get(), 0);
    assert_eq!(backend.calls.get(), 0);
    assert_eq!(
        capture_displays_with_options(&provider, &backend, CaptureOptions::default(), || backend
            .calls
            .get()
            > 0)
        .unwrap_err()
        .kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(provider.calls.get(), 1);
    assert_eq!(backend.calls.get(), 1);
}

#[test]
fn rejects_invalid_extent_before_capture_and_unrepresentable_union() {
    let invalid = Provider::new(vec![
        display("valid", rect(0, 0, 1, 1)),
        display("invalid", rect(1, 1, -1, 1)),
    ]);
    let backend = Backend::default();
    assert_eq!(
        capture_displays_with(&invalid, &backend)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(backend.calls.get(), 0);
    let separated = [
        display("left", rect(i32::MIN, 0, 1, 1)),
        display("right", rect(i32::MAX - 1, 0, 1, 1)),
    ];
    assert_eq!(
        virtual_desktop_bounds(&separated).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn malformed_frame_with_correct_bounds_is_rejected_before_composition() {
    struct WrongDimensions;
    impl CaptureBackend for WrongDimensions {
        fn capture(&self, bounds: PhysicalRect) -> io::Result<CaptureFrame> {
            let mut result = frame(rect(0, 0, 1, 1), [1, 2, 3, 255]);
            result.bounds = bounds;
            assert!(result.validate().is_ok());
            Ok(result)
        }
    }
    let display = display("a", rect(-2, -1, 2, 1));
    let provider = Provider::new(vec![display.clone()]);
    assert_eq!(
        capture_displays_with(&provider, &WrongDimensions)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    let malformed = DisplayCapture {
        frame: WrongDimensions.capture(display.physical_bounds).unwrap(),
        display,
    };
    assert_eq!(
        compose_virtual_desktop(&[malformed]).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn composition_uses_physical_offsets_and_ignores_source_row_padding() {
    let upper = rect(0, -1, 1, 2);
    let lower = rect(-1, 1, 2, 1);
    let mut padded = frame(upper, [1, 2, 3, 255]);
    padded.stride = 8;
    padded.pixels = Arc::from([1, 2, 3, 255, 99, 99, 99, 99, 4, 5, 6, 255, 99, 99, 99, 99]);
    let captures = [
        DisplayCapture {
            display: display("upper", upper),
            frame: padded,
        },
        DisplayCapture {
            display: display("lower", lower),
            frame: frame(lower, [7, 8, 9, 255]),
        },
    ];
    let composed = compose_virtual_desktop(&captures).unwrap();
    assert_eq!(composed.bounds, rect(-1, -1, 2, 3));
    assert_eq!(composed.stride, 8);
    assert_eq!(
        &*composed.pixels,
        &[
            0, 0, 0, 0, 1, 2, 3, 255, 0, 0, 0, 0, 4, 5, 6, 255, 7, 8, 9, 255, 7, 8, 9, 255
        ]
    );
    assert_eq!(composed.cpu_copy_count, 3);
}

#[test]
fn backend_errors_and_unsupported_cursor_are_not_hidden() {
    struct Failed;
    impl CaptureBackend for Failed {
        fn capture(&self, _: PhysicalRect) -> io::Result<CaptureFrame> {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "fixture denied",
            ))
        }
    }
    let provider = Provider::new(vec![display("a", rect(0, 0, 1, 1))]);
    let err = capture_displays_with(&provider, &Failed).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(err.to_string(), "fixture denied");
    assert_eq!(
        capture_displays_with_options(
            &provider,
            &Failed,
            CaptureOptions {
                include_cursor: true
            },
            || false
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::Unsupported
    );
}
