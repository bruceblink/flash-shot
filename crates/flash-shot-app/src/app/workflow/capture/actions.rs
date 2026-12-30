//! 全屏截图的复制、保存和贴图。

use super::*;

impl FlashShotApp {
    pub(in crate::app) fn copy_full_screen(&mut self, cx: &mut Context<Self>) {
        if self.full_screen_copy_generation.is_some()
            || self.full_screen_save_generation.is_some()
            || self.full_screen_pin_generation.is_some()
            || self.clipboard_pin_generation.is_some()
            || self.history_reader.is_some()
            || self.delayed_capture_generation.is_some()
            || self.session.state() != CaptureSessionState::Idle
        {
            return;
        }
        if let Some(status) = capture_start_conflict_status(
            self.recording_control.is_some() || self.recording_acceptance_active,
            self.recording_start_in_flight,
            self.recording_stopping,
        ) {
            self.status = self.settings.locale.text(status).to_owned();
            cx.notify();
            return;
        }
        let Some(clipboard_write_id) =
            self.try_begin_clipboard_write(crate::i18n::UiText::ClipboardActionFullScreen, cx)
        else {
            return;
        };
        let generation = self.operation_generation;
        self.full_screen_copy_generation = Some(generation);
        self.status = self
            .settings
            .locale
            .text(crate::i18n::UiText::FullScreenCopyInProgress)
            .to_owned();
        self.hide_settings_window();
        cx.notify();

        let include_cursor = self.include_cursor;
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let frame = capture_virtual_desktop_frame(include_cursor)?;
                        SystemClipboard.copy_image(&frame)
                    })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_full_screen_copy(result, generation, clipboard_write_id, cx)
                    });
                }
            }
        })
        .detach();
    }

    /// Captures the virtual desktop and saves it through the managed screenshot-history path.
    ///
    /// This has no overlay or selection: it is the tray equivalent of a one-step full-screen save.
    pub(in crate::app) fn quick_save_full_screen(&mut self, cx: &mut Context<Self>) {
        if self.full_screen_copy_generation.is_some()
            || self.full_screen_save_generation.is_some()
            || self.full_screen_pin_generation.is_some()
            || self.clipboard_pin_generation.is_some()
            || self.history_reader.is_some()
            || self.delayed_capture_generation.is_some()
            || self.session.state() != CaptureSessionState::Idle
        {
            return;
        }
        if let Some(status) = capture_start_conflict_status(
            self.recording_control.is_some() || self.recording_acceptance_active,
            self.recording_start_in_flight,
            self.recording_stopping,
        ) {
            self.status = self.settings.locale.text(status).to_owned();
            cx.notify();
            return;
        }
        let Some(history_write_generation) = self.begin_history_write() else {
            self.status = self
                .settings
                .locale
                .text(crate::i18n::UiText::SaveHistoryBusy)
                .to_owned();
            cx.notify();
            return;
        };
        let generation = self.operation_generation;
        self.full_screen_save_generation = Some(generation);
        self.status = self
            .settings
            .locale
            .text(crate::i18n::UiText::FullScreenSaveInProgress)
            .to_owned();
        self.hide_settings_window();
        cx.notify();

        let include_cursor = self.include_cursor;
        let directory = self.history.root().to_owned();
        let prefix = self.settings.quick_save_prefix.clone();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let frame = capture_virtual_desktop_frame(include_cursor)?;
                        let fallback = managed_history_fallback(&directory);
                        quick_save_full_screen_frame_with_fallback(
                            &frame,
                            &directory,
                            fallback.as_deref(),
                            &prefix,
                        )
                    })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_full_screen_save(
                            result,
                            generation,
                            history_write_generation,
                            cx,
                        )
                    });
                }
            }
        })
        .detach();
    }

    /// Captures the virtual desktop into a pinned reference window without using the clipboard.
    pub(in crate::app) fn pin_full_screen(&mut self, cx: &mut Context<Self>) {
        if self.full_screen_copy_generation.is_some()
            || self.full_screen_save_generation.is_some()
            || self.full_screen_pin_generation.is_some()
            || self.clipboard_pin_generation.is_some()
            || self.history_reader.is_some()
            || self.delayed_capture_generation.is_some()
            || self.session.state() != CaptureSessionState::Idle
        {
            return;
        }
        if let Some(status) = capture_start_conflict_status(
            self.recording_control.is_some() || self.recording_acceptance_active,
            self.recording_start_in_flight,
            self.recording_stopping,
        ) {
            self.status = self.settings.locale.text(status).to_owned();
            cx.notify();
            return;
        }
        let generation = self.operation_generation;
        self.full_screen_pin_generation = Some(generation);
        self.status = self
            .settings
            .locale
            .text(crate::i18n::UiText::FullScreenPinInProgress)
            .to_owned();
        self.hide_settings_window();
        cx.notify();

        let include_cursor = self.include_cursor;
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        capture_virtual_desktop_frame(include_cursor)
                            .and_then(crate::app::workflow::pinning::prepare_pinned_frame)
                    })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_full_screen_pin(result, generation, cx)
                    });
                }
            }
        })
        .detach();
    }
}
