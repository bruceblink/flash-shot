//! Native visibility control for the GPUI-owned main window.

use std::io;

const PIN_WINDOW_MIN_WIDTH: i32 = 180;
const PIN_WINDOW_MIN_HEIGHT: i32 = 140;
const PIN_WINDOW_MAX_WIDTH: i32 = 3_840;
const PIN_WINDOW_MAX_HEIGHT: i32 = 2_160;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeWindowCenter {
    x_twice: i64,
    y_twice: i64,
}

/// Computes a bounded pixel dimension for a relative Pin-window zoom operation.
fn scaled_extent(extent: i32, scale: f32, minimum: i32, maximum: i32) -> i32 {
    let extent = extent.max(1);
    let scaled = if scale.is_finite() && scale > 0.0 {
        (extent as f32 * scale).round() as i32
    } else {
        extent
    };
    scaled.clamp(minimum, maximum)
}

pub fn hide(handle: isize) -> io::Result<()> {
    platform::hide(handle).map(|_| ())
}

/// Hides a surface and waits for composition only when it was visibly removed.
///
/// Repeated backgrounding commonly targets an already-hidden Settings window. Skipping the
/// synchronous compositor wait in that case keeps the GPUI event thread available for teardown
/// callbacks and acceptance snapshots.
pub fn hide_and_flush_if_changed(handle: isize) -> io::Result<()> {
    if compositor_flush_needed_after_hide(platform::hide(handle)?) {
        platform::flush_after_visibility_change()?;
    }
    Ok(())
}

/// Waits for a native visibility change to reach the compositor before a desktop capture samples it.
pub fn flush_after_visibility_change() -> io::Result<()> {
    platform::flush_after_visibility_change()
}

/// Preserves the capture guarantee only for a real visible-to-hidden transition.
const fn compositor_flush_needed_after_hide(was_visible: bool) -> bool {
    was_visible
}

pub fn restore(handle: isize) -> io::Result<()> {
    platform::restore(handle)
}

/// Shows a previously hidden window without changing the user's active window.
pub fn show(handle: isize) -> io::Result<()> {
    platform::show(handle)
}

pub fn make_topmost(handle: isize) -> io::Result<()> {
    platform::make_topmost(handle)
}

/// Temporarily returns a topmost app window to the normal z-order for an owned native dialog.
pub fn make_not_topmost(handle: isize) -> io::Result<()> {
    platform::make_not_topmost(handle)
}

/// Computes the bounded logical content size that GPUI should apply for one Pin zoom step.
pub fn scaled_pin_size(width: f32, height: f32, scale: f32) -> (f32, f32) {
    (
        scaled_extent(
            width.round() as i32,
            scale,
            PIN_WINDOW_MIN_WIDTH,
            PIN_WINDOW_MAX_WIDTH,
        ) as f32,
        scaled_extent(
            height.round() as i32,
            scale,
            PIN_WINDOW_MIN_HEIGHT,
            PIN_WINDOW_MAX_HEIGHT,
        ) as f32,
    )
}

/// Returns the minimum content size used for Pin windows and zooming.
pub const fn minimum_pin_size() -> (f32, f32) {
    (PIN_WINDOW_MIN_WIDTH as f32, PIN_WINDOW_MIN_HEIGHT as f32)
}

/// Snapshots the native outer-frame center before GPUI queues a content resize.
pub fn snapshot_window_center(handle: isize) -> io::Result<NativeWindowCenter> {
    platform::snapshot_window_center(handle)
}

/// Restores the saved center after GPUI has synchronized its renderer and native size.
pub fn recenter_window(handle: isize, center: NativeWindowCenter) -> io::Result<()> {
    platform::recenter_window(handle, center)
}

/// Applies an alpha value to a native window without changing its z-order or focus.
pub fn set_opacity(handle: isize, opacity: u8) -> io::Result<()> {
    platform::set_opacity(handle, opacity)
}

/// Lets a pinned reference image receive no pointer input while retaining keyboard focus.
pub fn set_mouse_through(handle: isize, enabled: bool) -> io::Result<()> {
    platform::set_mouse_through(handle, enabled)
}

#[cfg(windows)]
mod platform {
    use super::{NativeWindowCenter, centered_outer_origin};
    use std::{ffi::c_void, io};
    use windows_sys::Win32::{
        Foundation::RECT,
        Graphics::Dwm::DwmFlush,
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, IsWindow,
            LWA_ALPHA, SW_HIDE, SW_RESTORE, SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetLayeredWindowAttributes,
            SetWindowLongPtrW, SetWindowPos, ShowWindow, WS_EX_LAYERED, WS_EX_TRANSPARENT,
        },
    };

    fn window(handle: isize) -> io::Result<*mut c_void> {
        let window = handle as *mut c_void;
        // SAFETY: this only queries whether the borrowed native handle is still a window.
        if unsafe { IsWindow(window) } == 0 {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                "native window is unavailable",
            ))
        } else {
            Ok(window)
        }
    }

    pub fn hide(handle: isize) -> io::Result<bool> {
        let window = window(handle)?;
        // SAFETY: window is a live HWND borrowed from GPUI.
        // ShowWindow reports whether it actually hid a previously visible surface.
        Ok(unsafe { ShowWindow(window, SW_HIDE) } != 0)
    }

    pub fn flush_after_visibility_change() -> io::Result<()> {
        // SAFETY: DwmFlush has no borrowed handles and waits for the current process's queued
        // compositor work, ensuring a just-hidden settings surface is absent from the next BitBlt.
        if unsafe { DwmFlush() } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn restore(handle: isize) -> io::Result<()> {
        let window = window(handle)?;
        // SAFETY: window is a live HWND borrowed from GPUI.
        unsafe {
            ShowWindow(window, SW_RESTORE);
            SetForegroundWindow(window);
        }
        Ok(())
    }

    pub fn show(handle: isize) -> io::Result<()> {
        let window = window(handle)?;
        // SAFETY: window is a live HWND. This restores visibility without requesting foreground.
        unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
        Ok(())
    }

    pub fn make_topmost(handle: isize) -> io::Result<()> {
        let window = window(handle)?;
        // SAFETY: window is live and the call only changes its z-order. Dispatch it
        // asynchronously to avoid re-entering a GPUI render callback on Windows.
        if unsafe {
            SetWindowPos(
                window,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn make_not_topmost(handle: isize) -> io::Result<()> {
        let window = window(handle)?;
        // SAFETY: window is live and this only returns it to the ordinary application z-order.
        // This call must complete before GPUI queues a modal common-file dialog; an asynchronous
        // z-order request can otherwise remain behind the dialog's own modal message loop.
        if unsafe {
            SetWindowPos(
                window,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn snapshot_window_center(handle: isize) -> io::Result<NativeWindowCenter> {
        let window = window(handle)?;
        let mut rect = RECT::default();
        // SAFETY: window is live and rect is valid writable storage for its outer bounds.
        if unsafe { GetWindowRect(window, &mut rect) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(NativeWindowCenter {
            x_twice: i64::from(rect.left) + i64::from(rect.right),
            y_twice: i64::from(rect.top) + i64::from(rect.bottom),
        })
    }

    pub fn recenter_window(handle: isize, center: NativeWindowCenter) -> io::Result<()> {
        let window = window(handle)?;
        let mut rect = RECT::default();
        // SAFETY: window is live and rect is valid writable storage for its resized outer bounds.
        if unsafe { GetWindowRect(window, &mut rect) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let width = rect.right.saturating_sub(rect.left);
        let height = rect.bottom.saturating_sub(rect.top);
        let (left, top) = centered_outer_origin(center, width, height).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "resized Pin bounds are invalid")
        })?;
        // SAFETY: this task runs after GPUI's queued resize and only restores position.
        if unsafe {
            SetWindowPos(
                window,
                std::ptr::null_mut(),
                left,
                top,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn set_opacity(handle: isize, opacity: u8) -> io::Result<()> {
        let window = window(handle)?;
        // SAFETY: window is a live HWND. This only adds the layered style needed for alpha.
        let extended_style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        // SAFETY: window is a live HWND and the replacement retains every existing style bit.
        unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, extended_style | WS_EX_LAYERED as isize) };
        // SAFETY: window is live and opacity is a valid BYTE alpha value.
        if unsafe { SetLayeredWindowAttributes(window, 0, opacity, LWA_ALPHA) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn set_mouse_through(handle: isize, enabled: bool) -> io::Result<()> {
        let window = window(handle)?;
        let extended_style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        let updated_style = mouse_through_style(extended_style, enabled);
        // SAFETY: window is live and the replacement preserves every unrelated style bit.
        unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, updated_style) };
        Ok(())
    }

    /// Adds or removes only the Windows hit-testing flag used for mouse-through reference windows.
    pub(super) fn mouse_through_style(style: isize, enabled: bool) -> isize {
        if enabled {
            style | WS_EX_TRANSPARENT as isize
        } else {
            style & !(WS_EX_TRANSPARENT as isize)
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::NativeWindowCenter;
    use std::io;

    // These functions accept Win32 handles. Until a native adapter exists,
    // never report a window operation or compositor synchronization as successful.
    fn unsupported<T>() -> io::Result<T> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "native window visibility control is not implemented on this platform",
        ))
    }

    pub fn hide(_handle: isize) -> io::Result<bool> {
        unsupported()
    }

    pub fn flush_after_visibility_change() -> io::Result<()> {
        unsupported()
    }

    pub fn restore(_handle: isize) -> io::Result<()> {
        unsupported()
    }

    pub fn show(_handle: isize) -> io::Result<()> {
        unsupported()
    }

    pub fn make_topmost(_handle: isize) -> io::Result<()> {
        unsupported()
    }

    pub fn make_not_topmost(_handle: isize) -> io::Result<()> {
        unsupported()
    }

    pub fn snapshot_window_center(_handle: isize) -> io::Result<NativeWindowCenter> {
        unsupported()
    }

    pub fn recenter_window(_handle: isize, _center: NativeWindowCenter) -> io::Result<()> {
        unsupported()
    }

    pub fn set_opacity(_handle: isize, _opacity: u8) -> io::Result<()> {
        unsupported()
    }

    pub fn set_mouse_through(_handle: isize, _enabled: bool) -> io::Result<()> {
        unsupported()
    }
}

/// Converts a doubled center and resized outer extent into an origin without losing negative
/// half-pixel coordinates to truncation toward zero.
#[cfg(any(windows, test))]
fn centered_outer_origin(
    center: NativeWindowCenter,
    width: i32,
    height: i32,
) -> Option<(i32, i32)> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let left = (center.x_twice - i64::from(width)).div_euclid(2);
    let top = (center.y_twice - i64::from(height)).div_euclid(2);
    Some((i32::try_from(left).ok()?, i32::try_from(top).ok()?))
}

#[cfg(test)]
mod tests {
    use super::{
        NativeWindowCenter, PIN_WINDOW_MAX_WIDTH, PIN_WINDOW_MIN_WIDTH, centered_outer_origin,
        compositor_flush_needed_after_hide, scaled_extent,
    };

    #[cfg(not(windows))]
    #[test]
    fn unimplemented_native_controls_report_unsupported() {
        use super::*;

        let center = NativeWindowCenter {
            x_twice: 24,
            y_twice: 48,
        };
        for handle in [0, 42, -1] {
            let results = [
                hide(handle),
                hide_and_flush_if_changed(handle),
                flush_after_visibility_change(),
                restore(handle),
                show(handle),
                make_topmost(handle),
                make_not_topmost(handle),
                recenter_window(handle, center),
                set_opacity(handle, 128),
                set_mouse_through(handle, true),
                set_mouse_through(handle, false),
            ];
            for result in results {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Unsupported);
            }
            assert_eq!(
                snapshot_window_center(handle).unwrap_err().kind(),
                io::ErrorKind::Unsupported
            );
        }
    }

    #[test]
    fn repeated_hide_skips_the_compositor_wait() {
        assert!(compositor_flush_needed_after_hide(true));
        assert!(!compositor_flush_needed_after_hide(false));
    }

    #[test]
    fn pin_window_zoom_scales_and_clamps_the_window_extent() {
        assert_eq!(
            scaled_extent(400, 1.25, PIN_WINDOW_MIN_WIDTH, PIN_WINDOW_MAX_WIDTH),
            500
        );
        assert_eq!(
            scaled_extent(100, 0.8, PIN_WINDOW_MIN_WIDTH, PIN_WINDOW_MAX_WIDTH),
            180
        );
        assert_eq!(
            scaled_extent(3_500, 1.25, PIN_WINDOW_MIN_WIDTH, PIN_WINDOW_MAX_WIDTH),
            PIN_WINDOW_MAX_WIDTH
        );
    }

    #[test]
    fn invalid_pin_window_zoom_factor_keeps_the_current_extent() {
        assert_eq!(
            scaled_extent(400, 0.0, PIN_WINDOW_MIN_WIDTH, PIN_WINDOW_MAX_WIDTH),
            400
        );
        assert_eq!(
            scaled_extent(400, f32::NAN, PIN_WINDOW_MIN_WIDTH, PIN_WINDOW_MAX_WIDTH),
            400
        );
    }

    #[test]
    fn pin_recenter_handles_odd_extents_and_negative_display_coordinates() {
        let center = NativeWindowCenter {
            x_twice: -21,
            y_twice: 19,
        };

        assert_eq!(centered_outer_origin(center, 5, 4), Some((-13, 7)));
        assert_eq!(2 * -13 + 5, -21);
        assert_eq!(2 * 7 + 4, 18);
        assert_eq!(centered_outer_origin(center, 0, 4), None);
    }

    #[cfg(windows)]
    #[test]
    fn mouse_through_style_preserves_other_extended_window_flags() {
        use super::platform::mouse_through_style;
        use windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TRANSPARENT;

        let other_style = 0x1000isize;
        let enabled = mouse_through_style(other_style, true);
        assert_eq!(enabled & other_style, other_style);
        assert_ne!(enabled & WS_EX_TRANSPARENT as isize, 0);
        assert_eq!(mouse_through_style(enabled, false), other_style);
    }
}
