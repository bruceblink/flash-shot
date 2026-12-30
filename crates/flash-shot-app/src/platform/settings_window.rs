//! 设置窗口的原生显示控制。窗口操作只在 GPUI 主线程执行。

use gpui::Window;
use std::io;

#[cfg(target_os = "macos")]
mod platform {
    use super::{Window, io};
    use objc2::{MainThreadMarker, rc::Retained};
    use objc2_app_kit::{NSView, NSWindow};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// 持有原生窗口对象，避免在窗口关闭后使用失效的裸指针。
    pub struct SettingsWindow {
        window: Retained<NSWindow>,
        #[cfg(feature = "dev-tools")]
        id: gpui::WindowId,
    }

    impl SettingsWindow {
        pub fn from_window(window: &Window) -> Option<Self> {
            let _main = MainThreadMarker::new()?;
            let handle = HasWindowHandle::window_handle(window).ok()?;
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return None;
            };
            // SAFETY: GPUI 在当前主线程窗口回调中持有该 NSView。
            let view = unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }?;
            Some(Self {
                window: view.window()?,
                #[cfg(feature = "dev-tools")]
                id: gpui::Window::window_handle(window).window_id(),
            })
        }

        pub fn hide(&self, _flush: bool) -> io::Result<()> {
            self.window.orderOut(None);
            Ok(())
        }

        pub fn restore(&self) -> io::Result<()> {
            self.window.makeKeyAndOrderFront(None);
            Ok(())
        }

        #[cfg(feature = "dev-tools")]
        pub(crate) fn observation(&self) -> (gpui::WindowId, bool, bool) {
            (self.id, self.window.isVisible(), self.window.isKeyWindow())
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::{Window, io};
    use crate::platform::window_visibility;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// 保存 Windows 窗口句柄，沿用原有显示控制。
    pub struct SettingsWindow(isize);

    impl SettingsWindow {
        pub fn from_window(window: &Window) -> Option<Self> {
            match HasWindowHandle::window_handle(window).ok()?.as_raw() {
                RawWindowHandle::Win32(handle) => Some(Self(handle.hwnd.get())),
                _ => None,
            }
        }

        pub fn hide(&self, flush: bool) -> io::Result<()> {
            if flush {
                window_visibility::hide_and_flush_if_changed(self.0)
            } else {
                window_visibility::hide(self.0)
            }
        }

        pub fn restore(&self) -> io::Result<()> {
            window_visibility::restore(self.0)
        }
    }
}

pub use platform::SettingsWindow;
