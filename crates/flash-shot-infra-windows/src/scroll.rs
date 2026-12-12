//! Explicit user-triggered wheel input for assisted scroll capture.

use std::io;

use flash_shot_domain::domain::geometry::PhysicalPoint;

pub const DEFAULT_SCROLL_NOTCHES: i32 = -3;

/// Queues a temporary move to `target`, bounded vertical wheel input, and a move back to
/// the original cursor position in one ordered native input batch.
///
/// This is intentionally invoked only by an explicit control in the manual scroll workflow.
pub fn scroll_notches_at(target: PhysicalPoint, notches: i32) -> io::Result<()> {
    if notches == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "scroll notch count must not be zero",
        ));
    }
    platform::scroll_notches_at(target, notches)
}

#[cfg(any(windows, test))]
/// Pick a normalized coordinate inside the physical pixel's interval, including on
/// displays with negative origins. Reject coordinates that cannot be represented exactly.
fn normalized_axis(value: i32, origin: i32, extent: i32) -> io::Result<i32> {
    let offset = i64::from(value) - i64::from(origin);
    if !(1..=65_536).contains(&extent) || offset < 0 || offset >= i64::from(extent) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "scroll cursor coordinate outside representable virtual desktop",
        ));
    }
    let extent = extent as u64;
    let offset = offset as u64;
    let first = (offset * 65_536).div_ceil(extent);
    let last = ((offset + 1) * 65_536).div_ceil(extent) - 1;
    Ok(((first + last) / 2) as i32)
}

#[cfg(windows)]
mod platform {
    use super::{PhysicalPoint, normalized_axis};
    use std::{io, mem::size_of};
    use windows_sys::Win32::{
        Foundation::{POINT, RECT},
        UI::{
            Input::KeyboardAndMouse::{
                INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE,
                MOUSEEVENTF_MOVE_NOCOALESCE, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
                MOUSEINPUT, SendInput,
            },
            WindowsAndMessaging::{
                GetClipCursor, GetCursorPos, GetSystemMetrics, SM_CXVIRTUALSCREEN,
                SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetCursorPos,
            },
        },
    };

    const WHEEL_DELTA: i32 = 120;

    #[derive(Clone, Copy)]
    struct Desktop {
        left: i32,
        top: i32,
        width: i32,
        height: i32,
    }

    fn absolute_move(point: PhysicalPoint, desktop: Desktop) -> io::Result<INPUT> {
        Ok(INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: normalized_axis(point.x, desktop.left, desktop.width)?,
                    dy: normalized_axis(point.y, desktop.top, desktop.height)?,
                    dwFlags: MOUSEEVENTF_MOVE
                        | MOUSEEVENTF_ABSOLUTE
                        | MOUSEEVENTF_VIRTUALDESK
                        | MOUSEEVENTF_MOVE_NOCOALESCE,
                    ..Default::default()
                },
            },
        })
    }

    fn ordered_inputs(
        target: PhysicalPoint,
        original: PhysicalPoint,
        desktop: Desktop,
        notches: i32,
    ) -> io::Result<[INPUT; 3]> {
        let mouse_data = notches
            .checked_mul(WHEEL_DELTA)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "scroll amount overflow"))?
            as u32;
        Ok([
            absolute_move(target, desktop)?,
            INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        mouseData: mouse_data,
                        dwFlags: MOUSEEVENTF_WHEEL,
                        ..Default::default()
                    },
                },
            },
            absolute_move(original, desktop)?,
        ])
    }

    pub fn scroll_notches_at(target: PhysicalPoint, notches: i32) -> io::Result<()> {
        let mut original = POINT::default();
        // SAFETY: these synchronous native queries use writable local storage.
        if unsafe { GetCursorPos(&mut original) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut clip = RECT::default();
        if unsafe { GetClipCursor(&mut clip) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if target.x < clip.left
            || target.x >= clip.right
            || target.y < clip.top
            || target.y >= clip.bottom
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "scroll target is outside cursor clip",
            ));
        }
        // SAFETY: GetSystemMetrics only reads the virtual desktop geometry.
        let desktop = unsafe {
            Desktop {
                left: GetSystemMetrics(SM_XVIRTUALSCREEN),
                top: GetSystemMetrics(SM_YVIRTUALSCREEN),
                width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
                height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
            }
        };
        let inputs = ordered_inputs(
            target,
            PhysicalPoint {
                x: original.x,
                y: original.y,
            },
            desktop,
            notches,
        )?;
        // SendInput inserts a batch serially. A synchronous SetCursorPos immediately after
        // a queued wheel can restore the pointer before the wheel is routed. Put both
        // pointer movements in the same input stream as the wheel instead.
        // SAFETY: all three INPUTs are initialized MOUSEINPUT records, live for this call.
        let accepted = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        };
        if accepted == inputs.len() as u32 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        // Never retry a partial wheel batch: it could scroll twice. If any input was
        // accepted, queue only the original-position move to unwind the partial batch.
        // SAFETY: the last initialized record is the original-position move.
        if accepted > 0 && unsafe { SendInput(1, &inputs[2], size_of::<INPUT>() as i32) } != 1 {
            let restore = io::Error::last_os_error();
            // Best-effort emergency restoration on the error path only.
            // SAFETY: original was read from the current desktop before input.
            let restored = unsafe { SetCursorPos(original.x, original.y) } != 0;
            return Err(io::Error::other(format!(
                "scroll input accepted {accepted}/3 events ({error}); queued cursor restore failed ({restore}); direct restore succeeded={restored}"
            )));
        }
        Err(io::Error::other(format!(
            "scroll input accepted {accepted}/3 events: {error}"
        )))
    }

    #[cfg(test)]
    #[test]
    fn ordered_wheel_batch_moves_scrolls_and_restores_without_duplicate_wheel() {
        let desktop = Desktop {
            left: -1024,
            top: -200,
            width: 2048,
            height: 1000,
        };
        let target = PhysicalPoint { x: -512, y: 100 };
        let original = PhysicalPoint { x: 600, y: 650 };
        let inputs = ordered_inputs(target, original, desktop, -3).unwrap();
        assert!(inputs.iter().all(|input| input.r#type == INPUT_MOUSE));
        // SAFETY: ordered_inputs constructs all union members as MOUSEINPUT.
        let [first, wheel, last] = inputs.map(|input| unsafe { input.Anonymous.mi });
        let move_flags = MOUSEEVENTF_MOVE
            | MOUSEEVENTF_ABSOLUTE
            | MOUSEEVENTF_VIRTUALDESK
            | MOUSEEVENTF_MOVE_NOCOALESCE;
        assert_eq!(first.dwFlags, move_flags);
        assert_eq!(wheel.dwFlags, MOUSEEVENTF_WHEEL);
        assert_eq!(wheel.mouseData as i32, -360);
        assert_eq!(last.dwFlags, move_flags);
        assert_eq!(
            first.dx,
            normalized_axis(target.x, desktop.left, desktop.width).unwrap()
        );
        assert_eq!(
            last.dy,
            normalized_axis(original.y, desktop.top, desktop.height).unwrap()
        );
        assert!(ordered_inputs(target, original, desktop, i32::MAX).is_err());
    }
}

#[cfg(not(windows))]
mod platform {
    use super::PhysicalPoint;
    use std::io;

    pub fn scroll_notches_at(_target: PhysicalPoint, _notches: i32) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "assisted scrolling is currently Windows-only",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{PhysicalPoint, normalized_axis, scroll_notches_at};

    #[test]
    fn scroll_absolute_coordinates_cover_each_pixel_and_reject_invalid_targets() {
        for extent in [1, 768, 1024, 1920, 3840, 65535, 65536] {
            let origin = -4096;
            for offset in 0..extent {
                let normalized = normalized_axis(origin + offset, origin, extent).unwrap();
                assert!((0..=65535).contains(&normalized));
                assert_eq!(
                    i64::from(normalized) * i64::from(extent) / 65_536,
                    i64::from(offset)
                );
            }
            assert!(normalized_axis(origin - 1, origin, extent).is_err());
            assert!(normalized_axis(origin + extent, origin, extent).is_err());
        }
        assert!(normalized_axis(0, 0, 0).is_err());
        assert!(normalized_axis(0, 0, 65537).is_err());
        assert!(normalized_axis(i32::MAX, i32::MIN, 1024).is_err());
    }

    #[test]
    fn zero_notches_are_rejected_without_injecting_input() {
        let error = scroll_notches_at(PhysicalPoint { x: 0, y: 0 }, 0).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }
}
