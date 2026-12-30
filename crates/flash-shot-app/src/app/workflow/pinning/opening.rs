//! 剪贴板和原始图像贴图窗口的打开流程。

use super::*;

impl FlashShotApp {
    /// Reads the current clipboard image away from the UI thread and pins only the latest request.
    pub(in crate::app) fn pin_clipboard_image(&mut self, cx: &mut Context<Self>) {
        if self.clipboard_write_lease.is_some() {
            let action = self
                .settings
                .locale
                .text(UiText::ClipboardActionClipboardImagePin);
            self.status = self
                .settings
                .locale
                .format_template(UiText::ClipboardBusy, &[("action", action)]);
            cx.notify();
            return;
        }
        if self.pending_window_opens != 0
            || self.clipboard_pin_generation.is_some()
            || self.full_screen_copy_generation.is_some()
            || self.full_screen_save_generation.is_some()
            || self.full_screen_pin_generation.is_some()
            || self.history_reader.is_some()
            || self.delayed_capture_generation.is_some()
            || self.session.state() != CaptureSessionState::Idle
        {
            return;
        }
        self.operation_generation = self.operation_generation.wrapping_add(1);
        let generation = self.operation_generation;
        self.clipboard_pin_generation = Some(generation);
        self.status = self
            .settings
            .locale
            .text(UiText::ClipboardPinInProgress)
            .to_owned();
        self.hide_settings_window();
        cx.notify();

        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(
                        async move { SystemClipboard.read_image().and_then(prepare_pinned_frame) },
                    )
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_pin_clipboard_image(result, generation, cx)
                    });
                }
            }
        })
        .detach();
    }

    fn finish_pin_clipboard_image(
        &mut self,
        result: std::io::Result<PreparedPinnedFrame>,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        if !claim_idle_completion(
            &mut self.clipboard_pin_generation,
            self.operation_generation,
            generation,
            self.session.state(),
        ) {
            return;
        }
        match result {
            Ok(prepared) => self.open_prepared_pinned_frame(
                prepared,
                UiText::PinClipboardOpened,
                Some(UiText::PinClipboardFailed),
                false,
                cx,
            ),
            Err(error) => {
                let error_detail = error.to_string();
                self.status = self
                    .settings
                    .locale
                    .format_template(UiText::PinClipboardError, &[("error", &error_detail)]);
                log::warn!(target: "flash_shot::pinned", "clipboard_pin_failed error={error}");
                #[cfg(target_os = "macos")]
                self.show_settings_window(cx);
                self.notify_user(
                    self.settings.locale.text(UiText::AppName),
                    self.settings.locale.text(UiText::PinClipboardFailed),
                );
                cx.notify();
            }
        }
    }

    /// Opens one reusable always-on-top image window from an already decoded frame.
    pub(in crate::app) fn open_pinned_frame(
        &mut self,
        pinned_frame: CaptureFrame,
        success_status: UiText,
        failure_notification: Option<UiText>,
        show_saved_feedback: bool,
        cx: &mut Context<Self>,
    ) {
        let pinned = match render_image_from_capture(&pinned_frame) {
            Ok(image) => image,
            Err(error) => {
                let error_detail = error.to_string();
                self.status = self
                    .settings
                    .locale
                    .format_template(UiText::PinRenderFailed, &[("error", &error_detail)]);
                if let Some(message) = failure_notification {
                    self.notify_user(
                        self.settings.locale.text(UiText::AppName),
                        self.settings.locale.text(message),
                    );
                }
                cx.notify();
                return;
            }
        };
        self.open_prepared_pinned_frame(
            PreparedPinnedFrame {
                frame: pinned_frame,
                image: pinned.image,
            },
            success_status,
            failure_notification,
            show_saved_feedback,
            cx,
        );
    }

    /// Opens a Pin after pixel preparation has completed, keeping native window work on the UI thread.
    pub(in crate::app::workflow) fn open_prepared_pinned_frame(
        &mut self,
        prepared: PreparedPinnedFrame,
        success_status: UiText,
        failure_notification: Option<UiText>,
        show_saved_feedback: bool,
        cx: &mut Context<Self>,
    ) {
        let PreparedPinnedFrame { frame, image } = prepared;
        #[cfg(target_os = "macos")]
        let window_size = crate::platform::pin_window::initial_size(frame.width, frame.height);
        #[cfg(not(target_os = "macos"))]
        let window_size = pinned_size(frame.width as f32, frame.height as f32);
        #[cfg(target_os = "macos")]
        let window_min_size = Some(crate::platform::pin_window::minimum_size());
        #[cfg(not(target_os = "macos"))]
        let window_min_size = None;
        let window_bounds = WindowBounds::centered(None, window_size, cx);
        let pinned_app = cx.entity();
        let pinned_colors = self.colors;
        let pinned_theme_mode = self.settings.theme_mode;
        let pinned_locale = self.settings.locale;
        let generation = self.operation_generation;
        self.pending_window_opens += 1;
        let task = cx.open_window(
            WindowOptions {
                window_bounds: Some(window_bounds),
                titlebar: None,
                focus: true,
                show: true,
                kind: if cfg!(target_os = "macos") {
                    WindowKind::Floating
                } else {
                    WindowKind::PopUp
                },
                is_movable: true,
                is_resizable: true,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Opaque,
                window_min_size,
                ..Default::default()
            },
            move |window, cx| {
                let pinned = cx.new(|cx| {
                    PinnedImage::new(
                        image,
                        frame,
                        pinned_app,
                        pinned_colors,
                        pinned_theme_mode,
                        pinned_locale,
                        cx,
                    )
                });
                if show_saved_feedback {
                    pinned.update(cx, |pinned, cx| pinned.finish_save_status(true, cx));
                }
                pinned.read(cx).focus_handle(cx).focus(window, cx);
                pinned
            },
        );
        cx.notify();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let result = task.await;
            cx.update(|cx| {
                let Some(this) = this.upgrade() else {
                    if let Ok(window) = result {
                        let _ = window.update(cx, |_, window, _| window.remove_window());
                    }
                    return;
                };
                this.update(cx, |app, cx| {
                    app.pending_window_opens -= 1;
                    if app.operation_generation != generation {
                        if let Ok(window) = result {
                            cx.defer(move |cx| {
                                let _ = window.update(cx, |_, window, _| window.remove_window());
                            });
                        }
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(window) => {
                            app.pinned_windows.push(window);
                            app.status = app.settings.locale.text(success_status).to_owned();
                        }
                        Err(error) => {
                            let error_detail = error.to_string();
                            app.status = app
                                .settings
                                .locale
                                .format_template(UiText::PinWindowOpenFailed, &[("error", &error_detail)]);
                            log::warn!(target: "flash_shot::pinned", "pinned_window_open_failed error={error}");
                            #[cfg(target_os = "macos")]
                            if success_status == UiText::PinClipboardOpened {
                                app.show_settings_window(cx);
                            }
                            if let Some(message) = failure_notification {
                                app.notify_user(
                                    app.settings.locale.text(UiText::AppName),
                                    app.settings.locale.text(message),
                                );
                            }
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Opens an isolated preview that exercises the Pin window's saved-state feedback for UI QA.
    pub(crate) fn open_pinned_saved_feedback_preview(&mut self, cx: &mut Context<Self>) {
        self.open_pinned_frame(
            pinned_saved_feedback_preview_frame(),
            UiText::PinSavedPreviewOpened,
            None,
            true,
            cx,
        );
    }
}
