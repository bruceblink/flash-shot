//! macOS 贴图窗口持有 NSWindow，避免异步操作使用失效的裸指针。

use super::centered_origin;
use objc2::rc::Retained;
use objc2_app_kit::NSWindow;
use objc2_foundation::NSPoint;
use std::io;

pub struct PinWindow(Retained<NSWindow>);

#[derive(Clone, Copy)]
pub struct PinCenter(f64, f64);

impl PinWindow {
    pub(super) fn from_native(window: Retained<NSWindow>) -> Self {
        Self(window)
    }

    pub fn center(&self) -> io::Result<PinCenter> {
        let frame = self.0.frame();
        Ok(PinCenter(
            frame.origin.x + frame.size.width / 2.0,
            frame.origin.y + frame.size.height / 2.0,
        ))
    }

    pub fn recenter(&self, center: PinCenter) -> io::Result<()> {
        let frame = self.0.frame();
        let (x, y) = centered_origin((center.0, center.1), (frame.size.width, frame.size.height));
        self.0.setFrameOrigin(NSPoint::new(x, y));
        Ok(())
    }

    pub fn opacity(&self, opacity: u8) -> io::Result<()> {
        self.0.setAlphaValue(f64::from(opacity) / 255.0);
        Ok(())
    }

    pub fn mouse_through(&self, enabled: bool) -> io::Result<()> {
        self.0.setIgnoresMouseEvents(enabled);
        Ok(())
    }

    pub fn hide(&self) -> io::Result<()> {
        self.0.orderOut(None);
        Ok(())
    }

    pub fn show(&self) -> io::Result<()> {
        self.0.orderFrontRegardless();
        Ok(())
    }
}
