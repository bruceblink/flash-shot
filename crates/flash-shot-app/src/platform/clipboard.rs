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
        flash_shot_infra_windows::clipboard::SystemClipboard.copy_text(text)
    }
}

#[cfg(target_os = "macos")]
impl SystemClipboard {
    /// Image reading remains on the existing platform adapter until it is ported.
    pub fn read_image(&self) -> std::io::Result<flash_shot_platform::capture::CaptureFrame> {
        flash_shot_infra_windows::clipboard::SystemClipboard.read_image()
    }
}
