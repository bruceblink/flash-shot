//! Saving, export, history mutation, and workflow cleanup.

use super::super::HistoryClearScope;
use super::*;
use crate::i18n::{Locale, UiText};
use gpui::{PromptButton, PromptLevel};

/// Authorize only the normalized final destination (and any project sidecar).
/// Keep the chooser's overlay demotion until this optional confirmation ends.
/// A stale operation or dismissed prompt never reaches the writer.
async fn authorize_final_save(
    this: &WeakEntity<FlashShotApp>,
    cx: &mut AsyncApp,
    selected: PathBuf,
    kind: ExplicitSaveKind,
    generation: u64,
    locale: Locale,
) -> std::io::Result<Option<AuthorizedSaveTarget>> {
    let target = cx
        .background_executor()
        .spawn(async move { ExplicitSaveTarget::resolve(selected, kind) })
        .await?;
    let expected_state = match kind {
        ExplicitSaveKind::Image => CaptureSessionState::Exporting,
        ExplicitSaveKind::Annotations | ExplicitSaveKind::Project => CaptureSessionState::Selecting,
    };
    let owner = cx.update(|cx| {
        let app = this.upgrade()?;
        let app = app.read(cx);
        if app.operation_generation != generation || app.session.state() != expected_state {
            return None;
        }
        app.overlay_windows.first().copied()
    });
    let Some(owner) = owner else {
        return Ok(None);
    };
    let confirmed = if target.requires_confirmation() {
        let detail = target.confirmation_detail(locale);
        let answers = [
            PromptButton::cancel(locale.text(UiText::FinalSaveOverwriteCancel)),
            PromptButton::ok(locale.text(UiText::FinalSaveOverwriteConfirm)),
        ];
        let response = cx
            .update(|cx| {
                owner.update(cx, |_, window, cx| {
                    window.prompt(
                        PromptLevel::Warning,
                        locale.text(UiText::FinalSaveOverwriteTitle),
                        Some(&detail),
                        &answers,
                        cx,
                    )
                })
            })
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        response.await.ok() == Some(1)
    } else {
        true
    };
    let current = cx.update(|cx| {
        this.upgrade().is_some_and(|app| {
            let app = app.read(cx);
            app.operation_generation == generation
                && app.session.state() == expected_state
                && app
                    .overlay_windows
                    .iter()
                    .any(|window| window.window_id() == owner.window_id())
        })
    });
    if !current {
        return Ok(None);
    }
    Ok(target.authorize(confirmed))
}

/// Returns an actionable save error while moving an in-flight export back to editable selection.
///
/// The caller keeps the capture overlays open so the user can choose another destination and
/// retry without taking a second screenshot. If the session was superseded, the message points to
/// a fresh capture instead of hiding the transition failure.
pub(super) fn recoverable_save_failure(
    locale: crate::i18n::Locale,
    session: &mut crate::domain::session::CaptureSession,
    error: &str,
) -> String {
    match session.export_cancelled() {
        Ok(()) => locale.format_template(
            crate::i18n::UiText::SaveFailedKeepSelection,
            &[("error", error)],
        ),
        Err(transition) => {
            let detail = format!("{error}; {transition}");
            locale.format_template(
                crate::i18n::UiText::SaveFailedNeedsNewCapture,
                &[("error", &detail)],
            )
        }
    }
}

impl FlashShotApp {
    pub(in crate::app) fn save_selection(&mut self, cx: &mut Context<Self>) {
        let locale = self.settings.locale;
        let selection = match self.session.start_export() {
            Ok(selection) => selection,
            Err(error) => {
                let error_detail = error.to_string();
                self.status = locale.format_template(
                    crate::i18n::UiText::SaveStartFailed,
                    &[("error", &error_detail)],
                );
                cx.notify();
                return;
            }
        };
        let Some((frame, document)) = self.export_source() else {
            cx.notify();
            return;
        };
        let demoted_overlays = match self.demote_capture_overlays_for_dialog(cx) {
            Ok(handles) => handles,
            Err(error) => {
                let _ = self.session.export_cancelled();
                let error_detail = error.to_string();
                self.status = locale.format_template(
                    crate::i18n::UiText::SaveDialogAboveCaptureFailed,
                    &[("error", &error_detail)],
                );
                cx.notify();
                return;
            }
        };

        self.status = locale
            .text(crate::i18n::UiText::SaveSelectionChoosing)
            .to_owned();
        let generation = self.operation_generation;
        // The source label belongs to this export, not to whichever capture may be active when the
        // native dialog and background writer eventually return.
        let history_source = self.history_source;
        cx.notify();
        let suggested_name = default_image_filename(self.settings.export_format);
        let prompt = cx.prompt_for_new_path(&PathBuf::default(), Some(&suggested_name));
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let target = match prompt.await {
                    Ok(Ok(Some(path))) => {
                        authorize_final_save(
                            &this,
                            &mut cx,
                            path,
                            ExplicitSaveKind::Image,
                            generation,
                            locale,
                        )
                        .await
                    }
                    Ok(Ok(None)) => Ok(None),
                    Ok(Err(error)) => Err(std::io::Error::other(error)),
                    Err(error) => Err(std::io::Error::other(error.to_string())),
                };
                Self::restore_capture_overlays_after_dialog(&demoted_overlays);
                let outcome = match target {
                    Ok(Some(target)) => {
                        let result = cx
                            .background_executor()
                            .spawn(async move {
                                let path = target.verified_path()?;
                                save_annotated_frame_selection(
                                    &frame,
                                    &document,
                                    selection,
                                    path.clone(),
                                )
                                .map(|()| path)
                            })
                            .await;
                        match result {
                            Ok(path) => SaveOutcome::Saved {
                                path,
                                managed: false,
                            },
                            Err(error) => SaveOutcome::Failed(error.to_string()),
                        }
                    }
                    Ok(None) => SaveOutcome::Cancelled,
                    Err(error) => SaveOutcome::Failed(error.to_string()),
                };
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_save(outcome, generation, None, history_source, cx)
                    });
                }
            }
        })
        .detach();
    }

    pub(in crate::app) fn quick_save_selection(&mut self, cx: &mut Context<Self>) {
        let locale = self.settings.locale;
        let Some(history_write_generation) = self.begin_history_write() else {
            self.status = locale.text(crate::i18n::UiText::SaveHistoryBusy).to_owned();
            cx.notify();
            return;
        };
        let selection = match self.session.start_export() {
            Ok(selection) => selection,
            Err(error) => {
                self.finish_history_write(history_write_generation);
                let error_detail = error.to_string();
                self.status = locale.format_template(
                    crate::i18n::UiText::SaveStartFailed,
                    &[("error", &error_detail)],
                );
                cx.notify();
                return;
            }
        };
        let Some((frame, document)) = self.export_source() else {
            self.finish_history_write(history_write_generation);
            cx.notify();
            return;
        };

        self.status = locale
            .text(crate::i18n::UiText::SaveSelectionInProgress)
            .to_owned();
        let generation = self.operation_generation;
        // The worker can finish after Reset or a new capture changes the live app state. Keep the
        // source that produced these pixels with the task so its managed-history entry is exact.
        let history_source = self.history_source;
        let directory = self.history.root().to_owned();
        let prefix = self.settings.quick_save_prefix.clone();
        cx.notify();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        let fallback = managed_history_fallback(&directory);
                        quick_save_annotated_frame_selection_with_fallback(
                            &frame,
                            &document,
                            selection,
                            &directory,
                            fallback.as_deref(),
                            &prefix,
                        )
                    })
                    .await;
                let outcome = match result {
                    Ok(path) => SaveOutcome::Saved {
                        path,
                        managed: true,
                    },
                    Err(error) => SaveOutcome::Failed(error.to_string()),
                };
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_save(
                            outcome,
                            generation,
                            Some(history_write_generation),
                            history_source,
                            cx,
                        )
                    });
                }
            }
        })
        .detach();
    }

    /// Saves an independent pinned frame and adds it to local history without reopening capture UI.
    pub(in crate::app) fn quick_save_pinned_frame(
        &mut self,
        frame: CaptureFrame,
        pin: WeakEntity<PinnedImage>,
        cx: &mut Context<Self>,
    ) -> bool {
        let locale = self.settings.locale;
        if !claim_pinned_save_slot(&mut self.pinned_save_in_flight) {
            self.status = locale.text(crate::i18n::UiText::PinnedSaveBusy).to_owned();
            cx.notify();
            return false;
        }
        let Some(history_write_generation) = self.begin_history_write() else {
            self.pinned_save_in_flight = false;
            self.status = locale
                .text(crate::i18n::UiText::PinnedSaveWaitingForHistory)
                .to_owned();
            cx.notify();
            return false;
        };
        self.status = locale
            .text(crate::i18n::UiText::PinnedSaveInProgress)
            .to_owned();
        let directory = self.history.root().to_owned();
        let prefix = self.settings.quick_save_prefix.clone();
        cx.notify();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move {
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
                        this.pinned_save_in_flight = false;
                        let pin_saved = result.is_ok();
                        match result {
                            Ok(path) => {
                                let history_note = this.record_managed_save_with_recovery(
                                    &path,
                                    crate::history::HistorySource::Pinned,
                                );
                                let path_detail = path.display().to_string();
                                this.status = locale.format_template(
                                    crate::i18n::UiText::PinnedImageSavedTo,
                                    &[("path", &path_detail)],
                                );
                                if let Some(history_note) = history_note {
                                    this.status.push_str(&history_note);
                                }
                                this.notify_user(
                                    locale.text(crate::i18n::UiText::AppName),
                                    locale.text(crate::i18n::UiText::NotificationPinnedImageSaved),
                                );
                            }
                            Err(error) => {
                                let error_detail = error.to_string();
                                this.status = locale.format_template(
                                    crate::i18n::UiText::PinnedImageSaveFailed,
                                    &[("error", &error_detail)],
                                );
                                log::warn!(target: "flash_shot::pinned", "pinned_save_failed error={error}");
                            }
                        }
                        if this.finish_history_write(history_write_generation) && pin_saved {
                            this.synchronize_history_preview_cache();
                            this.resume_history_thumbnail_queue(cx);
                        }
                        let _ = pin.update(cx, |pin, cx| {
                            pin.finish_save_status(pin_saved, cx);
                        });
                        cx.notify();
                    });
                }
            }
        })
        .detach();
        true
    }

    pub(in crate::app) fn save_annotation_document(&mut self, cx: &mut Context<Self>) {
        let locale = self.settings.locale;
        let generation = self.operation_generation;
        let Some(document) = self.annotation_document.clone() else {
            self.status = locale
                .text(crate::i18n::UiText::AnnotationDocumentUnavailable)
                .to_owned();
            cx.notify();
            return;
        };
        let demoted_overlays = match self.demote_capture_overlays_for_dialog(cx) {
            Ok(handles) => handles,
            Err(error) => {
                let error_detail = error.to_string();
                self.status = locale.format_template(
                    crate::i18n::UiText::AnnotationSaveDialogFailed,
                    &[("error", &error_detail)],
                );
                cx.notify();
                return;
            }
        };
        self.status = locale
            .text(crate::i18n::UiText::AnnotationSaveChoosing)
            .to_owned();
        cx.notify();
        let prompt =
            cx.prompt_for_new_path(&PathBuf::default(), Some("flash-shot.annotations.json"));
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let target = match prompt.await {
                    Ok(Ok(Some(path))) => {
                        authorize_final_save(
                            &this,
                            &mut cx,
                            path,
                            ExplicitSaveKind::Annotations,
                            generation,
                            locale,
                        )
                        .await
                    }
                    Ok(Ok(None)) => Ok(None),
                    Ok(Err(error)) => Err(std::io::Error::other(error)),
                    Err(error) => Err(std::io::Error::other(error.to_string())),
                };
                Self::restore_capture_overlays_after_dialog(&demoted_overlays);
                let result = match target {
                    Ok(Some(target)) => cx
                        .background_executor()
                        .spawn(async move {
                            let path = target.verified_path()?;
                            save_annotation_document(&document, path.clone()).map(|()| path)
                        })
                        .await
                        .map(Some),
                    Ok(None) => Ok(None),
                    Err(error) => Err(error),
                };
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        if this.operation_generation != generation {
                            return;
                        }
                        this.status = match result {
                            Ok(Some(path)) => {
                                let path_detail = path.display().to_string();
                                locale.format_template(
                                    crate::i18n::UiText::AnnotationSaved,
                                    &[("path", &path_detail)],
                                )
                            }
                            Ok(None) => locale
                                .text(crate::i18n::UiText::AnnotationSaveCancelled)
                                .to_owned(),
                            Err(error) => {
                                let error_detail = error.to_string();
                                locale.format_template(
                                    crate::i18n::UiText::AnnotationSaveFailed,
                                    &[("error", &error_detail)],
                                )
                            }
                        };
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    pub(in crate::app) fn save_editable_project(&mut self, cx: &mut Context<Self>) {
        let locale = self.settings.locale;
        let generation = self.operation_generation;
        let Some((frame, document)) = self.export_source() else {
            cx.notify();
            return;
        };
        let demoted_overlays = match self.demote_capture_overlays_for_dialog(cx) {
            Ok(handles) => handles,
            Err(error) => {
                let error_detail = error.to_string();
                self.status = locale.format_template(
                    crate::i18n::UiText::EditableProjectSaveDialogFailed,
                    &[("error", &error_detail)],
                );
                cx.notify();
                return;
            }
        };
        self.status = locale
            .text(crate::i18n::UiText::EditableProjectSaveChoosing)
            .to_owned();
        cx.notify();
        let suggested_name = default_png_image_filename();
        let prompt = cx.prompt_for_new_path(&PathBuf::default(), Some(&suggested_name));
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let target = match prompt.await {
                    Ok(Ok(Some(path))) => {
                        authorize_final_save(
                            &this,
                            &mut cx,
                            path,
                            ExplicitSaveKind::Project,
                            generation,
                            locale,
                        )
                        .await
                    }
                    Ok(Ok(None)) => Ok(None),
                    Ok(Err(error)) => Err(std::io::Error::other(error)),
                    Err(error) => Err(std::io::Error::other(error.to_string())),
                };
                Self::restore_capture_overlays_after_dialog(&demoted_overlays);
                let result = match target {
                    Ok(Some(target)) => cx
                        .background_executor()
                        .spawn(async move {
                            let path = target.verified_path()?;
                            save_editable_project(&frame, &document, path.clone()).map(|()| path)
                        })
                        .await
                        .map(Some),
                    Ok(None) => Ok(None),
                    Err(error) => Err(error),
                };
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        if this.operation_generation != generation {
                            return;
                        }
                        this.status = match result {
                            Ok(Some(path)) => {
                                let image = path.display().to_string();
                                let sidecar = annotation_sidecar_path(&path).display().to_string();
                                locale.format_template(
                                    crate::i18n::UiText::EditableProjectSaved,
                                    &[("image", &image), ("sidecar", &sidecar)],
                                )
                            }
                            Ok(None) => locale
                                .text(crate::i18n::UiText::EditableProjectSaveCancelled)
                                .to_owned(),
                            Err(error) => {
                                let error_detail = error.to_string();
                                locale.format_template(
                                    crate::i18n::UiText::EditableProjectSaveFailed,
                                    &[("error", &error_detail)],
                                )
                            }
                        };
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// Opens annotations for this capture and ignores a result after a newer capture replaces it.
    pub(in crate::app) fn open_annotation_document(&mut self, cx: &mut Context<Self>) {
        let locale = self.settings.locale;
        let Some(frame) = self.frame.as_ref() else {
            self.status = locale
                .text(crate::i18n::UiText::CaptureFrameUnavailable)
                .to_owned();
            cx.notify();
            return;
        };
        let bounds = frame.bounds;
        let generation = self.operation_generation;
        let demoted_overlays = match self.demote_capture_overlays_for_dialog(cx) {
            Ok(handles) => handles,
            Err(error) => {
                let error_detail = error.to_string();
                self.status = locale.format_template(
                    crate::i18n::UiText::AnnotationOpenDialogFailed,
                    &[("error", &error_detail)],
                );
                cx.notify();
                return;
            }
        };
        self.status = locale
            .text(crate::i18n::UiText::AnnotationOpenChoosing)
            .to_owned();
        cx.notify();
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                locale
                    .text(crate::i18n::UiText::AnnotationOpenPrompt)
                    .into(),
            ),
        });
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let prompt_result = prompt.await;
                // The common dialog is gone now; restore z-order before potentially slow file I/O.
                Self::restore_capture_overlays_after_dialog(&demoted_overlays);
                let result = match prompt_result {
                    Ok(Ok(Some(mut paths))) => match paths.pop() {
                        Some(path) => cx
                            .background_executor()
                            .spawn(async move {
                                load_annotation_document(&path, bounds)
                                    .map(|document| (path, document))
                            })
                            .await
                            .map(Some),
                        None => Ok(None),
                    },
                    Ok(Ok(None)) => Ok(None),
                    Ok(Err(error)) => Err(std::io::Error::other(error)),
                    Err(error) => Err(std::io::Error::other(error.to_string())),
                };
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        if !is_current_operation(this.operation_generation, generation) {
                            return;
                        }
                        match result {
                            Ok(Some((path, document))) => {
                                let (next_id, next_sequence) = next_annotation_counters(&document);
                                this.annotation_document = Some(document);
                                this.annotation_history = Default::default();
                                this.annotation_editor = Default::default();
                                this.annotation_tool = None;
                                this.text_edit = None;
                                this.text_edit_annotation = None;
                                this.selected_annotation = None;
                                this.next_annotation_id = next_id;
                                this.next_sequence_number = next_sequence;
                                let path_detail = path.display().to_string();
                                this.status = locale.format_template(
                                    crate::i18n::UiText::AnnotationLoaded,
                                    &[("path", &path_detail)],
                                );
                                cx.notify();
                            }
                            Ok(None) => {
                                this.status = locale
                                    .text(crate::i18n::UiText::AnnotationOpenCancelled)
                                    .to_owned();
                                cx.notify();
                            }
                            Err(error) => {
                                let error_detail = error.to_string();
                                this.status = locale.format_template(
                                    crate::i18n::UiText::AnnotationOpenFailed,
                                    &[("error", &error_detail)],
                                );
                                cx.notify();
                            }
                        }
                    });
                }
            }
        })
        .detach();
    }

    /// Returns every live capture-overlay HWND so native dialogs can be placed above them.
    #[cfg(windows)]
    fn capture_overlay_native_handles(
        &self,
        cx: &mut Context<Self>,
    ) -> std::io::Result<Vec<isize>> {
        self.overlay_windows
            .iter()
            .map(|overlay| {
                overlay
                    .update(cx, |_, window, _| {
                        let handle = window
                            .window_handle()
                            .map_err(|error| std::io::Error::other(error.to_string()))?;
                        match handle.as_raw() {
                            RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get()),
                            _ => Err(std::io::Error::new(
                                std::io::ErrorKind::Unsupported,
                                "capture overlay does not expose a Win32 HWND",
                            )),
                        }
                    })
                    .map_err(|error| std::io::Error::other(error.to_string()))?
            })
            .collect()
    }

    /// Demotes all overlays transactionally and returns the exact HWNDs changed by this operation.
    #[cfg(windows)]
    fn demote_capture_overlays_for_dialog(
        &self,
        cx: &mut Context<Self>,
    ) -> std::io::Result<Vec<isize>> {
        let handles = self.capture_overlay_native_handles(cx)?;
        let mut demoted = Vec::with_capacity(handles.len());
        for handle in handles {
            if let Err(error) = window_visibility::make_not_topmost(handle) {
                for handle in demoted {
                    let _ = window_visibility::make_topmost(handle);
                }
                return Err(error);
            }
            demoted.push(handle);
        }
        Ok(demoted)
    }

    /// Other platforms do not have the Windows topmost z-order that obscures common dialogs.
    #[cfg(not(windows))]
    fn demote_capture_overlays_for_dialog(
        &self,
        _cx: &mut Context<Self>,
    ) -> std::io::Result<Vec<isize>> {
        Ok(Vec::new())
    }

    /// Restores every surviving HWND changed by the matching dialog operation independently.
    fn restore_capture_overlays_after_dialog(handles: &[isize]) {
        for handle in handles {
            if let Err(error) = window_visibility::make_topmost(*handle) {
                log::warn!(target: "flash_shot::overlay", "overlay_topmost_restore_failed error={error}");
            }
        }
    }

    /// Removes a natively closed overlay by exact ID and clears deferred teardown when all
    /// windows from the same close batch have reported their native close callback.
    pub(in crate::app) fn unregister_capture_overlay(
        &mut self,
        closing_id: gpui::WindowId,
        cx: &mut Context<Self>,
    ) -> bool {
        let teardown_complete =
            finish_capture_teardown(&mut self.capture_teardown_windows, closing_id);
        if teardown_complete {
            self.capture_teardown_pending = false;
        }
        let removed = remove_capture_overlay_by_id(&mut self.overlay_windows, closing_id);
        if !removed {
            if teardown_complete {
                cx.notify();
            }
            return teardown_complete;
        }
        if self.overlay_windows.is_empty() && self.session.state() != CaptureSessionState::Idle {
            self.reset(cx);
        } else {
            cx.notify();
        }
        true
    }

    pub(super) fn export_source(&mut self) -> Option<(CaptureFrame, AnnotationDocument)> {
        match (self.frame.clone(), self.annotation_document.clone()) {
            (Some(frame), Some(document)) => Some((frame, document)),
            _ => {
                let message = self
                    .settings
                    .locale
                    .text(crate::i18n::UiText::ExportSourceUnavailable)
                    .to_owned();
                let _ = self.session.fail(message.clone());
                self.status = message;
                None
            }
        }
    }

    fn finish_save(
        &mut self,
        outcome: SaveOutcome,
        generation: u64,
        history_write_generation: Option<u64>,
        history_source: crate::history::HistorySource,
        cx: &mut Context<Self>,
    ) {
        if !is_current_operation(self.operation_generation, generation) {
            let refresh_history_preview =
                matches!(&outcome, SaveOutcome::Saved { managed: true, .. });
            if let SaveOutcome::Saved {
                path,
                managed: true,
            } = &outcome
            {
                // The file was already written even though the capture UI was reset. Record it
                // before releasing the lease so retention still sees the managed PNG.
                let _ = self.record_managed_save_with_recovery(path, history_source);
            }
            if let Some(history_write_generation) = history_write_generation
                && self.finish_history_write(history_write_generation)
                && refresh_history_preview
            {
                self.synchronize_history_preview_cache();
                self.resume_history_thumbnail_queue(cx);
            }
            cx.notify();
            return;
        }
        let refresh_history_preview = matches!(&outcome, SaveOutcome::Saved { managed: true, .. });
        match outcome {
            SaveOutcome::Saved { path, managed } => {
                if let Err(error) = self.session.export_completed() {
                    let error_detail = error.to_string();
                    self.status = self.settings.locale.format_template(
                        crate::i18n::UiText::SaveTransitionFailed,
                        &[("error", &error_detail)],
                    );
                } else {
                    let history_status = managed
                        .then(|| self.record_managed_save_with_recovery(&path, history_source))
                        .flatten();
                    let source = save_source_label(self.settings.locale, history_source);
                    let path_detail = path.display().to_string();
                    self.status = self.settings.locale.format_template(
                        crate::i18n::UiText::SaveCompleted,
                        &[("source", source), ("path", &path_detail)],
                    );
                    if let Some(history_status) = history_status {
                        self.status.push_str(&history_status);
                    }
                    self.notify_user(
                        self.settings.locale.text(crate::i18n::UiText::AppName),
                        self.settings
                            .locale
                            .text(crate::i18n::UiText::NotificationScreenshotSaved),
                    );
                    self.close_capture_overlays(cx);
                    self.return_to_background();
                }
            }
            SaveOutcome::Cancelled => {
                if let Err(error) = self.session.export_cancelled() {
                    self.status = localized_error_status(
                        self.settings.locale,
                        crate::i18n::UiText::SaveTransitionFailed,
                        error,
                    );
                } else if let Some(selection) = self.session.selection() {
                    self.status = selection_status(self.settings.locale, selection);
                }
            }
            SaveOutcome::Failed(error) => {
                // A destination or encoder failure is recoverable: return to Selecting so the
                // existing pixels and annotations remain available for another Save attempt.
                self.status =
                    recoverable_save_failure(self.settings.locale, &mut self.session, &error);
            }
        }
        if let Some(history_write_generation) = history_write_generation
            && self.finish_history_write(history_write_generation)
            && refresh_history_preview
        {
            self.synchronize_history_preview_cache();
            self.resume_history_thumbnail_queue(cx);
        }
        cx.notify();
    }

    /// Only a registration error prevents the newly saved file from being
    /// indexed. Retention warnings keep the committed history usable.
    fn record_saved_history(
        history: &mut crate::history::ScreenshotHistory,
        path: &Path,
        source: crate::history::HistorySource,
        locale: Locale,
    ) -> std::io::Result<Option<String>> {
        let cleanup = history.record_with_source_report(path.to_owned(), source)?;
        Ok(cleanup.into_result().err().map(|error| {
            log::warn!(target: "flash_shot::history", "history_retention_incomplete error={error}");
            locale.format_template(
                UiText::HistoryRecordCleanupIncomplete,
                &[("error", &error.to_string())],
            )
        }))
    }

    /// Records a managed save and adopts its parent when a configured history root became stale.
    /// The image is already safe on disk; this keeps the history index and future quick saves
    /// aligned with the recovery directory instead of reporting a false save failure.
    fn record_managed_save_with_recovery(
        &mut self,
        path: &Path,
        source: crate::history::HistorySource,
    ) -> Option<String> {
        let locale = self.settings.locale;
        if path.starts_with(self.history.root()) {
            return match Self::record_saved_history(&mut self.history, path, source, locale) {
                Ok(note) => note,
                Err(error) => {
                    log::warn!(target: "flash_shot::history", "history_record_failed error={error}");
                    Some(locale.format_template(
                        UiText::HistoryRecordFailed,
                        &[("error", &error.to_string())],
                    ))
                }
            };
        }

        let Some(parent) = path.parent() else {
            return Some(
                self.settings
                    .locale
                    .text(crate::i18n::UiText::HistoryUnavailableNoParent)
                    .to_owned(),
            );
        };
        let mut recovered = match crate::history::ScreenshotHistory::open_for_recording(
            parent,
            self.history.limit(),
        ) {
            Ok(history) => history,
            Err(error) => {
                log::warn!(target: "flash_shot::history", "history_recovery_open_failed error={error}");
                let error_detail = error.to_string();
                return Some(self.settings.locale.format_template(
                    crate::i18n::UiText::HistoryUnavailable,
                    &[("error", &error_detail)],
                ));
            }
        };
        let cleanup_note = match Self::record_saved_history(&mut recovered, path, source, locale) {
            Ok(note) => note,
            Err(error) => {
                log::warn!(target: "flash_shot::history", "history_recovery_record_failed error={error}");
                return Some(locale.format_template(
                    UiText::HistoryRecordFailed,
                    &[("error", &error.to_string())],
                ));
            }
        };
        // A failed retention delete does not undo registration or prevent the
        // recovered root from being adopted.
        self.history = recovered;

        let fallback_path = self.history.root().display().to_string();
        let mut note = self.settings.locale.format_template(
            crate::i18n::UiText::HistoryFallbackUsed,
            &[("path", &fallback_path)],
        );
        if self.settings.quick_save_directory.take().is_some()
            && let Err(error) = self.settings.save(&self.settings_path)
        {
            log::warn!(target: "flash_shot::history", "history_recovery_preference_clear_failed error={error}");
            let error_detail = error.to_string();
            note.push_str(&self.settings.locale.format_template(
                crate::i18n::UiText::HistoryFallbackPreferenceFailed,
                &[("error", &error_detail)],
            ));
        }
        if let Some(cleanup_note) = cleanup_note {
            note.push_str(&cleanup_note);
        }
        Some(note)
    }

    pub(in crate::app) fn clear_history(&mut self, cx: &mut Context<Self>) {
        if !self.history_clear_confirmation && !self.history_mutation_can_start() {
            return;
        }
        if !self.history_clear_confirmation {
            self.request_history_clear(cx);
            return;
        }
        if !self.history_clear_can_commit() {
            self.status = self
                .settings
                .locale
                .text(crate::i18n::UiText::HistoryWaitingForReads)
                .to_owned();
            cx.notify();
            return;
        }
        let scope = self.history_clear_scope;
        let paths = std::mem::take(&mut self.history_clear_paths);
        let snapshot = self.history.clone();
        self.history_clear_in_flight = true;
        self.invalidate_history_thumbnails();
        self.history_clear_confirmation = false;
        self.history_clear_scope = HistoryClearScope::default();
        self.history_clear_count = 0;
        self.status = if scope == HistoryClearScope::Single {
            let path = paths
                .first()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            self.settings
                .locale
                .format_template(crate::i18n::UiText::HistoryRemoving, &[("path", &path)])
        } else {
            let count = paths.len().to_string();
            self.settings
                .locale
                .format_template(crate::i18n::UiText::HistoryClearing, &[("count", &count)])
        };
        cx.notify();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move { snapshot.delete_managed_paths(paths) })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_clear_history(scope, result, cx)
                    });
                }
            }
        })
        .detach();
    }

    fn finish_clear_history(
        &mut self,
        scope: HistoryClearScope,
        deletion: crate::history::HistoryFileDeletion,
        cx: &mut Context<Self>,
    ) {
        self.history_clear_in_flight = false;
        let deleted_count = deletion.deleted.len();
        let failure_count = deletion.failures.len();
        for (path, error) in &deletion.failures {
            log::warn!(target: "flash_shot::history", "history_file_delete_failed path={} error={error}", path.display());
        }
        self.history_selected_paths
            .retain(|path| !deletion.deleted.contains(path));
        self.status = match self.history.forget_deleted(&deletion.deleted) {
            Ok(()) if failure_count == 0 && scope == HistoryClearScope::All => self
                .settings
                .locale
                .text(crate::i18n::UiText::HistoryCleared)
                .to_owned(),
            Ok(()) if failure_count == 0 && scope == HistoryClearScope::Selected => {
                Self::history_clear_success_status(
                    self.settings.locale,
                    scope,
                    deleted_count,
                    failure_count,
                )
            }
            Ok(()) if failure_count == 0 && scope == HistoryClearScope::Single => {
                Self::history_clear_success_status(
                    self.settings.locale,
                    scope,
                    deleted_count,
                    failure_count,
                )
            }
            Ok(()) if scope == HistoryClearScope::Single => {
                let error = deletion
                    .failures
                    .first()
                    .map(|(_, error)| error.as_str())
                    .unwrap_or("unknown file deletion error");
                self.settings.locale.format_template(
                    crate::i18n::UiText::HistoryRemoveFailed,
                    &[("error", error)],
                )
            }
            Ok(()) if failure_count == 0 => Self::history_clear_success_status(
                self.settings.locale,
                scope,
                deleted_count,
                failure_count,
            ),
            Ok(()) => Self::history_clear_success_status(
                self.settings.locale,
                scope,
                deleted_count,
                failure_count,
            ),
            Err(error) => {
                log::warn!(target: "flash_shot::history", "history_index_update_failed error={error}");
                let error_detail = error.to_string();
                self.settings.locale.format_template(
                    crate::i18n::UiText::HistoryFilesRemovedIndexFailed,
                    &[("error", &error_detail)],
                )
            }
        };
        if scope == HistoryClearScope::All {
            self.history_expanded = false;
        }
        self.synchronize_history_preview_cache();
        cx.notify();
    }

    /// Formats successful history-clear feedback without changing the deletion result or scope.
    fn history_clear_success_status(
        locale: Locale,
        scope: HistoryClearScope,
        deleted_count: usize,
        failure_count: usize,
    ) -> String {
        let deleted = deleted_count.to_string();
        if failure_count == 0 {
            let key = match scope {
                HistoryClearScope::All => crate::i18n::UiText::HistoryCleared,
                HistoryClearScope::Filtered => crate::i18n::UiText::HistoryClearedFiltered,
                HistoryClearScope::Selected => crate::i18n::UiText::HistoryDeletedSelected,
                HistoryClearScope::Single => crate::i18n::UiText::HistoryDeletedSingle,
            };
            if matches!(scope, HistoryClearScope::All | HistoryClearScope::Single) {
                locale.text(key).to_owned()
            } else {
                locale.format_template(key, &[("count", &deleted)])
            }
        } else {
            let failed = failure_count.to_string();
            locale.format_template(
                crate::i18n::UiText::HistoryClearedWithFailures,
                &[("deleted", &deleted), ("failed", &failed)],
            )
        }
    }

    pub(in crate::app) fn remove_history_image(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.history_mutation_can_start()
            || !self
                .history
                .entries()
                .iter()
                .any(|entry| entry.path == path)
            || !self.history_deletions_in_flight.insert(path.clone())
        {
            return;
        }
        self.invalidate_history_thumbnails();
        let path_detail = path.display().to_string();
        self.status = self.settings.locale.format_template(
            crate::i18n::UiText::HistoryRemoving,
            &[("path", &path_detail)],
        );
        cx.notify();
        let snapshot = self.history.clone();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let deletion = cx
                    .background_executor()
                    .spawn({
                        let path = path.clone();
                        async move { snapshot.delete_managed_paths([path]) }
                    })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        this.finish_remove_history_image(path, deletion, cx)
                    });
                }
            }
        })
        .detach();
    }

    fn finish_remove_history_image(
        &mut self,
        path: PathBuf,
        deletion: crate::history::HistoryFileDeletion,
        cx: &mut Context<Self>,
    ) {
        self.history_deletions_in_flight.remove(&path);
        for (failed_path, error) in &deletion.failures {
            log::warn!(target: "flash_shot::history", "history_remove_failed path={} error={error}", failed_path.display());
        }
        self.status = if let Some((_, error)) = deletion.failures.first() {
            let error_detail = error.to_string();
            self.settings.locale.format_template(
                crate::i18n::UiText::HistoryRemoveFailed,
                &[("error", &error_detail)],
            )
        } else {
            match self.history.forget_deleted(&deletion.deleted) {
                Ok(()) => {
                    let path_detail = path.display().to_string();
                    self.settings.locale.format_template(
                        crate::i18n::UiText::HistoryRemoved,
                        &[("path", &path_detail)],
                    )
                }
                Err(error) => {
                    log::warn!(target: "flash_shot::history", "history_index_update_failed error={error}");
                    let error_detail = error.to_string();
                    self.settings.locale.format_template(
                        crate::i18n::UiText::HistoryFilesRemovedIndexFailed,
                        &[("error", &error_detail)],
                    )
                }
            }
        };
        self.synchronize_history_preview_cache();
        cx.notify();
    }

    /// Drops decoded previews and stale batch selections as soon as history entries disappear.
    pub(in crate::app) fn synchronize_history_preview_cache(&mut self) {
        let retained = self
            .history
            .entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect::<std::collections::HashSet<_>>();
        self.history_selected_paths
            .retain(|path| retained.contains(path));
        if self
            .history_keyboard_focus
            .as_ref()
            .is_some_and(|path| !retained.contains(path))
        {
            self.history_keyboard_focus = None;
        }
        self.history_thumbnails
            .retain(|path, _| retained.contains(path));
        super::images::retain_history_thumbnail_pending(
            &mut self.history_thumbnail_pending,
            &retained,
        );
        self.history_thumbnail_failed
            .retain(|path| retained.contains(path));
    }

    pub(super) fn finish_copy(
        &mut self,
        result: std::io::Result<bool>,
        copy_id: u64,
        cx: &mut Context<Self>,
    ) {
        let completion_context = self
            .selection_copy
            .as_ref()
            .filter(|copy| copy.id == copy_id)
            .map(|copy| (copy.status_generation, copy.recognition_generation));
        let owns_completion = completion_context.is_some();
        let released_clipboard = self.finish_clipboard_write(copy_id);
        if owns_completion {
            self.selection_copy = None;
        }
        if !owns_completion || !released_clipboard {
            cx.notify();
            return;
        }
        // Pointer movement and duplicate Copy commands may change status text without replacing
        // this editor. Only a new editor operation or recognition generation suppresses the late
        // result; the worker still releases both leases in every case.
        let Some((operation_generation, recognition_generation)) = completion_context else {
            cx.notify();
            return;
        };
        if !selection_copy_completion_can_report(
            operation_generation,
            self.operation_generation,
            recognition_generation,
            self.recognition_generation,
            self.session.state(),
        ) {
            cx.notify();
            return;
        }
        match result {
            Ok(true) => {
                self.status = self
                    .settings
                    .locale
                    .text(crate::i18n::UiText::SelectionCopiedToClipboard)
                    .to_owned();
                self.notify_user(
                    self.settings.locale.text(crate::i18n::UiText::AppName),
                    self.settings
                        .locale
                        .text(crate::i18n::UiText::NotificationScreenshotCopied),
                );
            }
            Ok(false) => {
                self.status = self
                    .settings
                    .locale
                    .text(crate::i18n::UiText::CopyCancelledBeforeClipboardChanged)
                    .to_owned();
            }
            Err(error) => {
                let error_detail = error.to_string();
                self.status = self
                    .settings
                    .locale
                    .format_template(crate::i18n::UiText::CopyFailed, &[("error", &error_detail)]);
            }
        }
        cx.notify();
    }

    pub(super) fn finish_full_screen_copy(
        &mut self,
        result: std::io::Result<()>,
        generation: u64,
        clipboard_write_id: u64,
        cx: &mut Context<Self>,
    ) {
        let released_clipboard = self.finish_clipboard_write(clipboard_write_id);
        if !claim_idle_completion(
            &mut self.full_screen_copy_generation,
            self.operation_generation,
            generation,
            self.session.state(),
        ) || !released_clipboard
        {
            cx.notify();
            return;
        }
        match result {
            Ok(()) => {
                self.status = self
                    .settings
                    .locale
                    .text(crate::i18n::UiText::FullScreenCopiedToClipboard)
                    .to_owned();
                self.notify_user(
                    self.settings.locale.text(crate::i18n::UiText::AppName),
                    self.settings
                        .locale
                        .text(crate::i18n::UiText::NotificationFullScreenCopied),
                );
            }
            Err(error) => {
                let error_detail = error.to_string();
                self.status = self.settings.locale.format_template(
                    crate::i18n::UiText::FullScreenCopyFailed,
                    &[("error", &error_detail)],
                );
                log::warn!(target: "flash_shot::capture", "full_screen_copy_failed error={error}");
            }
        }
        cx.notify();
    }

    /// Opens the captured virtual desktop only when this remains the active pin request.
    pub(super) fn finish_full_screen_pin(
        &mut self,
        result: std::io::Result<super::pinning::PreparedPinnedFrame>,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        if !claim_idle_completion(
            &mut self.full_screen_pin_generation,
            self.operation_generation,
            generation,
            self.session.state(),
        ) {
            return;
        }
        match result {
            Ok(prepared) => self.open_prepared_pinned_frame(
                prepared,
                crate::i18n::UiText::PinFullScreenOpened,
                Some(crate::i18n::UiText::PinFullScreenFailed),
                false,
                cx,
            ),
            Err(error) => {
                let error_detail = error.to_string();
                self.status = self.settings.locale.format_template(
                    crate::i18n::UiText::PinFullScreenError,
                    &[("error", &error_detail)],
                );
                log::warn!(target: "flash_shot::pinned", "full_screen_pin_failed error={error}");
                self.notify_user(
                    self.settings.locale.text(crate::i18n::UiText::AppName),
                    self.settings
                        .locale
                        .text(crate::i18n::UiText::PinFullScreenFailed),
                );
                cx.notify();
            }
        }
    }

    /// Finishes a tray full-screen save, recording the managed file only after it was written.
    pub(super) fn finish_full_screen_save(
        &mut self,
        result: std::io::Result<PathBuf>,
        generation: u64,
        history_write_generation: u64,
        cx: &mut Context<Self>,
    ) {
        if !claim_idle_completion(
            &mut self.full_screen_save_generation,
            self.operation_generation,
            generation,
            self.session.state(),
        ) {
            if let Ok(path) = &result {
                // A reset cannot cancel the file write. Preserve managed-history invariants even
                // when the visible tray action has been superseded by a newer UI operation.
                let _ = self.record_managed_save_with_recovery(
                    path,
                    crate::history::HistorySource::FullScreen,
                );
            }
            if self.finish_history_write(history_write_generation) && result.is_ok() {
                self.synchronize_history_preview_cache();
                self.resume_history_thumbnail_queue(cx);
            }
            cx.notify();
            return;
        }
        let refresh_history_preview = result.is_ok();
        match result {
            Ok(path) => {
                let history_status = self.record_managed_save_with_recovery(
                    &path,
                    crate::history::HistorySource::FullScreen,
                );
                let path_detail = path.display().to_string();
                self.status = self.settings.locale.format_template(
                    crate::i18n::UiText::FullScreenSavedTo,
                    &[("path", &path_detail)],
                );
                if let Some(history_status) = history_status {
                    self.status.push_str(&history_status);
                }
                self.notify_user(
                    self.settings.locale.text(crate::i18n::UiText::AppName),
                    self.settings
                        .locale
                        .text(crate::i18n::UiText::NotificationFullScreenSaved),
                );
            }
            Err(error) => {
                let error_detail = error.to_string();
                self.status = self.settings.locale.format_template(
                    crate::i18n::UiText::FullScreenSaveFailed,
                    &[("error", &error_detail)],
                );
                log::warn!(target: "flash_shot::capture", "full_screen_save_failed error={error}");
            }
        }
        if self.finish_history_write(history_write_generation) && refresh_history_preview {
            self.synchronize_history_preview_cache();
            self.resume_history_thumbnail_queue(cx);
        }
        cx.notify();
    }

    pub(super) fn close_capture_overlays(&mut self, cx: &mut Context<Self>) {
        self.close_annotation_tool_group();
        let windows = std::mem::take(&mut self.overlay_windows);
        if !windows.is_empty() {
            // Invalidate callbacks queued by the old windows before their native teardown runs.
            self.operation_generation = self.operation_generation.wrapping_add(1);
            // OCR, QR, and translation own their own generation so they can coexist with Copy.
            // Closing the source editor must invalidate that generation explicitly.
            self.invalidate_recognition();
            self.capture_teardown_windows =
                windows.iter().map(|window| window.window_id()).collect();
            self.capture_teardown_pending = true;
            cx.defer(move |cx| close_overlay_windows(windows, cx));
        }
    }

    pub(super) fn close_manual_scroll_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.scroll_window.take() {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    }
}

/// Maps a managed capture source to a localized label for the shared save-success template.
fn save_source_label(locale: Locale, source: crate::history::HistorySource) -> &'static str {
    source.localized_label(locale)
}

/// Allows Copy feedback only while both its source editor and recognition context remain current.
pub(super) const fn selection_copy_completion_can_report(
    task_operation_generation: u64,
    current_operation_generation: u64,
    task_recognition_generation: u64,
    current_recognition_generation: u64,
    session_state: CaptureSessionState,
) -> bool {
    task_operation_generation == current_operation_generation
        && task_recognition_generation == current_recognition_generation
        && matches!(session_state, CaptureSessionState::Selecting)
}

/// Applies exact-ID removal without probing a window while its native close is in progress.
fn remove_capture_overlay_by_id(
    windows: &mut Vec<gpui::WindowHandle<CaptureOverlay>>,
    closing_id: gpui::WindowId,
) -> bool {
    let previous_len = windows.len();
    windows.retain(|window| window.window_id() != closing_id);
    windows.len() != previous_len
}

/// Returns true only when the last window from one deferred native teardown has closed.
fn finish_capture_teardown(
    pending_windows: &mut std::collections::HashSet<gpui::WindowId>,
    closing_id: gpui::WindowId,
) -> bool {
    pending_windows.remove(&closing_id) && pending_windows.is_empty()
}

/// Claims the single managed pinned-save slot so concurrent Pin windows cannot race on history.
pub(super) fn claim_pinned_save_slot(in_flight: &mut bool) -> bool {
    if *in_flight {
        false
    } else {
        *in_flight = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{CaptureOverlay, finish_capture_teardown, remove_capture_overlay_by_id};
    use crate::app::HistoryClearScope;
    use crate::i18n::{Locale, UiText};
    use gpui::{WindowHandle, WindowId};
    use std::collections::HashSet;

    #[test]
    fn closing_one_capture_overlay_preserves_other_registered_displays() {
        let first_id = WindowId::from(11_u64);
        let closing_id = WindowId::from(12_u64);
        let third_id = WindowId::from(13_u64);
        let mut windows = vec![
            WindowHandle::<CaptureOverlay>::new(first_id),
            WindowHandle::<CaptureOverlay>::new(closing_id),
            WindowHandle::<CaptureOverlay>::new(third_id),
        ];

        assert!(remove_capture_overlay_by_id(&mut windows, closing_id));
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].window_id(), first_id);
        assert_eq!(windows[1].window_id(), third_id);
        assert!(!remove_capture_overlay_by_id(&mut windows, closing_id));
    }

    #[test]
    fn capture_teardown_is_pending_until_the_last_native_window_closes() {
        let first_id = WindowId::from(21_u64);
        let second_id = WindowId::from(22_u64);
        let mut pending = HashSet::from([first_id, second_id]);

        assert!(!finish_capture_teardown(&mut pending, first_id));
        assert!(!pending.is_empty());
        assert!(!finish_capture_teardown(&mut pending, first_id));
        assert!(finish_capture_teardown(&mut pending, second_id));
        assert!(pending.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn history_b9_all_save_sources_keep_success_and_report_retention_warning() {
        use crate::history::{HistorySource, ScreenshotHistory};
        use std::{fs, os::windows::fs::OpenOptionsExt};

        for source in [
            HistorySource::Selection,
            HistorySource::FullScreen,
            HistorySource::Scrolling,
            HistorySource::Pinned,
        ] {
            let root = std::env::temp_dir()
                .join(format!("flash-shot-b9-feedback-{}", uuid::Uuid::now_v7()));
            fs::create_dir(&root).unwrap();
            let root = root.canonicalize().unwrap();
            let old = root.join("old.png");
            let new = root.join("new.png");
            fs::write(&old, b"old").unwrap();
            fs::write(&new, b"new").unwrap();
            let mut history = ScreenshotHistory::open_with_limit(&root, 1).unwrap();
            history.record(old.clone()).unwrap();
            let locked = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&old)
                .unwrap();
            assert!(fs::remove_file(&old).is_err());
            let note = super::FlashShotApp::record_saved_history(
                &mut history,
                &new,
                source,
                Locale::English,
            )
            .unwrap()
            .unwrap();
            assert!(note.contains("image saved and registered; history cleanup incomplete:"));
            assert_eq!(history.entries().len(), 2);
            assert_eq!(history.entries()[0].source, source);
            assert_eq!(history.entries()[1].path, old);
            assert_eq!(fs::read(&new).unwrap(), b"new");
            assert_eq!(fs::read(&old).unwrap(), b"old");
            drop(locked);
            assert!(
                super::FlashShotApp::record_saved_history(
                    &mut history,
                    &new,
                    source,
                    Locale::English
                )
                .unwrap()
                .is_none()
            );
            assert_eq!(history.entries().len(), 1);
            assert_eq!(history.entries()[0].source, source);
            assert!(!old.exists());
            fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn history_clear_feedback_localizes_partial_deletion_results() {
        assert_eq!(
            super::FlashShotApp::history_clear_success_status(
                Locale::English,
                HistoryClearScope::Filtered,
                3,
                0,
            ),
            "Cleared 3 filtered capture(s)"
        );
        assert_eq!(
            super::FlashShotApp::history_clear_success_status(
                Locale::SimplifiedChinese,
                HistoryClearScope::All,
                2,
                1,
            ),
            "已清除 2 张截图；1 张无法删除"
        );
        assert_eq!(
            super::FlashShotApp::history_clear_success_status(
                Locale::English,
                HistoryClearScope::Single,
                1,
                0,
            ),
            "Removed saved screenshot from history"
        );
        assert_eq!(
            super::FlashShotApp::history_clear_success_status(
                Locale::SimplifiedChinese,
                HistoryClearScope::Single,
                1,
                0,
            ),
            "已从历史记录移除已保存截图"
        );
    }

    #[test]
    fn save_feedback_localizes_the_source_without_losing_the_path() {
        let source = super::save_source_label(
            Locale::SimplifiedChinese,
            crate::history::HistorySource::Selection,
        );
        assert_eq!(source, "选区截图");
        assert_eq!(
            Locale::SimplifiedChinese.format_template(
                UiText::SaveCompleted,
                &[("source", source), ("path", "D:\\Screenshots\\capture.png")],
            ),
            "已将选区截图保存到 D:\\Screenshots\\capture.png"
        );
    }

    #[test]
    fn annotation_project_feedback_localizes_paths_and_cancel_states() {
        assert_eq!(
            Locale::English.format_template(
                UiText::AnnotationSaved,
                &[("path", "D:\\Screenshots\\capture.annotations.json")],
            ),
            "Annotations saved to D:\\Screenshots\\capture.annotations.json"
        );
        assert_eq!(
            Locale::SimplifiedChinese.format_template(
                UiText::EditableProjectSaved,
                &[
                    ("image", "D:\\Screenshots\\capture.png"),
                    ("sidecar", "D:\\Screenshots\\capture.annotations.json"),
                ],
            ),
            "可编辑项目已保存到 D:\\Screenshots\\capture.png 和 D:\\Screenshots\\capture.annotations.json"
        );
        assert_eq!(
            Locale::SimplifiedChinese.text(UiText::AnnotationOpenCancelled),
            "已取消打开标注"
        );
    }

    #[test]
    fn pin_and_full_screen_export_feedback_localizes_paths_and_errors() {
        assert_eq!(
            Locale::English.format_template(
                UiText::PinnedImageSavedTo,
                &[("path", "D:\\Screenshots\\pinned.png")],
            ),
            "Pinned image saved to D:\\Screenshots\\pinned.png"
        );
        assert_eq!(
            Locale::SimplifiedChinese
                .format_template(UiText::FullScreenSaveFailed, &[("error", "磁盘空间不足")],),
            "无法保存全屏截图：磁盘空间不足"
        );
        assert_eq!(
            Locale::SimplifiedChinese.text(UiText::FullScreenCopyInProgress),
            "正在捕获全屏到剪贴板..."
        );
        assert_eq!(
            Locale::English.text(UiText::NotificationScreenshotCopied),
            "Screenshot copied to clipboard"
        );
    }
}
