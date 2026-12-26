//! Explicit user-triggered wheel input for assisted scroll capture.

use std::io;

use flash_shot_domain::domain::geometry::PhysicalPoint;

pub const DEFAULT_SCROLL_NOTCHES: i32 = -3;

pub use platform::ScrollCursorRestore;

/// Moves the pointer to the selected viewport and posts one wheel message to its HWND.
/// Retain the returned cursor lease through the settle interval.
pub fn scroll_notches_at(target: PhysicalPoint, notches: i32) -> io::Result<ScrollCursorRestore> {
    platform::scroll_notches_at(target, wheel_delta(notches)?)
}

/// Validates a wheel count and converts it to the signed Win32 wheel delta.
fn wheel_delta(notches: i32) -> io::Result<i32> {
    if notches == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "scroll notch count must not be zero",
        ));
    }
    notches
        .checked_mul(120)
        .filter(|delta| i16::try_from(*delta).is_ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "scroll amount is out of range"))
}

/// Packs a WM_MOUSEWHEEL message using signed screen coordinates and a signed high-word delta.
#[cfg(any(windows, test))]
fn wheel_message_parameters(delta: i32, target: PhysicalPoint) -> io::Result<(usize, isize)> {
    let delta = i16::try_from(delta).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "wheel delta does not fit WM_MOUSEWHEEL",
        )
    })?;
    let x = i16::try_from(target.x).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "wheel x coordinate is outside WM_MOUSEWHEEL range",
        )
    })?;
    let y = i16::try_from(target.y).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "wheel y coordinate is outside WM_MOUSEWHEEL range",
        )
    })?;
    let wparam = usize::from(delta as u16) << 16;
    let lparam = ((u32::from(y as u16) << 16) | u32::from(x as u16)) as isize;
    Ok((wparam, lparam))
}

#[cfg(any(windows, test))]
fn cursor_restore_allowed(
    original: PhysicalPoint,
    target: PhysicalPoint,
    current: PhysicalPoint,
    buttons_down: bool,
) -> bool {
    original != target && current == target && !buttons_down
}

#[cfg(any(windows, test))]
fn point_in_rect(point: PhysicalPoint, left: i32, top: i32, right: i32, bottom: i32) -> bool {
    point.x >= left && point.x < right && point.y >= top && point.y < bottom
}

#[cfg(windows)]
mod platform {
    use super::{PhysicalPoint, cursor_restore_allowed, point_in_rect, wheel_message_parameters};
    use std::io;
    use windows_sys::Win32::{
        Foundation::{POINT, RECT},
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
            },
            WindowsAndMessaging::{
                GetClipCursor, GetCursorPos, GetSystemMetrics, PostMessageW, SM_CXVIRTUALSCREEN,
                SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetCursorPos,
                WM_MOUSEWHEEL, WindowFromPoint,
            },
        },
    };

    fn cursor_position() -> io::Result<PhysicalPoint> {
        let mut point = POINT::default();
        // SAFETY: point is valid writable storage for this synchronous query.
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(PhysicalPoint {
            x: point.x,
            y: point.y,
        })
    }

    fn mouse_buttons_down() -> bool {
        [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
            .into_iter()
            // SAFETY: GetAsyncKeyState is a read-only query of the current input state.
            .any(|key| unsafe { GetAsyncKeyState(i32::from(key)) } < 0)
    }

    #[must_use = "retain the cursor lease through the scroll settle interval"]
    #[derive(Debug)]
    pub struct ScrollCursorRestore {
        original: PhysicalPoint,
        target: PhysicalPoint,
        armed: bool,
    }

    impl ScrollCursorRestore {
        /// Restores only a cursor still at our temporary target. Preserve a
        /// user's subsequent movement or mouse press instead of forcing a move.
        pub fn restore(mut self) -> io::Result<()> {
            self.restore_if_owned()
        }

        fn restore_if_owned(&mut self) -> io::Result<()> {
            if !self.armed {
                return Ok(());
            }
            self.armed = false;
            if cursor_restore_allowed(
                self.original,
                self.target,
                cursor_position()?,
                mouse_buttons_down(),
            ) {
                // SAFETY: original was obtained from GetCursorPos before the scroll request.
                if unsafe { SetCursorPos(self.original.x, self.original.y) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                if cursor_position()? != self.original {
                    return Err(io::Error::other(
                        "scroll cursor restoration was clipped or interrupted",
                    ));
                }
            }
            Ok(())
        }
    }

    impl Drop for ScrollCursorRestore {
        fn drop(&mut self) {
            if let Err(error) = self.restore_if_owned() {
                log::warn!(target: "flash_shot::scroll", "scroll_cursor_restore_failed error={error}");
            }
        }
    }

    pub fn scroll_notches_at(target: PhysicalPoint, delta: i32) -> io::Result<ScrollCursorRestore> {
        let original = cursor_position()?;
        let mut clip = RECT::default();
        // SAFETY: clip is valid writable storage for the current cursor restriction.
        if unsafe { GetClipCursor(&mut clip) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: GetSystemMetrics only reads the virtual desktop geometry.
        let (left, top, width, height) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        let right = left.checked_add(width);
        let bottom = top.checked_add(height);
        if width <= 0
            || height <= 0
            || !right
                .zip(bottom)
                .is_some_and(|(right, bottom)| point_in_rect(target, left, top, right, bottom))
            || !point_in_rect(target, clip.left, clip.top, clip.right, clip.bottom)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "scroll target is outside the virtual desktop or cursor clip",
            ));
        }
        if mouse_buttons_down() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "release the mouse buttons before assisted scrolling",
            ));
        }
        let (wparam, lparam) = wheel_message_parameters(delta, target)?;
        let mut cursor = ScrollCursorRestore {
            original,
            target,
            armed: true,
        };
        // Position synchronously and verify the actual point before routing the message.
        // SAFETY: target was checked against the desktop and cursor clip above.
        if unsafe { SetCursorPos(target.x, target.y) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let actual = cursor_position()?;
        if actual != target {
            // Do not route wheel input to a clipped or changed pointer location.
            cursor.target = actual;
            return Err(io::Error::other(
                "scroll cursor did not reach the requested target",
            ));
        }
        if mouse_buttons_down() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "mouse button pressed before assisted scroll input",
            ));
        }
        // Use the actual window under the verified pointer. SendInput's synthetic wheel
        // remained at offset zero in the isolated desktop even with mouse-position routing
        // enabled. Posting WM_MOUSEWHEEL directly makes the target HWND explicit and avoids
        // relying on foreground-vs-hover routing policy. The screen coordinates in lParam
        // preserve the normal WM_MOUSEWHEEL contract; DefWindowProc can forward child messages.
        let target_window = unsafe {
            WindowFromPoint(POINT {
                x: target.x,
                y: target.y,
            })
        };
        if target_window.is_null() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no target window exists under the assisted scroll cursor",
            ));
        }
        // SAFETY: target_window was returned by WindowFromPoint and the message parameters
        // were range-checked above. PostMessageW copies both scalar parameters into its queue.
        if unsafe { PostMessageW(target_window, WM_MOUSEWHEEL, wparam, lparam) } == 0 {
            return Err(io::Error::other(format!(
                "posting WM_MOUSEWHEEL to {target_window:?} failed: {}",
                io::Error::last_os_error()
            )));
        }
        Ok(cursor)
    }
}

#[cfg(not(windows))]
mod platform {
    use super::PhysicalPoint;
    use std::io;

    #[must_use = "retain the cursor lease through the scroll settle interval"]
    #[derive(Debug)]
    pub struct ScrollCursorRestore;

    impl ScrollCursorRestore {
        pub fn restore(self) -> io::Result<()> {
            Ok(())
        }
    }

    pub fn scroll_notches_at(
        _target: PhysicalPoint,
        _delta: i32,
    ) -> io::Result<ScrollCursorRestore> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "assisted scrolling is currently Windows-only",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        PhysicalPoint, cursor_restore_allowed, point_in_rect, scroll_notches_at, wheel_delta,
        wheel_message_parameters,
    };

    #[test]
    fn scroll_cursor_restore_does_not_override_user_input() {
        let original = PhysicalPoint { x: 600, y: 650 };
        let target = PhysicalPoint { x: -512, y: 100 };
        assert!(cursor_restore_allowed(original, target, target, false));
        assert!(!cursor_restore_allowed(original, target, original, false));
        assert!(!cursor_restore_allowed(original, target, target, true));
        assert!(!cursor_restore_allowed(target, target, target, false));
    }

    #[test]
    fn scroll_target_within_virtual_desktop_and_clip() {
        let inside = PhysicalPoint { x: -1024, y: -200 };
        assert!(point_in_rect(inside, -1024, -200, 1024, 800));
        assert!(!point_in_rect(inside, -1023, -200, 1024, 800));
        assert!(!point_in_rect(
            PhysicalPoint { x: 1024, y: 0 },
            -1024,
            -200,
            1024,
            800
        ));
        assert!(!point_in_rect(
            PhysicalPoint { x: 0, y: 800 },
            -1024,
            -200,
            1024,
            800
        ));
        assert!(!point_in_rect(inside, -1024, -200, -1024, 800));
    }

    #[test]
    fn zero_notches_are_rejected_without_injecting_input() {
        let error = scroll_notches_at(PhysicalPoint { x: 0, y: 0 }, 0).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn wheel_message_preserves_signed_delta_and_screen_coordinates() {
        let target = PhysicalPoint { x: -512, y: 100 };
        let (wparam, lparam) = wheel_message_parameters(-360, target).unwrap();
        assert_eq!((wparam >> 16) as u16 as i16, -360);
        assert_eq!((wparam & 0xFFFF) as u16, 0);
        let packed = lparam as u32;
        assert_eq!(packed as u16 as i16, -512);
        assert_eq!((packed >> 16) as u16 as i16, 100);
        assert!(wheel_message_parameters(-360, PhysicalPoint { x: 32768, y: 0 }).is_err());
        assert!(wheel_message_parameters(-360, PhysicalPoint { x: 0, y: -32769 }).is_err());
        assert!(wheel_message_parameters(i32::MAX, target).is_err());
    }

    #[test]
    fn scroll_wheel_delta_rejects_overflow_and_preserves_direction() {
        assert_eq!(wheel_delta(-3).unwrap(), -360);
        assert_eq!(wheel_delta(3).unwrap(), 360);
        assert!(wheel_delta(i32::MAX).is_err());
        assert!(wheel_delta(i32::MIN).is_err());
        assert_eq!(
            wheel_message_parameters(-360, PhysicalPoint { x: -512, y: 100 })
                .unwrap()
                .0
                >> 16,
            0xFE98
        );
    }
}
