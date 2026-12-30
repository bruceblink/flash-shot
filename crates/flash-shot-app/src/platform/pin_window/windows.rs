//! Windows 贴图窗口继续使用原有窗口控制接口。

use crate::platform::window_visibility;
use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::io;

pub struct PinWindow(isize);
pub type PinCenter = window_visibility::NativeWindowCenter;

impl PinWindow {
    pub fn from_window(window: &Window) -> Option<Self> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(Self(handle.hwnd.get())),
            _ => None,
        }
    }

    pub fn center(&self) -> io::Result<PinCenter> {
        window_visibility::snapshot_window_center(self.0)
    }
    pub fn recenter(&self, center: PinCenter) -> io::Result<()> {
        window_visibility::recenter_window(self.0, center)
    }
    pub fn opacity(&self, opacity: u8) -> io::Result<()> {
        window_visibility::set_opacity(self.0, opacity)
    }
    pub fn mouse_through(&self, enabled: bool) -> io::Result<()> {
        window_visibility::set_mouse_through(self.0, enabled)
    }
    pub fn hide(&self) -> io::Result<()> {
        window_visibility::hide(self.0)
    }
    pub fn show(&self) -> io::Result<()> {
        window_visibility::show(self.0)
    }
}
