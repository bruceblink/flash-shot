//! 将系统显示器和截图结果转换为共享的物理像素格式。

use flash_shot_domain::domain::geometry::{PhysicalPoint, PhysicalRect};
use flash_shot_platform::{
    capture::{CaptureFrame, CaptureOptions, PixelFormat},
    display::{DisplayInfo, DisplayRotation, virtual_desktop_bounds},
};
use std::{io, sync::Arc, time::Instant};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct NativeDisplay {
    display_id: u32,
    width: u32,
    height: u32,
    primary: u32,
    points_x: f64,
    points_y: f64,
    points_width: f64,
    points_height: f64,
}

unsafe extern "C" {
    fn fs_macos_displays(displays: *mut NativeDisplay, capacity: u32, written: *mut u32) -> i32;
    fn fs_macos_cursor_position(x: *mut f64, y: *mut f64) -> i32;
    fn fs_macos_move_cursor(x: f64, y: f64) -> i32;
    fn fs_macos_capture(
        display_id: u32,
        width: u32,
        height: u32,
        cursor: bool,
        pixels: *mut u8,
    ) -> i32;
    #[cfg(test)]
    fn fs_macos_test_late_callback(expired: bool) -> i32;
    #[cfg(test)]
    fn fs_macos_test_display_list(present: bool, allowed: bool) -> i32;
    #[cfg(test)]
    fn fs_macos_test_display_error(code: i32, stream: bool, allowed: bool) -> i32;
    #[cfg(test)]
    fn fs_macos_test_delivery(allowed: bool, pixels: *mut u8) -> i32;
    #[cfg(test)]
    fn fs_macos_test_raster(pixels: *mut u8) -> i32;
}

/// 将原生状态映射为调用方可处理的错误。权限错误只由截图请求产生。
fn status(code: i32) -> io::Result<()> {
    let (kind, message) = match code {
        0 => return Ok(()),
        6 => {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                crate::CaptureStoppedByUser,
            ));
        }
        1 => (
            io::ErrorKind::PermissionDenied,
            "screen recording permission is required",
        ),
        2 => (
            io::ErrorKind::Unsupported,
            "unrotated, non-mirrored displays with matching pixel scale required",
        ),
        5 => (
            io::ErrorKind::Unsupported,
            "screen capture entitlement is missing",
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
    fn scale(&self) -> io::Result<f64> {
        let scale_x = f64::from(self.width) / self.points_width;
        let scale_y = f64::from(self.height) / self.points_height;
        if self.width == 0
            || self.height == 0
            || !scale_x.is_finite()
            || scale_x <= 0.0
            || (scale_x - scale_y).abs() > 0.001
            || !scale_y.is_finite()
            || self.points_width <= 0.0
            || self.points_height <= 0.0
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "display pixel scale is unsupported",
            ));
        }
        Ok(scale_x)
    }

    fn info(&self, scale: f64) -> io::Result<DisplayInfo> {
        let bounds = map_points(
            self.points_x,
            self.points_y,
            self.points_width,
            self.points_height,
            scale,
        )?;
        if bounds.width() != self.width || bounds.height() != self.height {
            return Err(unsupported_layout());
        }
        Ok(DisplayInfo {
            id: format!("macos-{}", self.display_id),
            platform_id: u64::from(self.display_id),
            physical_bounds: bounds,
            work_area: bounds,
            dpi_x: (96.0 * scale).round() as u32,
            dpi_y: (96.0 * scale).round() as u32,
            scale_factor: scale as f32,
            rotation: DisplayRotation::Landscape,
            bits_per_pixel: 32,
            primary: self.primary != 0,
        })
    }
}

fn unsupported_layout() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "display layout cannot be mapped to a supported physical grid",
    )
}

/// 将全局左上原点的点坐标转换到所有显示器共用的像素网格。
pub(super) fn map_points(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale: f64,
) -> io::Result<PhysicalRect> {
    let edges = [
        x * scale,
        y * scale,
        (x + width) * scale,
        (y + height) * scale,
    ];
    if !scale.is_finite()
        || scale <= 0.0
        || width <= 0.0
        || height <= 0.0
        || edges.iter().any(|v| {
            !v.is_finite() || v.round() < f64::from(i32::MIN) || v.round() > f64::from(i32::MAX)
        })
    {
        return Err(unsupported_layout());
    }
    let [left, top, right, bottom] = edges.map(|v| v.round() as i32);
    if right <= left
        || bottom <= top
        || right.checked_sub(left).is_none()
        || bottom.checked_sub(top).is_none()
    {
        return Err(unsupported_layout());
    }
    Ok(PhysicalRect {
        left,
        top,
        right,
        bottom,
    })
}

/// 读取并校验完整布局。混合缩放无法用单一物理坐标网格准确表示。
fn layout() -> io::Result<Vec<NativeDisplay>> {
    let mut displays = [NativeDisplay::default(); 64];
    let mut count = 0;
    // SAFETY: 数组可容纳传入的 64 项，桥接只在调用期间写入。
    status(unsafe { fs_macos_displays(displays.as_mut_ptr(), 64, &mut count) })?;
    let displays = displays
        .get(..count as usize)
        .ok_or_else(unsupported_layout)?;
    validate_layout(displays)
}

fn validate_layout(displays: &[NativeDisplay]) -> io::Result<Vec<NativeDisplay>> {
    if displays.is_empty() {
        return Err(unsupported_layout());
    }
    let scale = displays
        .iter()
        .find(|display| display.primary != 0)
        .ok_or_else(unsupported_layout)?
        .scale()?;
    let mut infos: Vec<DisplayInfo> = Vec::with_capacity(displays.len());
    for display in displays {
        if (display.scale()? - scale).abs() > 0.001 {
            return Err(unsupported_layout());
        }
        let info = display.info(scale)?;
        if infos.iter().any(|other| {
            other.platform_id == info.platform_id
                || overlaps(other.physical_bounds, info.physical_bounds)
        }) {
            return Err(unsupported_layout());
        }
        infos.push(info);
    }
    if infos.iter().filter(|display| display.primary).count() != 1 {
        return Err(unsupported_layout());
    }
    // 拼接缓冲区也包含屏幕间的空白区域，限制整个桌面的像素数量。
    let bounds = virtual_desktop_bounds(&infos).map_err(|_| unsupported_layout())?;
    if u64::from(bounds.width()) * u64::from(bounds.height()) > 67_108_864 {
        return Err(unsupported_layout());
    }
    let mut result = displays.to_vec();
    result.sort_by_key(|display| (display.primary == 0, display.display_id));
    Ok(result)
}

fn overlaps(a: PhysicalRect, b: PhysicalRect) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

pub(super) fn displays() -> io::Result<Vec<DisplayInfo>> {
    let layout = layout()?;
    let scale = layout[0].scale()?;
    layout.iter().map(|display| display.info(scale)).collect()
}

pub(super) fn global_point_scale() -> io::Result<f64> {
    layout()?[0].scale()
}

/// 返回与截图帧一致的全局物理像素位置。布局不支持时不猜测坐标。
pub(super) fn cursor_position() -> io::Result<PhysicalPoint> {
    let layout = layout()?;
    let scale = layout[0].scale()?;
    let (mut x, mut y) = (0.0, 0.0);
    // SAFETY: 两个输出指针仅在调用期间有效。
    status(unsafe { fs_macos_cursor_position(&mut x, &mut y) })?;
    let point = map_point(x, y, scale)?;
    if !layout.iter().any(|display| {
        display
            .info(scale)
            .is_ok_and(|info| info.physical_bounds.contains(point))
    }) {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "cursor is outside active displays",
        ));
    }
    Ok(point)
}

/// 将物理像素位置转换为系统点坐标后移动光标。
pub(super) fn move_cursor(point: PhysicalPoint) -> io::Result<()> {
    let layout = layout()?;
    let scale = layout[0].scale()?;
    if !layout.iter().any(|display| {
        display
            .info(scale)
            .is_ok_and(|info| info.physical_bounds.contains(point))
    }) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "cursor target is outside active displays",
        ));
    }
    // SAFETY: 坐标已验证位于活动显示器内，Core Graphics 不保留参数。
    status(unsafe { fs_macos_move_cursor(f64::from(point.x) / scale, f64::from(point.y) / scale) })
}

fn map_point(x: f64, y: f64, scale: f64) -> io::Result<PhysicalPoint> {
    // 光标属于左闭右开的像素格。四舍五入会把紧邻屏幕接缝的点移到另一侧。
    let x = (x * scale).floor();
    let y = (y * scale).floor();
    if !scale.is_finite()
        || scale <= 0.0
        || !x.is_finite()
        || !y.is_finite()
        || x < f64::from(i32::MIN)
        || x > f64::from(i32::MAX)
        || y < f64::from(i32::MIN)
        || y > f64::from(i32::MAX)
    {
        return Err(unsupported_layout());
    }
    Ok(PhysicalPoint {
        x: x as i32,
        y: y as i32,
    })
}

pub(super) fn capture(bounds: PhysicalRect, options: CaptureOptions) -> io::Result<CaptureFrame> {
    let started = Instant::now();
    let initial_layout = layout()?;
    let scale = initial_layout[0].scale()?;
    let initial = initial_layout
        .iter()
        .find(|display| {
            display
                .info(scale)
                .is_ok_and(|info| info.physical_bounds == bounds)
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "only full display capture is supported",
            )
        })?;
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
    verify_frame_layout(&initial_layout, layout())?;
    let frame = CaptureFrame {
        bounds,
        width: initial.width,
        height: initial.height,
        stride: initial.width as usize * 4,
        format: PixelFormat::Bgra8,
        pixels: display_pixels(pixels),
        capture_duration: started.elapsed(),
        cpu_copy_count: 2,
    };
    frame.validate()?;
    Ok(frame)
}

fn display_pixels(mut pixels: Vec<u8>) -> Arc<[u8]> {
    // 显示器和窗口共用预乘 BGRA 光栅，PNG 编码前统一为直通 alpha。
    super::unpremultiply_bgra(&mut pixels);
    Arc::from(pixels)
}

fn verify_frame_layout(
    initial_layout: &[NativeDisplay],
    observed: io::Result<Vec<NativeDisplay>>,
) -> io::Result<()> {
    let current = observed.map_err(|error| {
        if error.kind() == io::ErrorKind::Unsupported {
            display_changed()
        } else {
            error
        }
    })?;
    if initial_layout != current {
        return Err(display_changed());
    }
    Ok(())
}

fn display_changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "display configuration changed during capture",
    )
}

#[cfg(test)]
mod tests {
    use super::{
        NativeDisplay, fs_macos_test_raster, map_point, map_points, status, validate_layout,
    };
    use flash_shot_domain::domain::geometry::{PhysicalPoint, PhysicalRect};
    use std::io::ErrorKind;

    #[test]
    fn maps_retina_geometry_without_reading_the_desktop() {
        let display = NativeDisplay {
            display_id: 7,
            width: 3024,
            height: 1964,
            points_width: 1512.0,
            points_height: 982.0,
            primary: 1,
            ..Default::default()
        };
        let info = display.info(2.0).unwrap();
        assert_eq!(info.physical_bounds.width(), 3024);
        assert_eq!(info.scale_factor, 2.0);
        let invalid = NativeDisplay {
            points_height: 900.0,
            ..display
        };
        assert_eq!(invalid.scale().unwrap_err().kind(), ErrorKind::Unsupported);
    }

    #[test]
    fn revoked_permission_prevents_delivery_of_completed_frame() {
        let mut pixel = [42_u8; 4];
        // SAFETY: 合成桥接只在调用期间写入一个四字节像素。
        let denied = unsafe { super::fs_macos_test_delivery(false, pixel.as_mut_ptr()) };
        assert_eq!(pixel, [42; 4]);
        assert_eq!(
            status(denied).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        // SAFETY: 使用同一缓冲区验证允许交付的对照路径。
        status(unsafe { super::fs_macos_test_delivery(true, pixel.as_mut_ptr()) }).unwrap();
        assert_eq!(pixel, [3, 2, 1, 255]);
    }

    #[test]
    fn late_callback_cannot_start_capture_after_wait_timeout() {
        // SAFETY: 合成回调只创建本地结果对象，不调用系统截图或权限接口。
        let check = |expired| status(unsafe { super::fs_macos_test_late_callback(expired) });
        check(false).unwrap();
        assert_eq!(check(true).unwrap_err().kind(), ErrorKind::WouldBlock);
    }

    #[test]
    fn revoked_access_stops_capture_even_with_a_valid_display_list() {
        // SAFETY: 合成入口仅处理两个布尔值，不请求权限或启动截图。
        let check = |present, allowed| {
            status(unsafe { super::fs_macos_test_display_list(present, allowed) })
        };
        check(true, true).unwrap();
        assert_eq!(
            check(false, true).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        for present in [true, false] {
            assert_eq!(
                check(present, false).unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );
        }
    }

    #[test]
    fn display_callback_distinguishes_entitlements_and_user_denial() {
        // SAFETY: 只传递整数与布尔值，桥接函数只构造合成 NSError。
        let kind = |code, stream, allowed| {
            let result = unsafe { super::fs_macos_test_display_error(code, stream, allowed) };
            status(result).unwrap_err().kind()
        };
        assert_eq!(kind(-3817, true, true), ErrorKind::Interrupted);
        assert_eq!(kind(-3817, false, true), ErrorKind::WouldBlock);
        assert_eq!(kind(-3817, true, false), ErrorKind::PermissionDenied);
        assert_eq!(kind(-3801, true, true), ErrorKind::PermissionDenied);
        assert_eq!(kind(-3803, true, true), ErrorKind::Unsupported);
        assert_eq!(kind(-3801, false, true), ErrorKind::WouldBlock);
        assert_eq!(kind(-3803, true, false), ErrorKind::PermissionDenied);
    }

    #[test]
    fn only_authorized_stream_stop_carries_the_user_stop_marker() {
        // 应用按具体错误类型识别取消，不能只验证 Interrupted。
        for (code, stream, allowed, stopped) in [
            (-3817, true, false, false),
            (-3817, false, true, false),
            (-3801, true, true, false),
            (-3817, true, true, true),
        ] {
            // SAFETY: 桥接只使用合成错误和显式权限值，不查询桌面。
            let raw = unsafe { super::fs_macos_test_display_error(code, stream, allowed) };
            let error = status(raw).unwrap_err();
            assert_eq!(
                error
                    .get_ref()
                    .is_some_and(|cause| cause.is::<crate::CaptureStoppedByUser>()),
                stopped,
                "code={code}, stream={stream}, allowed={allowed}"
            );
        }
    }

    #[test]
    fn reports_permission_and_transient_failures_separately() {
        assert_eq!(status(1).unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(status(2).unwrap_err().kind(), ErrorKind::Unsupported);
        assert_eq!(status(3).unwrap_err().kind(), ErrorKind::WouldBlock);
        assert!(status(0).is_ok());
    }

    #[test]
    fn post_capture_check_rejects_changed_displays_but_not_enumeration_order() {
        let primary = NativeDisplay {
            display_id: 7,
            width: 2000,
            height: 1200,
            primary: 1,
            points_width: 1000.0,
            points_height: 600.0,
            ..Default::default()
        };
        let left = NativeDisplay {
            display_id: 8,
            primary: 0,
            points_x: -1000.0,
            ..primary
        };
        let before = validate_layout(&[primary, left]).unwrap();
        let check =
            |after: &[NativeDisplay]| super::verify_frame_layout(&before, validate_layout(after));
        check(&[left, primary]).unwrap();
        // Even if the target screen is unchanged, the desktop frame is stale.
        for other in [
            NativeDisplay {
                display_id: 9,
                ..left
            },
            NativeDisplay {
                points_y: 0.5,
                ..left
            },
            NativeDisplay {
                points_x: -999.5,
                ..left
            },
        ] {
            assert_eq!(
                check(&[primary, other]).unwrap_err().kind(),
                ErrorKind::WouldBlock
            );
        }
        assert_eq!(check(&[primary]).unwrap_err().kind(), ErrorKind::WouldBlock);
        let denied = Err(ErrorKind::PermissionDenied.into());
        assert_eq!(
            super::verify_frame_layout(&before, denied)
                .unwrap_err()
                .kind(),
            ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn maps_staggered_displays_and_rejects_ambiguous_layouts() {
        let primary = NativeDisplay {
            display_id: 7,
            width: 2000,
            height: 1200,
            primary: 1,
            points_width: 1000.0,
            points_height: 600.0,
            ..Default::default()
        };
        let left = NativeDisplay {
            display_id: 8,
            primary: 0,
            points_x: -1000.0,
            points_y: -100.0,
            ..primary
        };
        let layout = validate_layout(&[left, primary]).unwrap();
        assert_eq!(layout[0].display_id, primary.display_id);
        assert_eq!(
            left.info(2.0).unwrap().physical_bounds,
            PhysicalRect {
                left: -2000,
                top: -200,
                right: 0,
                bottom: 1000,
            }
        );
        for invalid in [
            NativeDisplay {
                points_x: -999.0,
                ..left
            },
            NativeDisplay {
                width: 1000,
                height: 600,
                ..left
            },
            NativeDisplay {
                display_id: 7,
                ..left
            },
            NativeDisplay { primary: 1, ..left },
            NativeDisplay {
                points_x: -100_000.0,
                ..left
            },
        ] {
            assert_eq!(
                validate_layout(&[primary, invalid]).unwrap_err().kind(),
                ErrorKind::Unsupported
            );
        }
        assert!(validate_layout(&[]).is_err());
    }

    #[test]
    fn retina_desktop_budget_includes_gaps_at_the_exact_pixel_boundary() {
        let primary = NativeDisplay {
            display_id: 1,
            width: 2048,
            height: 4096,
            points_width: 1024.0,
            points_height: 2048.0,
            primary: 1,
            ..Default::default()
        };
        // 两块屏幕的尺寸不变，只把左屏再向左移动一个物理像素。
        // 拼接宽度从 16384 变为 16385，高度始终为 4096。
        let left = NativeDisplay {
            display_id: 2,
            primary: 0,
            points_x: -7168.0,
            ..primary
        };
        let beyond = NativeDisplay {
            points_x: left.points_x - 0.5,
            ..left
        };
        for layout in [[primary, beyond], [beyond, primary]] {
            assert_eq!(
                validate_layout(&layout).unwrap_err().kind(),
                ErrorKind::Unsupported
            );
        }
        for layout in [[primary, left], [left, primary]] {
            let accepted = validate_layout(&layout).unwrap();
            assert_eq!(accepted.len(), 2);
            assert_eq!(accepted[0].display_id, primary.display_id);
        }
    }

    #[test]
    fn global_points_map_edges_and_reject_invalid_coordinates() {
        assert_eq!(
            map_points(-50.0, -30.0, 100.0, 80.0, 2.0).unwrap(),
            PhysicalRect {
                left: -100,
                top: -60,
                right: 100,
                bottom: 100
            }
        );
        for args in [
            (0.0, 0.0, 0.0, 1.0, 2.0),
            (f64::NAN, 0.0, 1.0, 1.0, 2.0),
            (0.0, 0.0, 1.0, 1.0, f64::INFINITY),
            (f64::MAX, 0.0, 1.0, 1.0, 2.0),
        ] {
            assert!(map_points(args.0, args.1, args.2, args.3, args.4).is_err());
        }
    }

    #[test]
    fn cursor_points_use_the_same_grid_as_display_edges() {
        assert_eq!(
            map_point(-10.5, 20.0, 2.0).unwrap(),
            PhysicalPoint { x: -21, y: 40 }
        );
        assert!(map_point(f64::NAN, 0.0, 2.0).is_err());
        assert!(map_point(0.0, 0.0, 0.0).is_err());
    }

    #[test]
    fn cursor_stays_in_its_pixel_cell_near_display_edges() {
        let left = map_points(-100.0, 0.0, 100.0, 50.0, 2.0).unwrap();
        let right = map_points(0.0, 0.0, 100.0, 50.0, 2.0).unwrap();
        let before_seam = map_point(-0.125, 10.0, 2.0).unwrap();
        assert!(left.contains(before_seam));
        assert!(!right.contains(before_seam));
        assert!(right.contains(map_point(0.0, 10.0, 2.0).unwrap()));
        let last = map_point(99.875, 49.875, 2.0).unwrap();
        assert_eq!(last, PhysicalPoint { x: 199, y: 99 });
        assert!(right.contains(last));
        assert!(!right.contains(map_point(100.0, 50.0, 2.0).unwrap()));
        assert!(!left.contains(map_point(-100.125, 10.0, 2.0).unwrap()));
    }

    #[test]
    fn synthetic_retina_raster_exports_only_visible_rgba_pixels() {
        use super::{CaptureFrame, PixelFormat};
        let mut pixels = [0_u8; 16];
        // SAFETY: 固定的 2×2 合成源每行含 4 个额外字节，桥接输出为紧密 BGRA。
        status(unsafe { fs_macos_test_raster(pixels.as_mut_ptr()) }).unwrap();
        let mut frame = CaptureFrame {
            bounds: map_points(-1.0, -1.0, 1.0, 1.0, 2.0).unwrap(),
            width: 2,
            height: 2,
            stride: 12,
            format: PixelFormat::Bgra8,
            pixels: super::display_pixels(pixels.to_vec()),
            capture_duration: Default::default(),
            cpu_copy_count: 1,
        };
        // 源图的行跨度不能沿用到紧密排列的输出缓冲区。
        assert_eq!(
            frame.encode_png().unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        frame.stride = 8;
        let png = frame.encode_png().unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png))
            .read_info()
            .unwrap();
        let mut rgba = [0_u8; 16];
        let info = reader.next_frame(&mut rgba).unwrap();
        assert_eq!((info.width, info.height), (2, 2));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        assert_eq!(
            rgba,
            [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 32, 64, 128, 128]
        );
    }

    #[test]
    fn raster_preserves_top_to_bottom_bgra_rows() {
        let mut pixels = [0_u8; 16];
        // SAFETY: 桥接测试写入固定的 2×2 BGRA 图像。
        status(unsafe { fs_macos_test_raster(pixels.as_mut_ptr()) }).unwrap();
        assert_eq!(
            pixels,
            [3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 64, 32, 16, 128]
        );
    }
}
