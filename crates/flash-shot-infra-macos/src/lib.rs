//! macOS 截图与显示映射。系统截图只在用户发起请求后执行。

#[cfg(target_os = "macos")]
mod native;

use flash_shot_domain::domain::geometry::{PhysicalPoint, PhysicalRect};
use flash_shot_platform::{
    capture::{
        CaptureBackend, CaptureFrame, CaptureOptions, DisplayCapture, VirtualDesktopCapture,
    },
    display::{DisplayInfo, DisplayProvider},
};
use std::io;

/// 将 Core Graphics 的全局左上原点点坐标映射到共用的物理像素网格。
/// 混合缩放、重叠或旋转布局无法无损映射，返回 Unsupported。
pub fn physical_rect_for_global_points(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> io::Result<PhysicalRect> {
    #[cfg(target_os = "macos")]
    return native::map_points(x, y, width, height, native::global_point_scale()?);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (x, y, width, height);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "macOS display adapter unavailable",
        ))
    }
}

/// 返回与截图帧相同坐标网格中的全局光标位置。
pub fn cursor_position() -> io::Result<PhysicalPoint> {
    #[cfg(target_os = "macos")]
    return native::cursor_position();
    #[cfg(not(target_os = "macos"))]
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "macOS cursor unavailable",
    ))
}

/// 将光标移到活动显示器中的物理像素位置。
pub fn move_cursor(point: PhysicalPoint) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    return native::move_cursor(point);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = point;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "macOS cursor unavailable",
        ))
    }
}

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
    let initial = SystemDisplayProvider.displays()?;
    let captures = flash_shot_platform::capture::capture_displays_with_options(
        &SystemDisplayProvider,
        &SystemCaptureBackend,
        options,
        || false,
    )?;
    // 每屏截图之间也可能改变布局，拒绝拼接来自不同布局的帧。
    let current = SystemDisplayProvider.displays()?;
    if initial != current
        || captures.len() != initial.len()
        || captures
            .iter()
            .any(|capture| !initial.contains(&capture.display))
    {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "display configuration changed during capture",
        ));
    }
    Ok(captures)
}

pub fn capture_virtual_desktop() -> io::Result<VirtualDesktopCapture> {
    let captures = capture_displays()?;
    let frame = flash_shot_platform::capture::compose_virtual_desktop(&captures)?;
    Ok(VirtualDesktopCapture {
        frame,
        display_count: captures.len(),
    })
}
