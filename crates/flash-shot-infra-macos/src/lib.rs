//! macOS 截图与显示映射。系统截图只在用户发起请求后执行。

#[cfg(target_os = "macos")]
mod native;
#[cfg(target_os = "macos")]
pub mod vision;
#[cfg(target_os = "macos")]
mod window_native;

use flash_shot_domain::domain::geometry::{PhysicalPoint, PhysicalRect};
use flash_shot_platform::{
    capture::{
        CaptureBackend, CaptureFrame, CaptureOptions, DisplayCapture, VirtualDesktopCapture,
    },
    display::{DisplayInfo, DisplayProvider},
};
use std::io;

/// Explicit ScreenCaptureKit user stop, distinct from an interrupted system call.
#[cfg(target_os = "macos")]
#[derive(Debug)]
pub struct CaptureStoppedByUser;
#[cfg(target_os = "macos")]
impl std::fmt::Display for CaptureStoppedByUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("capture stopped by user")
    }
}
#[cfg(target_os = "macos")]
impl std::error::Error for CaptureStoppedByUser {}

#[cfg(test)]
#[path = "window_tests.rs"]
mod window_tests;

/// 屏幕坐标中的单个窗口。坐标使用 Core Graphics 左上原点的点。
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct WindowTarget {
    pub window_id: u32,
    pub owner_pid: u32,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

fn window_target_valid(target: WindowTarget) -> bool {
    target.window_id != 0
        && target.owner_pid != 0
        && [
            target.x,
            target.y,
            target.width,
            target.height,
            target.x + target.width,
            target.y + target.height,
        ]
        .iter()
        .all(|value| value.is_finite())
        && target.width > 0.0
        && target.height > 0.0
}

/// Core Graphics 的预乘 BGRA 转为产品帧使用的直通 alpha。
#[cfg(any(target_os = "macos", test))]
fn unpremultiply_bgra(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha == 0 {
            pixel[..3].fill(0);
        } else if alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}

/// 独立捕获一个窗口，返回以窗口左上角为原点的像素。目标失效时返回错误。
pub fn capture_window(target: WindowTarget, options: CaptureOptions) -> io::Result<CaptureFrame> {
    if !window_target_valid(target) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid window target",
        ));
    }
    #[cfg(target_os = "macos")]
    return window_native::capture(target, options);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = options;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "macOS window capture unavailable",
        ))
    }
}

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
