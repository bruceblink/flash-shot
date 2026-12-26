//! 使用 Carbon 注册 macOS 全局快捷键。事件由 GPUI 的主线程事件循环处理。

use super::{CaptureShortcut, ShortcutAction, ShortcutBinding, ShortcutEvent, ShortcutKey};
use async_channel::{Receiver, Sender};
use objc2::MainThreadMarker;
use std::{ffi::c_void, io, ptr};

type Handle = *mut c_void;
type Status = i32;
const SIGNATURE: u32 = u32::from_be_bytes(*b"flsh");
const KEYBOARD_CLASS: u32 = u32::from_be_bytes(*b"keyb");
const HOTKEY_PRESSED: u32 = 5;
const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
const HOTKEY_ID_TYPE: u32 = u32::from_be_bytes(*b"hkid");
const EVENT_NOT_HANDLED: Status = -9874;

#[repr(C, packed(2))]
#[derive(Clone, Copy)]
struct HotkeyId {
    signature: u32,
    id: u32,
}

#[repr(C, packed(2))]
struct EventType {
    class: u32,
    kind: u32,
}

type Handler = unsafe extern "C" fn(Handle, Handle, *mut c_void) -> Status;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> Handle;
    fn InstallEventHandler(
        target: Handle,
        handler: Option<Handler>,
        count: usize,
        types: *const EventType,
        data: *mut c_void,
        result: *mut Handle,
    ) -> Status;
    fn RemoveEventHandler(handler: Handle) -> Status;
    fn RegisterEventHotKey(
        key: u32,
        modifiers: u32,
        id: HotkeyId,
        target: Handle,
        options: u32,
        result: *mut Handle,
    ) -> Status;
    fn UnregisterEventHotKey(hotkey: Handle) -> Status;
    fn GetEventParameter(
        event: Handle,
        name: u32,
        requested_type: u32,
        actual_type: *mut u32,
        size: usize,
        actual_size: *mut usize,
        data: *mut c_void,
    ) -> Status;
}

struct EventState {
    events: Sender<ShortcutEvent>,
    actions: Vec<ShortcutEvent>,
}

/// 持有注册句柄和回调数据，必须在主线程创建和释放。
pub struct GlobalShortcutService {
    handler: Handle,
    hotkeys: Vec<Handle>,
    state: Box<EventState>,
}

impl GlobalShortcutService {
    /// 通过与其他动作相同的注册流程注册截图快捷键。
    pub fn register_capture(
        shortcut: CaptureShortcut,
    ) -> io::Result<(Self, Receiver<ShortcutEvent>)> {
        Self::register(&[ShortcutBinding {
            action: ShortcutAction::Capture,
            shortcut,
        }])
    }

    pub fn register(bindings: &[ShortcutBinding]) -> io::Result<(Self, Receiver<ShortcutEvent>)> {
        if MainThreadMarker::new().is_none() {
            return Err(io::Error::other("macOS shortcuts require the main thread"));
        }
        if bindings.is_empty()
            || bindings.iter().enumerate().any(|(index, binding)| {
                bindings[index + 1..]
                    .iter()
                    .any(|other| binding.shortcut == other.shortcut)
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "shortcuts must be nonempty and distinct",
            ));
        }
        // 先核对所有键码，避免不支持的组合留下部分注册。
        let keys = bindings
            .iter()
            .map(|binding| native_key(binding.shortcut))
            .collect::<io::Result<Vec<_>>>()?;
        let (events, receiver) = async_channel::bounded(8);
        let mut service = Self {
            handler: ptr::null_mut(),
            hotkeys: Vec::with_capacity(bindings.len()),
            state: Box::new(EventState {
                events,
                actions: bindings
                    .iter()
                    .map(|binding| match binding.action {
                        ShortcutAction::Capture => ShortcutEvent::CaptureRequested,
                        ShortcutAction::FullScreen => ShortcutEvent::FullScreenRequested,
                        ShortcutAction::FocusedWindow => ShortcutEvent::FocusedWindowRequested,
                    })
                    .collect(),
            }),
        };
        let event_type = EventType {
            class: KEYBOARD_CLASS,
            kind: HOTKEY_PRESSED,
        };
        // SAFETY: Box 中的回调数据在移除事件处理器前一直有效。
        let status = unsafe {
            InstallEventHandler(
                GetApplicationEventTarget(),
                Some(handle_event),
                1,
                &event_type,
                (&mut *service.state as *mut EventState).cast(),
                &mut service.handler,
            )
        };
        if status != 0 {
            return Err(carbon_error("InstallEventHandler", status));
        }
        for (index, (key, modifiers)) in keys.into_iter().enumerate() {
            let mut hotkey = ptr::null_mut();
            // SAFETY: Carbon 写入句柄，服务负责释放所有成功注册的快捷键。
            let status = unsafe {
                RegisterEventHotKey(
                    key,
                    modifiers,
                    HotkeyId {
                        signature: SIGNATURE,
                        id: index as u32 + 1,
                    },
                    GetApplicationEventTarget(),
                    1,
                    &mut hotkey,
                )
            };
            if status != 0 {
                return Err(carbon_error("RegisterEventHotKey", status));
            }
            service.hotkeys.push(hotkey);
        }
        Ok((service, receiver))
    }

    pub fn is_active(&self) -> bool {
        !self.hotkeys.is_empty()
    }
}

impl Drop for GlobalShortcutService {
    fn drop(&mut self) {
        // SAFETY: 先注销快捷键，再移除处理器，最后释放回调数据。
        unsafe {
            for hotkey in self.hotkeys.drain(..) {
                UnregisterEventHotKey(hotkey);
            }
            if !self.handler.is_null() {
                RemoveEventHandler(self.handler);
            }
        }
    }
}

unsafe extern "C" fn handle_event(_next: Handle, event: Handle, data: *mut c_void) -> Status {
    let mut id = HotkeyId {
        signature: 0,
        id: 0,
    };
    // SAFETY: Carbon 提供有效事件，输出缓冲区具有 HotkeyId 的大小。
    let status = unsafe {
        GetEventParameter(
            event,
            DIRECT_OBJECT,
            HOTKEY_ID_TYPE,
            ptr::null_mut(),
            size_of::<HotkeyId>(),
            ptr::null_mut(),
            (&mut id as *mut HotkeyId).cast(),
        )
    };
    let signature = id.signature;
    let index = id.id.checked_sub(1).map(|value| value as usize);
    if status != 0 || signature != SIGNATURE || data.is_null() {
        return EVENT_NOT_HANDLED;
    }
    // SAFETY: InstallEventHandler 注册的 Box 在处理器移除前保持有效。
    let state = unsafe { &*data.cast::<EventState>() };
    let Some(action) = index.and_then(|index| state.actions.get(index)) else {
        return EVENT_NOT_HANDLED;
    };
    let _ = state.events.try_send(*action);
    0
}

fn carbon_error(operation: &str, status: Status) -> io::Error {
    io::Error::other(format!(
        "{operation} failed (OSStatus {status}); shortcut may be in use"
    ))
}

fn native_key(shortcut: CaptureShortcut) -> io::Result<(u32, u32)> {
    let (control, alt, shift) = shortcut.modifiers();
    let modifiers =
        (u32::from(control) * 4096) | (u32::from(alt) * 2048) | (u32::from(shift) * 512);
    // Carbon 的 ANSI 物理键码，按 A 到 Z 排列。
    const LETTERS: [u32; 26] = [
        0x00, 0x0b, 0x08, 0x02, 0x0e, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2e, 0x2d, 0x1f,
        0x23, 0x0c, 0x0f, 0x01, 0x11, 0x20, 0x09, 0x0d, 0x07, 0x10, 0x06,
    ];
    const FUNCTIONS: [u32; 20] = [
        0x7a, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6d, 0x67, 0x6f, 0x69, 0x6b, 0x71,
        0x6a, 0x40, 0x4f, 0x50, 0x5a,
    ];
    let key = match shortcut.key() {
        ShortcutKey::Letter(letter) => LETTERS
            .get((letter as usize).wrapping_sub('A' as usize))
            .copied(),
        ShortcutKey::Function(number) => {
            FUNCTIONS.get(usize::from(number).wrapping_sub(1)).copied()
        }
        ShortcutKey::PrintScreen => None,
    }
    .ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "this key is unavailable on macOS; choose a letter or F1–F20 shortcut",
        )
    })?;
    Ok((key, modifiers))
}

#[cfg(test)]
mod tests {
    use super::native_key;

    #[test]
    fn maps_shortcuts_to_carbon_key_codes() {
        assert_eq!(
            native_key("Ctrl+Shift+S".parse().unwrap()).unwrap(),
            (0x01, 4096 | 512)
        );
        assert_eq!(
            native_key("Alt+F12".parse().unwrap()).unwrap(),
            (0x6f, 2048)
        );
        assert_eq!(
            native_key("Shift+F20".parse().unwrap()).unwrap(),
            (0x5a, 512)
        );
    }

    #[test]
    fn rejects_keys_without_a_supported_mac_key_code() {
        for key in ["Ctrl+Print Screen", "Ctrl+F21", "Shift+F24"] {
            assert_eq!(
                native_key(key.parse().unwrap()).unwrap_err().kind(),
                std::io::ErrorKind::Unsupported
            );
        }
    }
}
