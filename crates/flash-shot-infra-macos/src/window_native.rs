//! 仅从 ScreenCaptureKit 的指定窗口读取像素。

use super::{WindowTarget, unpremultiply_bgra};
use flash_shot_domain::domain::geometry::PhysicalRect;
use flash_shot_platform::capture::{CaptureFrame, CaptureOptions, PixelFormat};
use std::{ffi::c_void, io, ptr, sync::Arc, time::Instant};

unsafe extern "C" {
    fn fs_macos_window_capture(
        target: WindowTarget,
        cursor: bool,
        data: *mut *const c_void,
        width: *mut u32,
        height: *mut u32,
    ) -> i32;
    fn CFDataGetLength(data: *const c_void) -> isize;
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFRelease(data: *const c_void);
}

struct OwnedData(*const c_void);

impl Drop for OwnedData {
    fn drop(&mut self) {
        // SAFETY: 成功的桥接调用返回一个拥有的 CFData 引用。
        unsafe { CFRelease(self.0) };
    }
}

fn status(code: i32) -> io::Result<()> {
    let (kind, message) = match code {
        0 => return Ok(()),
        1 => (
            io::ErrorKind::PermissionDenied,
            "screen recording permission is required",
        ),
        2 => (
            io::ErrorKind::Unsupported,
            "window capture is unavailable or exceeds the pixel budget",
        ),
        4 => (io::ErrorKind::InvalidData, "invalid window capture image"),
        5 => (
            io::ErrorKind::NotFound,
            "window identity or geometry changed",
        ),
        _ => (
            io::ErrorKind::WouldBlock,
            "window capture temporarily unavailable",
        ),
    };
    Err(io::Error::new(kind, message))
}

pub(super) fn capture(target: WindowTarget, options: CaptureOptions) -> io::Result<CaptureFrame> {
    let started = Instant::now();
    let (mut data, mut width, mut height) = (ptr::null(), 0, 0);
    // SAFETY: 输出地址只在调用期间有效，超时回调不持有这些地址。
    status(unsafe {
        fs_macos_window_capture(
            target,
            options.include_cursor,
            &mut data,
            &mut width,
            &mut height,
        )
    })?;
    if data.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "missing window pixels",
        ));
    }
    let data = OwnedData(data);
    let length = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .filter(|length| *length > 0 && *length <= 256 * 1024 * 1024)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid window dimensions"))?;
    // SAFETY: CFData 由 data 持有，长度和指针在其生命周期内有效。
    let (actual, bytes) = unsafe { (CFDataGetLength(data.0), CFDataGetBytePtr(data.0)) };
    if actual < 0
        || actual as usize != length
        || bytes.is_null()
        || width > i32::MAX as u32
        || height > i32::MAX as u32
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid window pixel buffer",
        ));
    }
    // SAFETY: 上面核对了 CFData 长度，复制完成前持有该对象。
    let mut pixels = unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec();
    unpremultiply_bgra(&mut pixels);
    let frame = CaptureFrame {
        bounds: PhysicalRect {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        },
        width,
        height,
        stride: width as usize * 4,
        format: PixelFormat::Bgra8,
        pixels: Arc::from(pixels),
        capture_duration: started.elapsed(),
        cpu_copy_count: 2,
    };
    frame.validate()?;
    Ok(frame)
}
