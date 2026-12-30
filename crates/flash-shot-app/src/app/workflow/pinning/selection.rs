//! 选区复制和贴图。

use super::*;

impl FlashShotApp {
    pub(in crate::app) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = (self.session.state() == CaptureSessionState::Selecting)
            .then(|| self.session.selection())
            .flatten()
        else {
            self.status = self
                .settings
                .locale
                .text(UiText::SelectionCopyAreaRequired)
                .to_owned();
            cx.notify();
            return;
        };
        let Some((frame, document)) = self.export_source() else {
            cx.notify();
            return;
        };
        // Copy owns only its immutable pixel snapshot and the clipboard. The editable capture
        // stays in Selecting so Save, Pin, Scroll shot, and annotation work remain responsive.
        // The cloned source goes to the worker, which composites and crops it away from GPUI.
        let Some(copy_id) = self.try_begin_clipboard_write(UiText::ClipboardActionSelection, cx)
        else {
            return;
        };
        self.status = self
            .settings
            .locale
            .text(UiText::SelectionCopyInProgress)
            .to_owned();
        let status_generation = self.operation_generation;
        let cancellation = Arc::new(SelectionCopyCancellation::default());
        self.selection_copy = Some(SelectionCopyLease {
            id: copy_id,
            status_generation,
            recognition_generation: self.recognition_generation,
            cancellation: cancellation.clone(),
            cancel_requested: false,
        });
        let clipboard = self.image_clipboard.clone();
        cx.notify();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        copy_selection_snapshot_cancellable(
                            &frame,
                            &document,
                            selection,
                            clipboard.as_ref(),
                            cancellation.as_ref(),
                        )
                    })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| this.finish_copy(result, copy_id, cx));
                }
            }
        })
        .detach();
    }

    /// Requests cancellation without resetting the editable capture that a background Copy reads.
    pub(in crate::app) fn cancel_selection_copy(&mut self, cx: &mut Context<Self>) {
        let Some(copy) = self.selection_copy.as_mut() else {
            return;
        };
        copy.cancel_requested = true;
        self.status = match copy.cancellation.request_cancel() {
            SelectionCopyCancelRequest::CancelledBeforeCommit
            | SelectionCopyCancelRequest::AlreadyCancelled => self
                .settings
                .locale
                .text(UiText::SelectionCopyCancelling)
                .to_owned(),
            SelectionCopyCancelRequest::ClipboardCommitStarted => self
                .settings
                .locale
                .text(UiText::SelectionCopyWaitingForCommit)
                .to_owned(),
        };
        cx.notify();
    }

    /// Reports whether this editor still owns a large-image Copy worker.
    pub(in crate::app) fn selection_copy_is_active(&self) -> bool {
        self.selection_copy.is_some()
    }

    /// Gives Copy only the first Escape so cancellation never traps the editor until encoding ends.
    pub(in crate::app) fn selection_copy_owns_escape(&self) -> bool {
        self.selection_copy
            .as_ref()
            .is_some_and(SelectionCopyLease::owns_escape)
    }

    pub(in crate::app) fn pin_selection(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.session.selection() else {
            self.status = self
                .settings
                .locale
                .text(UiText::PinSelectionAreaRequired)
                .to_owned();
            cx.notify();
            return;
        };
        let Some((frame, document)) = self.export_source() else {
            cx.notify();
            return;
        };
        // Closing an overlay while handling one of its events must complete before a
        // normal topmost window is opened. Re-entering the window API from nested
        // deferred callbacks can leave the Windows event loop blocked instead.
        self.reset(cx);
        let generation = self.operation_generation;
        self.status = self
            .settings
            .locale
            .text(UiText::PinPreparingImage)
            .to_owned();
        cx.notify();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                // Annotation compositing and cropping can copy a large 4K frame, so keep that
                // CPU work off the GPUI thread. The native Pin window is still opened on the UI
                // thread after the prepared pixels arrive and capture teardown is complete.
                let prepared = cx
                    .background_executor()
                    .spawn(async move {
                        let pinned_frame = prepare_selection_frame(&frame, &document, selection)?;
                        prepare_pinned_frame(pinned_frame)
                    })
                    .await;
                let mut prepared = Some(prepared);
                // Yield to the native message loop, then wait until every old overlay HWND has
                // reported its close callback before creating a topmost Pin window.
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(1))
                        .await;
                    let Some(this) = this.upgrade() else {
                        break;
                    };
                    let finished = this.update(&mut cx, |app, cx| {
                        if app.operation_generation != generation
                            || app.session.state() != CaptureSessionState::Idle
                        {
                            return true;
                        }
                        if app.capture_teardown_pending {
                            return false;
                        }
                        let Some(prepared) = prepared.take() else {
                            return true;
                        };
                        match prepared {
                            Ok(prepared) => app.open_prepared_pinned_frame(
                                prepared,
                                UiText::PinSelectionOpened,
                                None,
                                false,
                                cx,
                            ),
                            Err(error) => {
                                let error_detail = error.to_string();
                                app.status = app.settings.locale.format_template(
                                    UiText::PinSelectionError,
                                    &[("error", &error_detail)],
                                );
                                app.return_to_background();
                                cx.notify();
                            }
                        }
                        true
                    });
                    if finished {
                        break;
                    }
                }
            }
        })
        .detach();
    }
}
