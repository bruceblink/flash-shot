//! 使用辅助功能 API 确认真正获得焦点的窗口。调用仅发生在用户请求前台窗口截图时。

use std::{error::Error, ffi::c_void, fmt, io, ptr};

type CfRef = *const c_void;

#[repr(C)]
#[derive(Default)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Default)]
struct Size {
    width: f64,
    height: f64,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementCreateSystemWide() -> CfRef;
    fn AXUIElementGetTypeID() -> usize;
    fn AXValueGetTypeID() -> usize;
    fn AXUIElementCopyAttributeValue(element: CfRef, attribute: CfRef, value: *mut CfRef) -> i32;
    fn AXUIElementGetPid(element: CfRef, pid: *mut i32) -> i32;
    fn AXValueGetValue(value: CfRef, value_type: u32, output: *mut c_void) -> u8;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(value: CfRef);
    fn CFGetTypeID(value: CfRef) -> usize;
    fn CFStringCreateWithCString(allocator: CfRef, value: *const i8, encoding: u32) -> CfRef;
}

struct Owned(CfRef);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: Owned 只保存系统返回的拥有引用。
        unsafe { CFRelease(self.0) };
    }
}

fn attribute(element: CfRef, name: &std::ffi::CStr) -> io::Result<Option<Owned>> {
    // SAFETY: 属性名是有效的静态 C 字符串，创建结果由 Owned 释放。
    let key = unsafe { CFStringCreateWithCString(ptr::null(), name.as_ptr(), 0x0800_0100) };
    if key.is_null() {
        return Err(io::Error::other("could not create accessibility attribute"));
    }
    let key = Owned(key);
    let mut value = ptr::null();
    // SAFETY: element 和 key 在调用期间有效，value 是可写输出地址。
    let status = unsafe { AXUIElementCopyAttributeValue(element, key.0, &mut value) };
    match status {
        0 if !value.is_null() => Ok(Some(Owned(value))),
        0 | -25202 | -25205 | -25212 => Ok(None),
        -25211 => Err(permission_error()),
        _ => Err(io::Error::other(format!(
            "accessibility query failed ({status})"
        ))),
    }
}

#[derive(Debug)]
struct AccessibilityPermissionRequired;

impl fmt::Display for AccessibilityPermissionRequired {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("macOS accessibility permission is required")
    }
}

impl Error for AccessibilityPermissionRequired {}

pub(super) fn is_permission_error(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|cause| cause.is::<AccessibilityPermissionRequired>())
}

pub(super) fn permission_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        AccessibilityPermissionRequired,
    )
}

pub(super) struct FocusedWindow {
    pub(super) owner: u32,
    pub(super) bounds: (f64, f64, f64, f64),
}

/// 返回系统焦点窗口的进程 ID 和全局左上点坐标。系统没有可用焦点时返回 None。
pub(super) fn focused_window() -> io::Result<Option<FocusedWindow>> {
    // SAFETY: 仅检查权限，不弹出系统提示。
    if unsafe { AXIsProcessTrusted() } == 0 {
        return Err(permission_error());
    }
    // SAFETY: Create 返回拥有引用。
    let system = unsafe { AXUIElementCreateSystemWide() };
    if system.is_null() {
        return Err(io::Error::other(
            "could not create accessibility system element",
        ));
    }
    let system = Owned(system);
    let Some(app) = attribute(system.0, c"AXFocusedApplication")? else {
        return Ok(None);
    };
    // SAFETY: 系统焦点属性必须是 AXUIElement。
    if unsafe { CFGetTypeID(app.0) != AXUIElementGetTypeID() } {
        return Ok(None);
    }
    let Some(window) = attribute(app.0, c"AXFocusedWindow")? else {
        return Ok(None);
    };
    // SAFETY: 检查类型后才读取窗口进程 ID。
    if unsafe { CFGetTypeID(window.0) != AXUIElementGetTypeID() } {
        return Ok(None);
    }
    let mut pid = 0;
    if unsafe { AXUIElementGetPid(window.0, &mut pid) } != 0 || pid <= 0 {
        return Ok(None);
    }
    let Some(position) = attribute(window.0, c"AXPosition")? else {
        return Ok(None);
    };
    let Some(size) = attribute(window.0, c"AXSize")? else {
        return Ok(None);
    };
    let mut point = Point::default();
    let mut dimensions = Size::default();
    // SAFETY: 检查 AXValue 类型，输出大小与 CGPoint、CGSize 类型一致。
    let valid = unsafe {
        CFGetTypeID(position.0) == AXValueGetTypeID()
            && CFGetTypeID(size.0) == AXValueGetTypeID()
            && AXValueGetValue(position.0, 1, (&mut point as *mut Point).cast()) != 0
            && AXValueGetValue(size.0, 2, (&mut dimensions as *mut Size).cast()) != 0
    };
    if !valid {
        return Ok(None);
    }
    Ok(Some(FocusedWindow {
        owner: pid as u32,
        bounds: (point.x, point.y, dimensions.width, dimensions.height),
    }))
}

#[cfg(test)]
mod tests {
    use super::{is_permission_error, permission_error};
    use std::io;

    #[test]
    fn accessibility_denial_is_distinct_from_screen_recording_denial() {
        assert!(is_permission_error(&permission_error()));
        let screen_error = io::Error::new(io::ErrorKind::PermissionDenied, "screen recording");
        assert!(!is_permission_error(&screen_error));
    }
}
