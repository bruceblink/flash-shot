//! macOS 可见顶层窗口识别。系统窗口列表按屏幕上的前后顺序返回。

use super::{
    InspectionKind, InspectionTarget, WindowCaptureTarget, WindowInspector, macos_focused_window,
};
use flash_shot_domain::domain::geometry::{PhysicalPoint, PhysicalRect};
use flash_shot_platform::display::{DisplayProvider, virtual_desktop_bounds};
use std::{ffi::c_void, io};

type CfRef = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Size {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Rect {
    origin: Point,
    size: Size,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGWindowBounds: CfRef;
    static kCGWindowLayer: CfRef;
    static kCGWindowOwnerPID: CfRef;
    static kCGWindowNumber: CfRef;
    static kCGWindowName: CfRef;
    static kCGWindowAlpha: CfRef;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> CfRef;
    fn CGRectMakeWithDictionaryRepresentation(dictionary: CfRef, rect: *mut Rect) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: CfRef);
    fn CFArrayGetCount(array: CfRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CfRef, index: isize) -> CfRef;
    fn CFDictionaryGetValue(dictionary: CfRef, key: CfRef) -> CfRef;
    fn CFNumberGetValue(number: CfRef, number_type: isize, value: *mut c_void) -> bool;
    fn CFStringGetCString(string: CfRef, buffer: *mut i8, size: isize, encoding: u32) -> bool;
}

/// 只在读取窗口列表期间持有系统对象。
struct WindowList(CfRef);

impl Drop for WindowList {
    fn drop(&mut self) {
        // SAFETY: CGWindowListCopyWindowInfo 返回拥有的非空引用。
        unsafe { CFRelease(self.0) };
    }
}

#[derive(Clone, Debug)]
struct WindowEntry {
    id: u32,
    owner: u32,
    layer: i64,
    alpha: f64,
    bounds: Rect,
    title: Option<String>,
}

impl WindowEntry {
    fn is_candidate(&self, own_pid: u32) -> bool {
        self.owner != own_pid
            && self.layer == 0
            && self.alpha > 0.0
            && self.bounds.origin.x.is_finite()
            && self.bounds.origin.y.is_finite()
            && self.bounds.size.width.is_finite()
            && self.bounds.size.height.is_finite()
            && self.bounds.size.width > 0.0
            && self.bounds.size.height > 0.0
    }

    fn physical_bounds(&self) -> io::Result<PhysicalRect> {
        flash_shot_infra_macos::physical_rect_for_global_points(
            self.bounds.origin.x,
            self.bounds.origin.y,
            self.bounds.size.width,
            self.bounds.size.height,
        )
    }
}

/// 将窗口列表中需要的字段复制到 Rust；释放列表后不保留系统指针。
fn windows(include_titles: bool) -> io::Result<Vec<WindowEntry>> {
    // SAFETY: 选项只请求屏幕上的窗口，并排除桌面元素。返回值由 WindowList 释放。
    let list = unsafe { CGWindowListCopyWindowInfo((1 << 0) | (1 << 4), 0) };
    if list.is_null() {
        return Err(io::Error::other("could not enumerate macOS windows"));
    }
    let list = WindowList(list);
    // SAFETY: list 是系统返回的窗口字典数组，字典在 list 存活期间有效。
    let count = unsafe { CFArrayGetCount(list.0) };
    let mut windows = Vec::new();
    for index in 0..count {
        let dictionary = unsafe { CFArrayGetValueAtIndex(list.0, index) };
        if let Some(window) = unsafe { read_window(dictionary, include_titles) } {
            windows.push(window);
        }
    }
    Ok(windows)
}

/// 从系统窗口字典读取几何和可选标题。缺少必要字段的窗口不参与选择。
unsafe fn read_window(dictionary: CfRef, include_titles: bool) -> Option<WindowEntry> {
    if dictionary.is_null() {
        return None;
    }
    // SAFETY: 调用方传入系统窗口字典，键由 CoreGraphics 提供。
    let (bounds, owner, number, layer, alpha, title) = unsafe {
        (
            CFDictionaryGetValue(dictionary, kCGWindowBounds),
            CFDictionaryGetValue(dictionary, kCGWindowOwnerPID),
            CFDictionaryGetValue(dictionary, kCGWindowNumber),
            CFDictionaryGetValue(dictionary, kCGWindowLayer),
            CFDictionaryGetValue(dictionary, kCGWindowAlpha),
            if include_titles {
                CFDictionaryGetValue(dictionary, kCGWindowName)
            } else {
                std::ptr::null()
            },
        )
    };
    if bounds.is_null() || owner.is_null() || number.is_null() || layer.is_null() || alpha.is_null()
    {
        return None;
    }
    let mut rect = Rect::default();
    let mut owner_id = 0_i64;
    let mut window_id = 0_i64;
    let mut window_layer = 0_i64;
    let mut opacity = 0_f64;
    // SAFETY: 字典字段由 CoreGraphics 创建，输出存储与所请求的数值类型匹配。
    let valid = unsafe {
        CGRectMakeWithDictionaryRepresentation(bounds, &mut rect)
            && CFNumberGetValue(owner, 4, (&mut owner_id as *mut i64).cast())
            && CFNumberGetValue(number, 4, (&mut window_id as *mut i64).cast())
            && CFNumberGetValue(layer, 4, (&mut window_layer as *mut i64).cast())
            && CFNumberGetValue(alpha, 6, (&mut opacity as *mut f64).cast())
    };
    if !valid {
        return None;
    }
    Some(WindowEntry {
        id: u32::try_from(window_id).ok().filter(|id| *id != 0)?,
        owner: u32::try_from(owner_id).ok()?,
        layer: window_layer,
        alpha: opacity,
        bounds: rect,
        title: unsafe { window_title(title) },
    })
}

unsafe fn window_title(value: CfRef) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let mut buffer = [0_i8; 4096];
    // SAFETY: 系统提供的 CFString 在字典存活期间有效，缓冲区为可写 UTF-8 空间。
    let success = unsafe {
        CFStringGetCString(
            value,
            buffer.as_mut_ptr(),
            buffer.len() as isize,
            0x0800_0100,
        )
    };
    if !success {
        return None;
    }
    let bytes: Vec<u8> = buffer
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| byte as u8)
        .collect();
    let title = String::from_utf8(bytes).ok()?;
    (!title.trim().is_empty()).then_some(title)
}

/// 只返回当前桌面可采样的部分，与 Windows 的窗口截图边界保持一致。
fn clipped_bounds(window: &WindowEntry) -> io::Result<Option<PhysicalRect>> {
    let bounds = window.physical_bounds()?;
    let displays = flash_shot_infra_macos::SystemDisplayProvider.displays()?;
    let desktop = virtual_desktop_bounds(&displays)?;
    let clipped = PhysicalRect {
        left: bounds.left.max(desktop.left),
        top: bounds.top.max(desktop.top),
        right: bounds.right.min(desktop.right),
        bottom: bounds.bottom.min(desktop.bottom),
    };
    Ok((clipped.left < clipped.right && clipped.top < clipped.bottom).then_some(clipped))
}

/// 按系统前后顺序查找，忽略本进程、透明窗口和非普通窗口。
fn find_window(point: Option<PhysicalPoint>) -> io::Result<Option<(WindowEntry, PhysicalRect)>> {
    for window in windows(true)? {
        if !window.is_candidate(std::process::id()) {
            continue;
        }
        if let Some(bounds) = clipped_bounds(&window)?
            && point.is_none_or(|point| bounds.contains(point))
        {
            return Ok(Some((window, bounds)));
        }
    }
    Ok(None)
}

/// 只接受同一进程中与辅助功能焦点几何一致的唯一可见窗口。
fn focused_candidate(
    windows: &[WindowEntry],
    owner: u32,
    focus: (f64, f64, f64, f64),
) -> Option<&WindowEntry> {
    if owner == std::process::id() {
        return None;
    }
    let (x, y, width, height) = focus;
    if ![x, y, width, height].iter().all(|value| value.is_finite()) || width <= 0.0 || height <= 0.0
    {
        return None;
    }
    let mut matches = windows.iter().filter(|window| {
        window.is_candidate(std::process::id())
            && window.owner == owner
            && (window.bounds.origin.x - x).abs() <= 1.0
            && (window.bounds.origin.y - y).abs() <= 1.0
            && (window.bounds.size.width - width).abs() <= 1.0
            && (window.bounds.size.height - height).abs() <= 1.0
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemWindowInspector;

impl WindowInspector for SystemWindowInspector {
    fn target_at(&self, point: PhysicalPoint) -> io::Result<Option<InspectionTarget>> {
        // macOS 当前只识别顶层窗口，无辅助功能权限时仍可手动选择区域。
        self.window_target_at(point)
    }

    fn window_target_at(&self, point: PhysicalPoint) -> io::Result<Option<InspectionTarget>> {
        Ok(
            find_window(Some(point))?.map(|(_, bounds)| InspectionTarget {
                bounds,
                kind: InspectionKind::Window,
            }),
        )
    }

    fn window_capture_target_at(
        &self,
        point: PhysicalPoint,
    ) -> io::Result<Option<WindowCaptureTarget>> {
        Ok(find_window(Some(point))?.and_then(|(window, bounds)| {
            window
                .title
                .map(|title| WindowCaptureTarget { title, bounds })
        }))
    }

    fn focused_window_target(&self) -> io::Result<Option<InspectionTarget>> {
        let Some(focus) = macos_focused_window::focused_window()? else {
            return Ok(None);
        };
        let windows = windows(false)?;
        let Some(window) = focused_candidate(&windows, focus.owner, focus.bounds) else {
            return Ok(None);
        };
        Ok(clipped_bounds(window)?.map(|bounds| InspectionTarget {
            bounds,
            kind: InspectionKind::Window,
        }))
    }
}

impl SystemWindowInspector {
    /// 只返回与辅助功能焦点唯一匹配的窗口身份和原始点坐标。
    pub fn focused_capture_target() -> io::Result<Option<flash_shot_infra_macos::WindowTarget>> {
        let Some(focus) = macos_focused_window::focused_window()? else {
            return Ok(None);
        };
        let windows = windows(false)?;
        Ok(
            focused_candidate(&windows, focus.owner, focus.bounds).map(|window| {
                flash_shot_infra_macos::WindowTarget {
                    window_id: window.id,
                    owner_pid: window.owner,
                    x: window.bounds.origin.x,
                    y: window.bounds.origin.y,
                    width: window.bounds.size.width,
                    height: window.bounds.size.height,
                }
            }),
        )
    }

    /// 精确匹配可见窗口标题。标题重复时拒绝猜测。
    pub fn visible_window_with_title(title: &str) -> io::Result<Option<WindowCaptureTarget>> {
        let title = title.trim();
        if title.is_empty() {
            return Ok(None);
        }
        let mut found = None;
        for window in windows(true)? {
            if !window.is_candidate(std::process::id()) || window.title.as_deref() != Some(title) {
                continue;
            }
            if let Some(bounds) = clipped_bounds(&window)? {
                if found.is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "multiple visible windows match title",
                    ));
                }
                found = Some(WindowCaptureTarget {
                    title: title.to_owned(),
                    bounds,
                });
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Point, Rect, Size, SystemWindowInspector, WindowEntry, WindowInspector, focused_candidate,
    };
    use flash_shot_domain::domain::geometry::PhysicalPoint;

    #[test]
    fn excludes_own_transparent_and_non_window_layers() {
        let window = WindowEntry {
            id: 1,
            owner: 42,
            layer: 0,
            alpha: 1.0,
            bounds: Rect {
                origin: Point { x: -100.0, y: 30.0 },
                size: Size {
                    width: 200.0,
                    height: 100.0,
                },
            },
            title: None,
        };
        assert!(window.is_candidate(1));
        assert!(!window.is_candidate(42));
        assert!(
            !WindowEntry {
                alpha: 0.0,
                ..window.clone()
            }
            .is_candidate(1)
        );
        assert!(
            !WindowEntry {
                layer: 1,
                ..window.clone()
            }
            .is_candidate(1)
        );
        assert!(
            !WindowEntry {
                bounds: Rect::default(),
                ..window
            }
            .is_candidate(1)
        );
    }

    #[test]
    fn focused_window_requires_matching_owner_and_unique_geometry() {
        let focused = WindowEntry {
            id: 2,
            owner: 42,
            layer: 0,
            alpha: 1.0,
            bounds: Rect {
                origin: Point { x: -100.0, y: 30.0 },
                size: Size {
                    width: 200.0,
                    height: 100.0,
                },
            },
            title: None,
        };
        let other = WindowEntry {
            owner: 99,
            ..focused.clone()
        };
        let moved = WindowEntry {
            bounds: Rect {
                origin: Point { x: 10.0, y: 30.0 },
                ..focused.bounds
            },
            ..focused.clone()
        };
        let focus = (-100.0, 30.0, 200.0, 100.0);
        let windows = [other, moved, focused.clone()];
        assert_eq!(focused_candidate(&windows, 42, focus).unwrap().owner, 42);
        assert!(focused_candidate(&windows[..2], 42, focus).is_none());
        assert!(focused_candidate(&[focused.clone(), focused], 42, focus).is_none());
        assert!(focused_candidate(&windows, 42, (f64::NAN, 30.0, 200.0, 100.0)).is_none());
    }

    /// 仅由验收人员显式启动自建测试窗口并授权后运行。
    #[test]
    #[ignore = "requires a visible, explicitly authorized macOS test window"]
    fn native_window_hit_test_matches_named_fixture() {
        let title = std::env::var("FLASH_SHOT_TEST_WINDOW_TITLE")
            .expect("set FLASH_SHOT_TEST_WINDOW_TITLE to the test window title");
        let target = SystemWindowInspector::visible_window_with_title(&title)
            .unwrap()
            .expect("test window must be visible and uniquely named");
        let point = PhysicalPoint {
            x: target.bounds.left + target.bounds.width() as i32 / 2,
            y: target.bounds.top + target.bounds.height() as i32 / 2,
        };
        let hit = SystemWindowInspector
            .window_target_at(point)
            .unwrap()
            .unwrap();
        assert_eq!(hit.bounds, target.bounds);
        let capture = SystemWindowInspector
            .window_capture_target_at(point)
            .unwrap()
            .unwrap();
        assert_eq!(capture.title, title);
        assert_eq!(capture.bounds, target.bounds);
    }
}
