//! Platform clipboard services.

#[cfg(not(target_os = "macos"))]
pub use flash_shot_infra_windows::clipboard::*;

#[cfg(target_os = "macos")]
#[path = "macos_clipboard.rs"]
mod macos_clipboard;

#[cfg(target_os = "macos")]
pub use flash_shot_infra_windows::clipboard::{ClipboardCommitGate, ClipboardService};

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClipboard;

#[cfg(target_os = "macos")]
impl ClipboardService for SystemClipboard {
    fn copy_image(
        &self,
        frame: &flash_shot_platform::capture::CaptureFrame,
    ) -> std::io::Result<()> {
        macos_clipboard::copy_image(frame, None).map(|_| ())
    }

    fn copy_image_cancellable(
        &self,
        frame: &flash_shot_platform::capture::CaptureFrame,
        gate: &dyn ClipboardCommitGate,
    ) -> std::io::Result<bool> {
        macos_clipboard::copy_image(frame, Some(gate))
    }

    fn copy_text(&self, text: &str) -> std::io::Result<()> {
        macos_clipboard::copy_text(text)
    }
}

#[cfg(target_os = "macos")]
impl SystemClipboard {
    /// 从 macOS 系统剪贴板读取图片，供贴图使用。
    pub fn read_image(&self) -> std::io::Result<flash_shot_platform::capture::CaptureFrame> {
        macos_clipboard::read_image()
    }
}
