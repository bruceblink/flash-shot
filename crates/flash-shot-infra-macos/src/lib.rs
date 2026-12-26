//! macOS 单屏截图与显示映射。系统截图只在用户发起请求后执行。

#[cfg(target_os = "macos")]
mod native;

use flash_shot_domain::domain::geometry::PhysicalRect;
use flash_shot_platform::{
    capture::{
        CaptureBackend, CaptureFrame, CaptureOptions, DisplayCapture, VirtualDesktopCapture,
    },
    display::{DisplayInfo, DisplayProvider},
};
use std::io;

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemDisplayProvider;

impl DisplayProvider for SystemDisplayProvider {
    fn displays(&self) -> io::Result<Vec<DisplayInfo>> {
        #[cfg(target_os = "macos")]
        return native::displays();
        #[cfg(not(target_os = "macos"))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "macOS display adapter unavailable",
        ))
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemCaptureBackend;

impl CaptureBackend for SystemCaptureBackend {
    fn capture(&self, bounds: PhysicalRect) -> io::Result<CaptureFrame> {
        self.capture_with_options(bounds, CaptureOptions::default())
    }

    fn capture_with_options(
        &self,
        bounds: PhysicalRect,
        options: CaptureOptions,
    ) -> io::Result<CaptureFrame> {
        #[cfg(target_os = "macos")]
        return native::capture(bounds, options);
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (bounds, options);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "macOS capture adapter unavailable",
            ))
        }
    }
}

pub fn capture_with_options(
    bounds: PhysicalRect,
    options: CaptureOptions,
) -> io::Result<CaptureFrame> {
    SystemCaptureBackend.capture_with_options(bounds, options)
}

pub fn capture_displays() -> io::Result<Vec<DisplayCapture>> {
    capture_displays_with_options(CaptureOptions::default())
}

pub fn capture_displays_with_options(options: CaptureOptions) -> io::Result<Vec<DisplayCapture>> {
    flash_shot_platform::capture::capture_displays_with_options(
        &SystemDisplayProvider,
        &SystemCaptureBackend,
        options,
        || false,
    )
}

pub fn capture_virtual_desktop() -> io::Result<VirtualDesktopCapture> {
    let captures = capture_displays()?;
    let frame = flash_shot_platform::capture::compose_virtual_desktop(&captures)?;
    Ok(VirtualDesktopCapture {
        frame,
        display_count: captures.len(),
    })
}
