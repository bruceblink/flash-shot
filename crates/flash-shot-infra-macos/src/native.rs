//! 将系统显示器和截图结果转换为共享的物理像素格式。

use flash_shot_domain::domain::geometry::PhysicalRect;
use flash_shot_platform::{
    capture::{CaptureFrame, CaptureOptions, PixelFormat},
    display::{DisplayInfo, DisplayRotation},
};
use std::{io, sync::Arc, time::Instant};

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
struct NativeDisplay {
    display_id: u32,
    width: u32,
    height: u32,
    points_width: f64,
    points_height: f64,
}

unsafe extern "C" {
    fn fs_macos_display(display: *mut NativeDisplay) -> i32;
    fn fs_macos_capture(
        display_id: u32,
        width: u32,
        height: u32,
        cursor: bool,
        pixels: *mut u8,
    ) -> i32;
    #[cfg(test)]
    fn fs_macos_test_raster(pixels: *mut u8) -> i32;
}

/// 将原生状态映射为调用方可处理的错误。权限错误只由截图请求产生。
fn status(code: i32) -> io::Result<()> {
    let (kind, message) = match code {
        0 => return Ok(()),
        1 => (
            io::ErrorKind::PermissionDenied,
            "screen recording permission is required",
        ),
        2 => (
            io::ErrorKind::Unsupported,
            "single unrotated display with matching pixel scale required",
        ),
        4 => (
            io::ErrorKind::InvalidData,
            "invalid screen capture dimensions or image",
        ),
        _ => (
            io::ErrorKind::WouldBlock,
            "screen capture service temporarily unavailable",
        ),
    };
    Err(io::Error::new(kind, message))
}

impl NativeDisplay {
    fn info(&self) -> io::Result<DisplayInfo> {
        let scale_x = f64::from(self.width) / self.points_width;
        let scale_y = f64::from(self.height) / self.points_height;
        if self.width == 0
            || self.height == 0
            || !scale_x.is_finite()
            || scale_x <= 0.0
            || (scale_x - scale_y).abs() > 0.001
            || !scale_y.is_finite()
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "display pixel scale is unsupported",
            ));
        }
        let bounds = PhysicalRect {
            left: 0,
            top: 0,
            right: i32::try_from(self.width).map_err(io::Error::other)?,
            bottom: i32::try_from(self.height).map_err(io::Error::other)?,
        };
        Ok(DisplayInfo {
            id: format!("macos-{}", self.display_id),
            platform_id: u64::from(self.display_id),
            physical_bounds: bounds,
            work_area: bounds,
            dpi_x: (96.0 * scale_x).round() as u32,
            dpi_y: (96.0 * scale_y).round() as u32,
            scale_factor: scale_x as f32,
            rotation: DisplayRotation::Landscape,
            bits_per_pixel: 32,
            primary: true,
        })
    }
}

fn display() -> io::Result<NativeDisplay> {
    let mut display = NativeDisplay::default();
    // SAFETY: 传入结构体具有 C 布局，函数仅在调用期间写入。
    status(unsafe { fs_macos_display(&mut display) })?;
    Ok(display)
}

pub(super) fn displays() -> io::Result<Vec<DisplayInfo>> {
    Ok(vec![display()?.info()?])
}

pub(super) fn capture(bounds: PhysicalRect, options: CaptureOptions) -> io::Result<CaptureFrame> {
    let started = Instant::now();
    let initial = display()?;
    if bounds != initial.info()?.physical_bounds {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "only full display capture is supported",
        ));
    }
    let length = (initial.width as usize)
        .checked_mul(initial.height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .filter(|length| *length <= 256 * 1024 * 1024)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "screen capture exceeds pixel budget",
            )
        })?;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(length).map_err(io::Error::other)?;
    pixels.resize(length, 0);
    // SAFETY: 缓冲区长为 width * height * 4，桥接函数只在返回前写入。
    status(unsafe {
        fs_macos_capture(
            initial.display_id,
            initial.width,
            initial.height,
            options.include_cursor,
            pixels.as_mut_ptr(),
        )
    })?;
    // 截图期间布局变化时丢弃旧帧，调用方可重新获取显示器信息后重试。
    let current = display().map_err(|error| {
        if error.kind() == io::ErrorKind::Unsupported {
            display_changed()
        } else {
            error
        }
    })?;
    confirm_display_unchanged(initial, current)?;
    let frame = CaptureFrame {
        bounds,
        width: initial.width,
        height: initial.height,
        stride: initial.width as usize * 4,
        format: PixelFormat::Bgra8,
        pixels: Arc::from(pixels),
        capture_duration: started.elapsed(),
        cpu_copy_count: 2,
    };
    frame.validate()?;
    Ok(frame)
}

fn display_changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "display configuration changed during capture",
    )
}

/// 核对显示器身份和点、像素尺寸，拒绝使用已过期的坐标映射。
fn confirm_display_unchanged(initial: NativeDisplay, current: NativeDisplay) -> io::Result<()> {
    if initial == current {
        Ok(())
    } else {
        Err(display_changed())
    }
}

#[cfg(test)]
mod tests {
    use super::{NativeDisplay, confirm_display_unchanged, fs_macos_test_raster, status};
    use std::io::ErrorKind;

    #[test]
    fn maps_retina_geometry_without_reading_the_desktop() {
        let display = NativeDisplay {
            display_id: 7,
            width: 3024,
            height: 1964,
            points_width: 1512.0,
            points_height: 982.0,
        };
        let info = display.info().unwrap();
        assert_eq!(info.physical_bounds.width(), 3024);
        assert_eq!(info.scale_factor, 2.0);
        let invalid = NativeDisplay {
            points_height: 900.0,
            ..display
        };
        assert_eq!(invalid.info().unwrap_err().kind(), ErrorKind::Unsupported);
    }

    #[test]
    fn reports_permission_and_transient_failures_separately() {
        assert_eq!(status(1).unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(status(2).unwrap_err().kind(), ErrorKind::Unsupported);
        assert_eq!(status(3).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert!(status(0).is_ok());
    }

    #[test]
    fn capture_rejects_changed_display_identity_or_geometry() {
        let initial = NativeDisplay {
            display_id: 7,
            width: 3024,
            height: 1964,
            points_width: 1512.0,
            points_height: 982.0,
        };
        assert!(confirm_display_unchanged(initial, initial).is_ok());
        for current in [
            NativeDisplay {
                display_id: 8,
                ..initial
            },
            NativeDisplay {
                width: 2880,
                ..initial
            },
            NativeDisplay {
                height: 1800,
                ..initial
            },
            NativeDisplay {
                points_width: 1440.0,
                ..initial
            },
            NativeDisplay {
                points_height: 900.0,
                ..initial
            },
        ] {
            assert_eq!(
                confirm_display_unchanged(initial, current)
                    .unwrap_err()
                    .kind(),
                ErrorKind::WouldBlock
            );
        }
    }

    #[test]
    fn raster_preserves_top_to_bottom_bgra_rows() {
        let mut pixels = [0_u8; 16];
        // SAFETY: 桥接测试写入固定的 2×2 BGRA 图像。
        status(unsafe { fs_macos_test_raster(pixels.as_mut_ptr()) }).unwrap();
        assert_eq!(
            pixels,
            [3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 12, 11, 10, 255]
        );
    }
}
