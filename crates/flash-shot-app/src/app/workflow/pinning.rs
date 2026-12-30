//! Clipboard and pinned-capture workflows.

use super::*;
use crate::i18n::UiText;
use crate::platform::pin_window::PinWindow;

/// Immutable pixels prepared before a Pin window is opened.
pub(in crate::app) struct PreparedPinnedFrame {
    pub(super) frame: CaptureFrame,
    pub(super) image: Arc<RenderImage>,
}

/// Converts captured pixels into the render image used by the Pin window.
/// This runs on the background executor before native window creation.
pub(super) fn prepare_pinned_frame(frame: CaptureFrame) -> std::io::Result<PreparedPinnedFrame> {
    let rendered = render_image_from_capture(&frame)?;
    Ok(PreparedPinnedFrame {
        frame,
        image: rendered.image,
    })
}

#[path = "pinning/opening.rs"]
mod opening;
#[path = "pinning/selection.rs"]
mod selection;

impl FlashShotApp {
    /// Hides every live pinned window except the focused reference image.
    /// Closed windows are dropped from the registry so later focus commands remain harmless.
    pub(in crate::app) fn hide_other_pinned_windows(
        &mut self,
        current_window: gpui::WindowHandle<PinnedImage>,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut hidden = 0;
        self.pinned_windows.retain(|pinned| {
            if is_current_pinned_window(pinned, current_window) {
                return true;
            }
            match pinned.update(cx, |_, window, _| -> Result<(), String> {
                PinWindow::from_window(window)
                    .ok_or_else(|| "Pinned window handle is unavailable".to_owned())
                    .and_then(|native| {
                        native.hide().map_err(|error| error.to_string())
                    })
            }) {
                Ok(Ok(())) => {
                    hidden += 1;
                    true
                }
                Ok(Err(error)) => {
                    log::warn!(target: "flash_shot::pinned", "pinned_window_hide_failed error={error}");
                    true
                }
                Err(error) => {
                    log::debug!(target: "flash_shot::pinned", "stale_pinned_window_removed error={error}");
                    false
                }
            }
        });
        hidden
    }

    /// Restores all live pinned references without stealing focus from the current image.
    pub(in crate::app) fn show_all_pinned_windows(
        &mut self,
        current_window: gpui::WindowHandle<PinnedImage>,
        cx: &mut Context<Self>,
    ) -> usize {
        let mut shown = 0;
        self.pinned_windows.retain(|pinned| {
            if is_current_pinned_window(pinned, current_window) {
                return true;
            }
            match pinned.update(cx, |_, window, _| -> Result<(), String> {
                let native = PinWindow::from_window(window)
                    .ok_or_else(|| "Pinned window handle is unavailable".to_owned())?;
                native.show().map_err(|error| error.to_string())?;
                Ok(())
            }) {
                Ok(Ok(())) => {
                    shown += 1;
                    true
                }
                Ok(Err(error)) => {
                    log::warn!(target: "flash_shot::pinned", "pinned_window_show_failed error={error}");
                    true
                }
                Err(error) => {
                    log::debug!(target: "flash_shot::pinned", "stale_pinned_window_removed error={error}");
                    false
                }
            }
        });
        shown
    }

    /// Removes exactly the Pin whose GPUI window is closing without probing sibling windows
    /// during native teardown, when otherwise-live handles can be temporarily unavailable.
    pub(in crate::app) fn unregister_pinned_window(
        &mut self,
        closing_id: gpui::WindowId,
        cx: &mut Context<Self>,
    ) -> bool {
        let removed = remove_pinned_window_by_id(&mut self.pinned_windows, closing_id);
        if removed {
            cx.notify();
        }
        removed
    }

    /// Defensively drops stale handles; normal closes are removed exactly by the app observer.
    #[cfg(windows)]
    pub(in crate::app) fn prune_closed_pinned_windows(&mut self, cx: &mut Context<Self>) {
        self.pinned_windows.retain(|pinned| match pinned.update(cx, |_, _, _| {}) {
            Ok(()) => true,
            Err(error) => {
                log::debug!(target: "flash_shot::pinned", "closed_pinned_window_removed error={error}");
                false
            }
        });
    }

    /// Provides a recovery route when a click-through pin no longer owns keyboard focus.
    pub(in crate::app) fn restore_pinned_window_input(&mut self, cx: &mut Context<Self>) {
        let mut restored = 0;
        self.pinned_windows.retain(|pinned| {
            match pinned.update(cx, |pinned, window, cx| {
                pinned.restore_mouse_input(window, cx)
            }) {
                Ok(Ok(true)) => {
                    restored += 1;
                    true
                }
                Ok(Ok(false)) => true,
                Ok(Err(error)) => {
                    log::warn!(target: "flash_shot::pinned", "pinned_window_input_restore_failed error={error}");
                    true
                }
                Err(error) => {
                    log::debug!(target: "flash_shot::pinned", "stale_pinned_window_removed error={error}");
                    false
                }
            }
        });
        let locale = self.settings.locale;
        self.status = if restored == 0 {
            locale
                .text(crate::i18n::UiText::NoPinnedWindowsNeededInputRecovery)
                .to_owned()
        } else {
            locale.pinned_window_input_restored(restored)
        };
        cx.notify();
    }
}

/// Skips the active Pin before nested updates because GPUI temporarily removes that window from
/// its app registry while dispatching the current Pin action.
fn is_current_pinned_window(
    candidate: &gpui::WindowHandle<PinnedImage>,
    current: gpui::WindowHandle<PinnedImage>,
) -> bool {
    *candidate == current
}

/// Applies the exact-ID registry rule independently from GPUI/native window state.
fn remove_pinned_window_by_id(
    windows: &mut Vec<gpui::WindowHandle<PinnedImage>>,
    closing_id: gpui::WindowId,
) -> bool {
    let previous_len = windows.len();
    windows.retain(|window| window.window_id() != closing_id);
    windows.len() != previous_len
}

/// Builds a patterned frame so native Pin screenshots show both the image surface and toolbar.
fn pinned_saved_feedback_preview_frame() -> CaptureFrame {
    const WIDTH: u32 = 760;
    const HEIGHT: u32 = 480;
    const BLOCK_SIZE: usize = 76;
    let stride = WIDTH as usize * 4;
    let mut pixels = vec![0_u8; stride * HEIGHT as usize];

    for y in 0..HEIGHT as usize {
        for x in 0..WIDTH as usize {
            let block_is_light = (x / BLOCK_SIZE + y / BLOCK_SIZE).is_multiple_of(2);
            let color = if block_is_light {
                [82, 104, 128, 255]
            } else {
                [49, 65, 82, 255]
            };
            let offset = y * stride + x * 4;
            pixels[offset..offset + 4].copy_from_slice(&color);
        }
    }

    CaptureFrame {
        bounds: PhysicalRect {
            left: 0,
            top: 0,
            right: WIDTH as i32,
            bottom: HEIGHT as i32,
        },
        width: WIDTH,
        height: HEIGHT,
        stride,
        format: crate::platform::capture::PixelFormat::Bgra8,
        pixels: Arc::from(pixels),
        capture_duration: Duration::ZERO,
        cpu_copy_count: 0,
    }
}

#[cfg(test)]
include!("pinning/tests.rs");
