//! Explicit user-triggered wheel input for assisted scroll capture.

use std::io;

use flash_shot_domain::domain::geometry::PhysicalPoint;

pub const DEFAULT_SCROLL_NOTCHES: i32 = -3;

pub use platform::ScrollCursorRestore;

/// Moves the cursor to the viewport, submits one wheel event, and returns the
/// cursor restoration lease. Retain the lease until the existing scroll settle
/// interval ends; dropping it also performs conditional restoration on cancel.
/// Never submit a second wheel event to recover a partial input failure.
pub fn scroll_notches_at(target: PhysicalPoint, notches: i32) -> io::Result<ScrollCursorRestore> {
    let delta = wheel_delta(notches)?;
    platform::scroll_notches_at(target, delta)
}

fn wheel_delta(notches: i32) -> io::Result<i32> {
    if notches == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "scroll notch count must not be zero",
        ));
    }
    notches
        .checked_mul(120)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "scroll amount overflow"))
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
    use super::{PhysicalPoint, cursor_restore_allowed, point_in_rect};
    use std::{io, mem::size_of};
    use windows_sys::Win32::{
        Foundation::{POINT, RECT},
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_WHEEL, MOUSEINPUT,
                SendInput, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
            },
            WindowsAndMessaging::{
                GetClipCursor, GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN,
                SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetCursorPos,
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
                // SAFETY: original was obtained from GetCursorPos before the wheel request.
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

    fn wheel_input(delta: i32) -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    mouseData: delta as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    ..Default::default()
                },
            },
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

        let cursor = ScrollCursorRestore {
            original,
            target,
            armed: true,
        };
        // Position synchronously and verify the actual point before injecting the wheel.
        // SAFETY: target was checked against the desktop and cursor clip above.
        if unsafe { SetCursorPos(target.x, target.y) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let actual = cursor_position()?;
        if actual != target {
            // The readback may reflect clipping or a user's subsequent move.
            // Refuse the wheel and do not claim an unverified cursor position.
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
        let input = wheel_input(delta);
        // SAFETY: input is an initialized single MOUSEINPUT record, live for this call.
        if unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) } != 1 {
            return Err(io::Error::last_os_error());
        }

        // SendInput acceptance is not proof of routing. Keeping the cursor at
        // the target until the caller's settle timer expires gives the target
        // window time to consume the wheel message. The prior move/wheel/restore
        // batch failed this exact native acceptance oracle (fixture offset 0).
        Ok(cursor)
    }

    #[cfg(test)]
    #[test]
    fn native_scroll_wheel_event_preserves_signed_notches_without_restore() {
        let input = wheel_input(super::wheel_delta(-3).unwrap());
        assert_eq!(input.r#type, INPUT_MOUSE);
        // SAFETY: wheel_input initialized the MOUSEINPUT member.
        let mouse = unsafe { input.Anonymous.mi };
        assert_eq!(mouse.dwFlags, MOUSEEVENTF_WHEEL);
        assert_eq!(mouse.mouseData as i32, -360);
        assert_eq!(mouse.dx, 0);
        assert_eq!(mouse.dy, 0);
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
    fn scroll_wheel_delta_rejects_overflow_and_preserves_direction() {
        assert_eq!(wheel_delta(-3).unwrap(), -360);
        assert_eq!(wheel_delta(3).unwrap(), 360);
        assert!(wheel_delta(i32::MAX).is_err());
        assert!(wheel_delta(i32::MIN).is_err());
    }
}
