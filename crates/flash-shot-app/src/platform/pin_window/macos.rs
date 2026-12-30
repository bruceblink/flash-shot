//! 从 GPUI 窗口获取 AppKit 窗口。

#[path = "macos/native.rs"]
mod native;
pub use native::{PinCenter, PinWindow};

use super::centered_origin;
use gpui::Window;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_app_kit::NSView;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

impl PinWindow {
    pub fn from_window(window: &Window) -> Option<Self> {
        let _main = MainThreadMarker::new()?;
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: GPUI 在当前主线程调用期间持有此 NSView。
        let view = unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }?;
        Some(Self::from_native(view.window()?))
    }
}
