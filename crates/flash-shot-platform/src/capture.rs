//! Platform-neutral capture orchestration. These helpers do not access the desktop.

use std::{io, sync::Arc, time::Duration};

use crate::display::{
    DisplayInfo, DisplayProvider, validate_physical_bounds, virtual_desktop_bounds,
};
use flash_shot_domain::domain::geometry::PhysicalRect;
pub use flash_shot_image::{CaptureFrame, PixelColor, PixelFormat};

pub trait CaptureBackend {
    fn capture(&self, bounds: PhysicalRect) -> io::Result<CaptureFrame>;

    fn capture_with_options(
        &self,
        bounds: PhysicalRect,
        options: CaptureOptions,
    ) -> io::Result<CaptureFrame> {
        if options.include_cursor {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "cursor capture is not supported by this backend",
            ));
        }
        self.capture(bounds)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CaptureOptions {
    pub include_cursor: bool,
}

#[derive(Clone, Debug)]
pub struct VirtualDesktopCapture {
    pub frame: CaptureFrame,
    pub display_count: usize,
}

#[derive(Clone, Debug)]
pub struct DisplayCapture {
    pub display: DisplayInfo,
    pub frame: CaptureFrame,
}

pub fn capture_displays_with(
    display_provider: &impl DisplayProvider,
    capture_backend: &impl CaptureBackend,
) -> io::Result<Vec<DisplayCapture>> {
    capture_displays_with_options(
        display_provider,
        capture_backend,
        CaptureOptions::default(),
        || false,
    )
}

/// Cancellation is cooperative between native operations, not an interruption of a native call.
/// A cancelled or failed request never returns a partial set of frames.
pub fn capture_displays_with_options(
    display_provider: &impl DisplayProvider,
    capture_backend: &impl CaptureBackend,
    options: CaptureOptions,
    is_cancelled: impl Fn() -> bool,
) -> io::Result<Vec<DisplayCapture>> {
    check_cancel(&is_cancelled)?;
    let mut displays = display_provider.displays()?;
    check_cancel(&is_cancelled)?;
    if displays.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "display capture requires at least one display",
        ));
    }
    for display in &displays {
        validate_physical_bounds(display.physical_bounds)?;
    }
    displays.sort_by(|left, right| {
        left.physical_bounds
            .top
            .cmp(&right.physical_bounds.top)
            .then_with(|| left.physical_bounds.left.cmp(&right.physical_bounds.left))
            .then_with(|| left.id.cmp(&right.id))
    });
    displays
        .into_iter()
        .map(|display| {
            check_cancel(&is_cancelled)?;
            let frame = capture_backend.capture_with_options(display.physical_bounds, options)?;
            check_cancel(&is_cancelled)?;
            validate_frame(&frame, display.physical_bounds)?;
            Ok(DisplayCapture { display, frame })
        })
        .collect()
}

fn check_cancel(is_cancelled: &impl Fn() -> bool) -> io::Result<()> {
    if is_cancelled() {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "display capture cancelled",
        ))
    } else {
        Ok(())
    }
}

fn validate_frame(frame: &CaptureFrame, expected: PhysicalRect) -> io::Result<()> {
    validate_physical_bounds(expected)?;
    frame.validate()?;
    if frame.bounds != expected
        || frame.width != expected.width()
        || frame.height != expected.height()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "captured frame geometry does not match the display",
        ));
    }
    Ok(())
}

pub fn compose_virtual_desktop(captures: &[DisplayCapture]) -> io::Result<CaptureFrame> {
    let displays: Vec<_> = captures
        .iter()
        .map(|capture| capture.display.clone())
        .collect();
    let bounds = virtual_desktop_bounds(&displays)?;
    // Reject malformed input before calculating offsets or allocating a destination buffer.
    for capture in captures {
        validate_frame(&capture.frame, capture.display.physical_bounds)?;
    }
    let width = bounds.width();
    let height = bounds.height();
    let stride = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "frame row overflow"))?;
    let length = stride
        .checked_mul(height as usize)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "frame size overflow"))?;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(length).map_err(io::Error::other)?;
    pixels.resize(length, 0_u8);
    let mut capture_duration = Duration::ZERO;
    let mut cpu_copy_count = 0_u32;

    for capture in captures {
        // Both the frame and the union have checked positive extents. Each display
        // is contained within that union, so these row offsets remain in bounds.
        let destination_x = (capture.frame.bounds.left - bounds.left) as usize * 4;
        let destination_y = (capture.frame.bounds.top - bounds.top) as usize;
        let row_bytes = capture.frame.width as usize * 4;
        for row in 0..capture.frame.height as usize {
            let source_start = row * capture.frame.stride;
            let destination_start = (destination_y + row) * stride + destination_x;
            pixels[destination_start..destination_start + row_bytes]
                .copy_from_slice(&capture.frame.pixels[source_start..source_start + row_bytes]);
        }
        capture_duration = capture_duration.max(capture.frame.capture_duration);
        cpu_copy_count = cpu_copy_count.saturating_add(capture.frame.cpu_copy_count);
    }

    let frame = CaptureFrame {
        bounds,
        width,
        height,
        stride,
        format: PixelFormat::Bgra8,
        pixels: Arc::from(pixels),
        capture_duration,
        cpu_copy_count: cpu_copy_count.saturating_add(1),
    };
    frame.validate()?;
    Ok(frame)
}

#[cfg(test)]
mod tests;
