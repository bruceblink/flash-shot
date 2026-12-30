//! 贴图窗口的缩放、显示与输入控制。

use super::*;
use crate::platform::pin_window::PinWindow;

impl PinnedImage {
    /// Scales the complete native window so the contained image remains undistorted.
    pub(in crate::app) fn zoom(&mut self, scale: f32, window: &mut Window, cx: &mut Context<Self>) {
        if !pin_geometry_change_allowed(self.locked) {
            self.show_operation_feedback(self.locale.text(UiText::PinLocked), cx);
            return;
        }
        let target = next_pin_zoom_size(window.bounds().size, self.pending_zoom_size, scale);
        self.pending_zoom_size = Some(target);
        let saved_center = PinWindow::from_window(window).and_then(|native| {
            match native.center() {
                Ok(center) => Some((native, center)),
                Err(error) => {
                    log::warn!(target: "flash_shot::pinned", "pinned_window_center_snapshot_failed error={error}");
                    None
                }
            }
        });
        // GPUI owns the drawable size and swap chain; resizing through it keeps native bounds,
        // rendered content, and pointer hit testing synchronized on the next platform tick.
        window.resize(target);
        if let Some((native, center)) = saved_center {
            // GPUI queues its native resize on this executor. Queueing a move-only task next
            // preserves the old center without re-entering WM_SIZE from the current callback.
            cx.foreground_executor()
                .spawn(async move {
                    if let Err(error) = native.recenter(center) {
                        log::warn!(target: "flash_shot::pinned", "pinned_window_recenter_failed error={error}");
                    }
                })
                .detach();
        }
        let feedback = if scale > 1.0 {
            self.locale.text(UiText::PinZoomedIn)
        } else {
            self.locale.text(UiText::PinZoomedOut)
        };
        self.show_operation_feedback(feedback, cx);
    }

    /// Toggles the Pin's drag region and programmatic zoom guard as one geometry state.
    pub(in crate::app) fn toggle_lock_mode(&mut self, cx: &mut Context<Self>) {
        let next = !self.locked;
        self.locked = next;
        self.pending_zoom_size = None;
        let status = if next {
            UiText::PinLocked
        } else {
            UiText::PinUnlocked
        };
        self.show_operation_feedback(self.locale.text(status), cx);
    }

    /// Exposes only the geometry lock state to isolated native acceptance reports.
    pub(in crate::app) const fn locked_for_acceptance(&self) -> bool {
        self.locked
    }

    /// Cycles through readable reference-image opacity levels without moving the window.
    pub(in crate::app) fn cycle_opacity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = next_pin_opacity(self.opacity);
        let feedback = match PinWindow::from_window(window) {
            Some(native) => match native.opacity(next) {
                Ok(()) => {
                    self.opacity = next;
                    pin_opacity_label(self.locale, next)
                }
                Err(error) => {
                    log::warn!(target: "flash_shot::pinned", "pinned_window_opacity_failed error={error}");
                    self.locale.text(UiText::PinOpacityChangeFailed)
                }
            },
            None => self.locale.text(UiText::PinOpacityUnavailable),
        };
        self.show_operation_feedback(feedback, cx);
    }

    /// Lets clicks reach the app below while this pinned image remains usable through Ctrl+M.
    pub(super) fn toggle_mouse_through(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = !self.mouse_through;
        let feedback = match PinWindow::from_window(window) {
            Some(native) => match native.mouse_through(next) {
                Ok(()) => {
                    self.mouse_through = next;
                    if next {
                        self.app.read(cx).notify_user(
                            self.locale.text(UiText::AppName),
                            self.locale.text(UiText::PinMouseThroughNotification),
                        );
                        self.locale.text(UiText::PinMouseThroughEnabled)
                    } else {
                        self.locale.text(UiText::PinMouseThroughDisabled)
                    }
                }
                Err(error) => {
                    log::warn!(target: "flash_shot::pinned", "pinned_window_mouse_through_failed error={error}");
                    self.locale.text(UiText::PinMouseThroughFailed)
                }
            },
            None => self.locale.text(UiText::PinMouseThroughUnavailable),
        };
        self.show_operation_feedback(feedback, cx);
    }

    pub(in crate::app) fn restore_mouse_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        if !self.mouse_through {
            return Ok(false);
        }
        let native = PinWindow::from_window(window).ok_or_else(|| {
            self.locale
                .text(UiText::PinWindowHandleUnavailable)
                .to_owned()
        })?;
        native
            .mouse_through(false)
            .map_err(|error| error.to_string())?;
        self.mouse_through = false;
        self.show_operation_feedback(self.locale.text(UiText::PinMouseThroughDisabled), cx);
        Ok(true)
    }

    /// Keeps one reference image visible without closing the user's other pinned captures.
    pub(in crate::app) fn hide_other_pinned_images(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let feedback = match gpui::Window::window_handle(window).downcast::<PinnedImage>() {
            Some(current_window) => {
                let hidden = self.app.update(cx, |app, cx| {
                    app.hide_other_pinned_windows(current_window, cx)
                });
                if hidden == 0 {
                    self.locale.text(UiText::PinNoOtherImages)
                } else {
                    self.locale.text(UiText::PinOtherImagesHidden)
                }
            }
            None => self.locale.text(UiText::PinWindowHandleUnavailable),
        };
        self.show_operation_feedback(feedback, cx);
    }

    /// Restores hidden reference images while preserving the active pin's keyboard focus.
    pub(in crate::app) fn show_all_pinned_images(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let feedback = match gpui::Window::window_handle(window).downcast::<PinnedImage>() {
            Some(current_window) => {
                let shown = self.app.update(cx, |app, cx| {
                    app.show_all_pinned_windows(current_window, cx)
                });
                if shown == 0 {
                    self.locale.text(UiText::PinNoImagesToShow)
                } else {
                    self.locale.text(UiText::PinAllImagesShown)
                }
            }
            None => self.locale.text(UiText::PinWindowHandleUnavailable),
        };
        self.show_operation_feedback(feedback, cx);
    }

    /// Closes this independent Pin; the app's post-close observer unregisters its exact window ID.
    pub(in crate::app) fn close(&mut self, window: &mut Window, _cx: &mut Context<Self>) {
        window.remove_window();
    }
}

pub(super) fn copy_pinned_image(
    frame: &CaptureFrame,
    clipboard: &(impl ClipboardService + ?Sized),
) -> std::io::Result<()> {
    clipboard.copy_image(frame)
}
