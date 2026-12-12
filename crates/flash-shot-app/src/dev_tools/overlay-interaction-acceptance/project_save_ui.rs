//! Native B3 project-save acceptance using the production image editor and common dialogs.
//! All input is guarded by the existing isolated desktop runner. No system clipboard is used.

use super::*;
use flash_shot::domain::annotation::{
    Annotation, AnnotationCommand, AnnotationDocument, AnnotationId, AnnotationKind,
    AnnotationStyle, CommandHistory,
};
use std::os::windows::fs::OpenOptionsExt;
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE},
    UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::GetDlgCtrlID},
};

#[derive(serde::Serialize)]
pub(super) struct ProjectSaveReport {
    cancelled_unchanged: bool,
    overwrite_refused_unchanged: bool,
    locked_sidecar_unchanged: bool,
    same_editor_retry: bool,
    saved_pixels: ExactPixelMatchReport,
    saved_annotations_match: bool,
    reopened_pixels: ExactPixelMatchReport,
    reopened_annotations_match: bool,
    no_staging_residue: bool,
    input_released: bool,
    cleanup: CleanupReport,
}

fn sidecar(image: &Path) -> PathBuf {
    image.with_extension("annotations.json")
}

fn fixture() -> io::Result<(CaptureFrame, AnnotationDocument)> {
    const WIDTH: u32 = 960;
    const HEIGHT: u32 = 600;
    let mut pixels = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let value = if (x / 48 + y / 48).is_multiple_of(2) {
                32
            } else {
                224
            };
            pixels.extend_from_slice(&[value, value, value, 255]);
        }
    }
    let frame = acceptance_capture_frame(WIDTH, HEIGHT, pixels)?;
    let mut document = AnnotationDocument::new(frame.bounds).map_err(io::Error::other)?;
    CommandHistory::default()
        .apply(
            &mut document,
            AnnotationCommand::Insert(Annotation {
                id: AnnotationId::new(1),
                kind: AnnotationKind::Line {
                    start: PhysicalPoint { x: 80, y: 80 },
                    end: PhysicalPoint { x: 360, y: 180 },
                },
                style: AnnotationStyle::default(),
            }),
        )
        .map_err(io::Error::other)?;
    Ok((frame, document))
}

fn evidence_step(
    context: &WorkerContext,
    report: &mut AcceptanceReport,
    window: NativeWindow,
    step: &'static str,
    screenshot: &str,
) -> io::Result<()> {
    thread::sleep(context.settle_delay);
    let evidence = capture_evidence(context, screenshot, window)?;
    record_step(
        report,
        &context.report_path,
        step,
        guard_foreground(window.handle)?,
        Some(&evidence),
    )
}

fn open_save_dialog(
    context: &WorkerContext,
    report: &mut AcceptanceReport,
    editor: NativeWindow,
    controller: NativeWindow,
    target: &Path,
    step: &'static str,
    screenshot: &str,
) -> io::Result<NativeWindow> {
    focus_owned_window(editor, context.timeout)?;
    let mut state = query_capture_state(context, context.timeout)?;
    if !state.more_actions_visible {
        let selection = state
            .selection
            .ok_or_else(|| io::Error::other("editor lost selection"))?;
        let point = scroll_toolbar_more_point_for_capture_selection(
            editor.handle,
            selection,
            selection,
            state.annotation_controls_visible,
        )?;
        inject_settled_mouse_click(editor.handle, point, Duration::from_millis(75))?;
        state = wait_for_capture_state(context, "project More menu", |state| {
            state.more_actions_visible && state.overlay_count == 1
        })?;
    }
    let menu = state
        .secondary_menu_bounds
        .ok_or_else(|| io::Error::other("More menu has no bounds"))?;
    let client = client_bounds_for_window(editor.handle)?;
    let menu = translated_rect(menu, client.left, client.top)?;
    let point = more_menu_action_screen_point(
        menu,
        editor.dpi,
        WorkspaceMoreAction::SaveEditable,
        state.recognition_result_length.is_some(),
        state.recognition_retry.is_some(),
    )?;
    let known = visible_common_dialogs()?;
    inject_settled_mouse_click(editor.handle, point, Duration::from_millis(75))?;
    let dialog = wait_for_save_dialog(editor.handle, controller.handle, &known, context.timeout)?;
    thread::sleep(context.settle_delay);
    set_save_dialog_path(&dialog, target, context.timeout)?;
    evidence_step(context, report, dialog, step, screenshot)?;
    Ok(dialog)
}

fn confirmation_button(dialog: HWND, yes: bool) -> io::Result<PhysicalPoint> {
    unsafe extern "system" fn collect(child: HWND, parameter: LPARAM) -> BOOL {
        // SAFETY: EnumChildWindows synchronously borrows the supplied vector.
        unsafe { &mut *(parameter as *mut Vec<HWND>) }.push(child);
        1
    }
    let mut children: Vec<HWND> = Vec::new();
    // SAFETY: callback only accesses this live vector during the synchronous enumeration.
    unsafe {
        EnumChildWindows(
            dialog,
            Some(collect),
            &mut children as *mut Vec<HWND> as LPARAM,
        )
    };
    let mut choices = [Vec::new(), Vec::new()];
    for child in children {
        if unsafe { IsWindowVisible(child) == 0 || IsWindowEnabled(child) == 0 } {
            continue;
        }
        let label = window_text(child)?.replace('&', "");
        let label = label.trim();
        let id = unsafe { GetDlgCtrlID(child) };
        if label.eq_ignore_ascii_case("yes") && id != 7 {
            choices[0].push(child);
        } else if label.eq_ignore_ascii_case("no") && id != 6 {
            choices[1].push(child);
        }
    }
    if choices.iter().any(|choice| choice.len() != 1) {
        return Err(io::Error::other(
            "overwrite confirmation did not expose unique enabled Yes and No controls; no choice injected",
        ));
    }
    let child = choices[usize::from(!yes)][0];
    let mut rect = RECT::default();
    // SAFETY: child is a live window returned by the verified dialog's child enumeration.
    if unsafe { GetWindowRect(child, &mut rect) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return Err(io::Error::other("overwrite choice has empty bounds"));
    }
    Ok(PhysicalPoint {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    })
}

fn confirm_overwrite(
    context: &WorkerContext,
    report: &mut AcceptanceReport,
    editor: NativeWindow,
    dialog: NativeWindow,
    yes: bool,
    step: &'static str,
    screenshot: &str,
) -> io::Result<()> {
    inject_key(dialog.handle, VK_RETURN)?;
    let prompt = wait_for_save_permission_dialog(editor.handle, dialog.handle, context.timeout)?;
    thread::sleep(context.settle_delay);
    if !owner_chain_contains(prompt.handle, dialog.handle) {
        return Err(io::Error::other(
            "overwrite prompt is not owned by the expected Save dialog",
        ));
    }
    let (title, text) = dialog_text(prompt.handle)?;
    let message = format!("{title} {text}").to_ascii_lowercase();
    if !message.contains("replace") && !message.contains("already exists") {
        return Err(io::Error::other(format!(
            "unexpected confirmation prompt: {title}: {text}"
        )));
    }
    let point = confirmation_button(prompt.handle, yes)?;
    evidence_step(context, report, prompt, step, screenshot)?;
    inject_mouse_click(prompt.handle, point)?;
    wait_for_window_gone(
        prompt.handle,
        context.timeout,
        "overwrite confirmation choice",
    )?;
    if yes {
        wait_for_window_gone(dialog.handle, context.timeout, "confirmed project Save")?;
    } else {
        let retained =
            wait_for_owned_foreground_window(dialog.handle, context.timeout, "refused overwrite")?;
        inject_key(retained.handle, VK_ESCAPE)?;
        wait_for_window_gone(
            dialog.handle,
            context.timeout,
            "cancel refused overwrite Save",
        )?;
    }
    wait_for_no_visible_save_dialogs(context.timeout, "project Save dialog cleanup")
}

fn same_editor_status(
    context: &WorkerContext,
    editor: NativeWindow,
    original: &OverlayInteractionCaptureState,
    stage: &str,
    status: impl Fn(&str) -> bool,
) -> io::Result<()> {
    wait_for_capture_state(context, stage, |state| {
        state.session_state == "selecting"
            && state.overlay_count == 1
            && state.operation_generation == original.operation_generation
            && state.selection == original.selection
            && state.annotations == original.annotations
            && state.background_tasks_idle
            && status(&state.status)
    })?;
    if unsafe { IsWindow(editor.handle) } == 0 {
        return Err(io::Error::other(
            "original editor window closed during project save",
        ));
    }
    focus_owned_window(editor, context.timeout)
}

fn unchanged(directory: &Path, target: &Path, old_png: &[u8], old_json: &[u8]) -> io::Result<()> {
    if fs::read(target)? != old_png || fs::read(sidecar(target))? != old_json {
        return Err(io::Error::other(
            "original project bytes changed during cancellation or failure",
        ));
    }
    check_directory(directory)
}

fn check_directory(directory: &Path) -> io::Result<()> {
    let mut names = fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort();
    let expected = [
        "source.annotations.json",
        "source.png",
        "target.annotations.json",
        "target.png",
    ]
    .map(OsString::from);
    if names != expected {
        return Err(io::Error::other(format!(
            "unexpected project staging residue: {names:?}"
        )));
    }
    Ok(())
}

pub(super) fn execute(context: &WorkerContext, report: &mut AcceptanceReport) -> io::Result<()> {
    if context.use_system_clipboard {
        return Err(io::Error::other(
            "project acceptance must not use the system clipboard",
        ));
    }
    let directory = context.session_root.join("history").join("b3-project");
    fs::create_dir(&directory)?;
    let source = directory.join("source.png");
    let target = directory.join("target.png");
    let (frame, document) = fixture()?;
    frame.save_png(&source)?;
    fs::write(
        sidecar(&source),
        document.to_json().map_err(io::Error::other)?,
    )?;
    // Use a distinct valid old project, not malformed bytes, so overwrite and rollback are meaningful.
    let old_frame = acceptance_capture_frame(
        frame.width,
        frame.height,
        frame
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [255 - p[0], 255 - p[1], 255 - p[2], 255])
            .collect(),
    )?;
    old_frame.save_png(&target)?;
    let old_document = AnnotationDocument::new(frame.bounds).map_err(io::Error::other)?;
    fs::write(
        sidecar(&target),
        old_document.to_json().map_err(io::Error::other)?,
    )?;
    ensure_path_within(&target, &context.session_root)?;
    let old_png = fs::read(&target)?;
    let old_json = fs::read(sidecar(&target))?;
    let controller = wait_for_controller(context.timeout)?;
    focus_owned_window(controller, context.timeout)?;
    report.controller_window = Some(controller.report());
    recognition_ui::request_history_open(context, source)?;
    let original = recognition_ui::wait_for_editor_state(context, "project editor ready")?;
    let editor =
        wait_for_finished_image_overlay(controller.handle, ptr::null_mut(), context.timeout)?;
    focus_owned_window(editor, context.timeout)?;
    if original.selection != Some(frame.bounds)
        || original.annotations.len() != 1
        || original.annotations[0].id != 1
        || original.annotations[0].kind != "line"
    {
        return Err(io::Error::other(
            "seeded project annotation or selection did not load",
        ));
    }
    evidence_step(
        context,
        report,
        editor,
        "project_editor_ready",
        "01-project-editor.png",
    )?;

    let dialog = open_save_dialog(
        context,
        report,
        editor,
        controller,
        &target,
        "project_cancel_dialog",
        "02-project-cancel-dialog.png",
    )?;
    inject_key(dialog.handle, VK_ESCAPE)?;
    wait_for_window_gone(dialog.handle, context.timeout, "cancel project Save")?;
    wait_for_no_visible_save_dialogs(context.timeout, "cancel project Save")?;
    same_editor_status(
        context,
        editor,
        &original,
        "cancel project Save",
        |status| status == context.locale.text(UiText::EditableProjectSaveCancelled),
    )?;
    unchanged(&directory, &target, &old_png, &old_json)?;
    evidence_step(
        context,
        report,
        editor,
        "project_cancel_unchanged",
        "03-project-cancelled.png",
    )?;

    let dialog = open_save_dialog(
        context,
        report,
        editor,
        controller,
        &target,
        "project_refuse_dialog",
        "04-project-refuse-dialog.png",
    )?;
    confirm_overwrite(
        context,
        report,
        editor,
        dialog,
        false,
        "project_refuse_overwrite",
        "05-project-refuse-confirm.png",
    )?;
    same_editor_status(
        context,
        editor,
        &original,
        "refused project overwrite",
        |status| status == context.locale.text(UiText::EditableProjectSaveCancelled),
    )?;
    unchanged(&directory, &target, &old_png, &old_json)?;
    evidence_step(
        context,
        report,
        editor,
        "project_refusal_unchanged",
        "06-project-refused.png",
    )?;

    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(sidecar(&target))?;
    let dialog = open_save_dialog(
        context,
        report,
        editor,
        controller,
        &target,
        "project_locked_dialog",
        "07-project-locked-dialog.png",
    )?;
    confirm_overwrite(
        context,
        report,
        editor,
        dialog,
        true,
        "project_locked_confirm",
        "08-project-locked-confirm.png",
    )?;
    let failure_prefix = context
        .locale
        .text(UiText::EditableProjectSaveFailed)
        .split("{error}")
        .next()
        .unwrap_or_default();
    same_editor_status(
        context,
        editor,
        &original,
        "locked project sidecar",
        |status| !failure_prefix.is_empty() && status.starts_with(failure_prefix),
    )?;
    unchanged(&directory, &target, &old_png, &old_json)?;
    evidence_step(
        context,
        report,
        editor,
        "project_locked_rollback",
        "09-project-rollback.png",
    )?;
    drop(locked);

    let dialog = open_save_dialog(
        context,
        report,
        editor,
        controller,
        &target,
        "project_retry_dialog",
        "10-project-retry-dialog.png",
    )?;
    confirm_overwrite(
        context,
        report,
        editor,
        dialog,
        true,
        "project_retry_confirm",
        "11-project-retry-confirm.png",
    )?;
    let saved_status = context.locale.format_template(
        UiText::EditableProjectSaved,
        &[
            ("image", &target.display().to_string()),
            ("sidecar", &sidecar(&target).display().to_string()),
        ],
    );
    // Native path spelling can differ from the fixture path; match the localized success prefix
    // as well as the expected destination filename. Exact files and contents are checked below.
    let saved_prefix = context
        .locale
        .text(UiText::EditableProjectSaved)
        .split("{image}")
        .next()
        .unwrap_or_default();
    same_editor_status(
        context,
        editor,
        &original,
        "same editor project retry",
        |status| {
            status == saved_status
                || (!saved_prefix.is_empty()
                    && status.starts_with(saved_prefix)
                    && status.contains("target.png"))
        },
    )?;
    check_directory(&directory)?;
    let saved = CaptureFrame::open_png(&target)?;
    let saved_pixels = validate_same_pixel_content(&frame, &saved, "saved project PNG")?;
    let saved_document = AnnotationDocument::from_json(&fs::read_to_string(sidecar(&target))?)
        .map_err(io::Error::other)?;
    if saved_document != document
        || fs::read(&target)? == old_png
        || fs::read(sidecar(&target))? == old_json
    {
        return Err(io::Error::other(
            "successful overwrite did not persist the new PNG and annotations",
        ));
    }
    evidence_step(
        context,
        report,
        editor,
        "project_retry_saved",
        "12-project-saved.png",
    )?;
    recognition_ui::cancel_editor(context, report, editor, "project_close_before_reopen")?;

    // Open through the production history image reader, which loads the real sidecar.
    // This verifies the resulting editor state, not a substitute JSON-only readback.
    recognition_ui::request_history_open(context, target)?;
    let reopened = recognition_ui::wait_for_editor_state(context, "saved project reopened")?;
    let reopened_editor =
        wait_for_finished_image_overlay(controller.handle, ptr::null_mut(), context.timeout)?;
    focus_owned_window(reopened_editor, context.timeout)?;
    if reopened.selection != original.selection || reopened.annotations != original.annotations {
        return Err(io::Error::other(
            "reopened project selection or annotation state differs",
        ));
    }
    let reopened_frame = query_capture_content(context, context.timeout)?
        .selection
        .ok_or_else(|| io::Error::other("reopened project exposed no pixels"))?;
    let reopened_pixels =
        validate_same_pixel_content(&frame, &reopened_frame, "reopened project editor")?;
    evidence_step(
        context,
        report,
        reopened_editor,
        "project_reopened",
        "13-project-reopened.png",
    )?;
    recognition_ui::cancel_editor(context, report, reopened_editor, "project_close_reopened")?;
    unsafe { ShowWindow(controller.handle, SW_HIDE) };
    wait_for_window_gone(
        controller.handle,
        context.timeout,
        "project controller hide",
    )?;
    wait_for_no_visible_save_dialogs(context.timeout, "project final cleanup")?;
    ensure_capture_input_released()?;
    let state = wait_for_capture_state(context, "project cleanup", |state| {
        state.session_state == "idle"
            && state.selection.is_none()
            && state.overlay_count == 0
            && state.pinned_count == 0
            && state.background_tasks_idle
            && !state.capture_teardown_pending
            && state.capture_preflight_ready
    })?;
    let visible_process_windows = process_windows()?.len();
    if visible_process_windows != 0 {
        return Err(io::Error::other(
            "project acceptance left visible process windows",
        ));
    }
    check_directory(&directory)?;
    report.project_save = Some(ProjectSaveReport {
        cancelled_unchanged: true,
        overwrite_refused_unchanged: true,
        locked_sidecar_unchanged: true,
        same_editor_retry: true,
        saved_pixels,
        saved_annotations_match: true,
        reopened_pixels,
        reopened_annotations_match: true,
        no_staging_residue: true,
        input_released: true,
        cleanup: CleanupReport {
            session_state: state.session_state,
            overlay_count: state.overlay_count,
            pinned_count: state.pinned_count,
            capture_teardown_pending: state.capture_teardown_pending,
            visible_process_windows,
            capture_preflight_ready: state.capture_preflight_ready,
        },
    });
    write_report(&context.report_path, report)
}
