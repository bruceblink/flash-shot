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
    UI::{
        Input::KeyboardAndMouse::IsWindowEnabled,
        WindowsAndMessaging::{GetDlgCtrlID, GetParent},
    },
};

#[derive(serde::Serialize)]
pub(super) struct ProjectSaveReport {
    cancelled_unchanged: bool,
    overwrite_refused_unchanged: bool,
    normalized_project_refusals_unchanged: bool,
    orphan_sidecar_refusal_unchanged: bool,
    normalized_image_refusal_unchanged: bool,
    normalized_annotations_refusal_unchanged: bool,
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

// Conventional Win32 common-dialog identifiers: edt1 and cmb13. Modern shell dialogs
// may nest the filename Edit under the filename combo rather than assign edt1 to the Edit.
const FILE_NAME_EDIT_ID: i32 = 0x0480;
const FILE_NAME_COMBO_ID: i32 = 0x047c;

fn generated_project_name(name: &str) -> bool {
    (name.ends_with(".png") && is_default_image_filename(name))
        || is_default_image_filename(&format!("{name}.png"))
}

/// Match only the default filename belonging to the verified save action.
/// Windows can hide the final extension in the shell filename Edit.
#[derive(Clone, Copy, Debug)]
enum SaveFilenameKind {
    GeneratedPng,
    Annotations,
}

impl SaveFilenameKind {
    fn matches(self, name: &str) -> bool {
        match self {
            Self::GeneratedPng => generated_project_name(name),
            Self::Annotations => matches!(
                name,
                "flash-shot.annotations.json" | "flash-shot.annotations"
            ),
        }
    }
}

#[cfg(test)]
#[test]
fn final_save_filename_matching_is_specific_to_the_verified_action() {
    let stem = "FlashShot-20261212083500-018f2b50-7b2d-7cc0-8000-000000000000";
    for name in ["flash-shot.annotations.json", "flash-shot.annotations"] {
        assert!(SaveFilenameKind::Annotations.matches(name));
        assert!(!SaveFilenameKind::GeneratedPng.matches(name));
    }
    for name in [stem.to_owned(), format!("{stem}.png")] {
        assert!(SaveFilenameKind::GeneratedPng.matches(&name));
        assert!(!SaveFilenameKind::Annotations.matches(&name));
    }
    for name in [
        "",
        "Search",
        "flash-shot",
        "flash-shot.json",
        "flash-shot.annotations.txt",
        "other-flash-shot.annotations",
        "flash-shot.annotations.json.bak",
    ] {
        assert!(!SaveFilenameKind::Annotations.matches(name), "{name}");
    }
}

fn dialog_children(dialog: HWND) -> Vec<HWND> {
    unsafe extern "system" fn collect(child: HWND, parameter: LPARAM) -> BOOL {
        // SAFETY: EnumChildWindows synchronously borrows this vector.
        unsafe { &mut *(parameter as *mut Vec<HWND>) }.push(child);
        1
    }
    let mut children: Vec<HWND> = Vec::new();
    // SAFETY: callback only accesses this live vector during synchronous enumeration.
    unsafe {
        EnumChildWindows(
            dialog,
            Some(collect),
            &mut children as *mut Vec<HWND> as LPARAM,
        )
    };
    children
}

fn has_filename_combo_ancestor(dialog: HWND, edit: HWND) -> bool {
    let mut parent = edit;
    for _ in 0..16 {
        // SAFETY: GetParent only queries a borrowed HWND.
        parent = unsafe { GetParent(parent) };
        if parent.is_null() || parent == dialog {
            return false;
        }
        if unsafe { IsChild(dialog, parent) } == 0 {
            return false;
        }
        if unsafe { GetDlgCtrlID(parent) } == FILE_NAME_COMBO_ID
            && window_class_name(parent)
                .is_ok_and(|class| matches!(class.as_str(), "ComboBox" | "ComboBoxEx32"))
        {
            return true;
        }
    }
    false
}

/// Keep a bounded inventory even when the shell exposes no matching default filename.
/// Only dialog-owned controls are queried, and the caller has already checked the app action.
fn filename_edit_candidates(
    dialog: HWND,
    kind: SaveFilenameKind,
) -> io::Result<(Vec<NativeWindow>, String)> {
    guard_foreground(dialog)?;
    let (title, text) = dialog_text(dialog)?;
    let mut inventory = format!("title={title:?}\ntext={text:?}\nexpected_kind={kind:?}\n");
    let mut candidates = Vec::new();
    for child in dialog_children(dialog) {
        if unsafe { IsChild(dialog, child) } == 0
            || unsafe { IsWindowVisible(child) } == 0
            || unsafe { IsWindowEnabled(child) } == 0
        {
            continue;
        }
        let class = window_class_name(child)?;
        if !matches!(class.as_str(), "Edit" | "ComboBox" | "ComboBoxEx32") {
            continue;
        }
        let id = unsafe { GetDlgCtrlID(child) };
        let value = window_text(child)?;
        let structural = class == "Edit"
            && (id == FILE_NAME_EDIT_ID || has_filename_combo_ancestor(dialog, child));
        let default_name = class == "Edit" && kind.matches(&value);
        use std::fmt::Write as _;
        let _ = writeln!(
            inventory,
            "class={class:?} id={id} text={value:?} filename_structure={structural} expected_default_name={default_name}"
        );
        // Never fall back to an arbitrary blank Edit or a search field. Only accept a
        // matching action-specific default name or a native filename control.
        if structural || default_name {
            candidates.push(owned_window(child)?);
        }
    }
    Ok((candidates, inventory))
}

// Retain the exact filename control and isolated target that were verified while typing.
struct ProjectSaveDialog {
    window: NativeWindow,
    edit: NativeWindow,
    target: PathBuf,
}

fn set_project_save_dialog_path(
    context: &WorkerContext,
    dialog: NativeWindow,
    target: &Path,
    diagnostic: &Path,
    kind: SaveFilenameKind,
) -> io::Result<NativeWindow> {
    let deadline = Instant::now() + context.timeout;
    let edit = loop {
        let (mut candidates, inventory) = filename_edit_candidates(dialog.handle, kind)?;
        fs::write(diagnostic, &inventory)?;
        if candidates.len() == 1 {
            break candidates.remove(0);
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "expected exactly one {kind:?} filename control, found {}; no filename input injected; inventory: {}",
                    candidates.len(),
                    diagnostic.display()
                ),
            ));
        }
        thread::sleep(Duration::from_millis(50));
    };
    if edit.bounds.width() == 0 || edit.bounds.height() == 0 {
        return Err(io::Error::other("project filename edit has empty bounds"));
    }
    let center = PhysicalPoint {
        x: edit.bounds.left + edit.bounds.width() as i32 / 2,
        y: edit.bounds.top + edit.bounds.height() as i32 / 2,
    };
    inject_mouse_click(dialog.handle, center)?;
    wait_for_window_focus(dialog.handle, edit.handle, context.timeout)?;
    inject_select_all(dialog.handle)?;
    let target_text = target.to_string_lossy().into_owned();
    inject_unicode_text(dialog.handle, &target_text)?;
    wait_for_window_text(edit.handle, &target_text, context.timeout)?;
    // The native control must still belong to this dialog when the caller submits it.
    guard_foreground(dialog.handle)?;
    wait_for_window_focus(dialog.handle, edit.handle, context.timeout)?;
    Ok(edit)
}

#[cfg(test)]
#[test]
fn editable_project_generated_name_accepts_png_or_hidden_extension_only() {
    let stem = "FlashShot-20261212083500-018f2b50-7b2d-7cc0-8000-000000000000";
    assert!(generated_project_name(stem));
    assert!(generated_project_name(&format!("{stem}.png")));
    for invalid in [
        format!("{stem}.jpg"),
        format!("{stem}.png.tmp"),
        format!("other-{stem}"),
        "flash-shot.annotations.json".to_owned(),
        "FlashShot-20261212-018f2b50-7b2d-7cc0-8000-000000000000.png".to_owned(),
        String::new(),
    ] {
        assert!(!generated_project_name(&invalid), "{invalid}");
    }
}

fn open_save_dialog(
    context: &WorkerContext,
    report: &mut AcceptanceReport,
    editor: NativeWindow,
    controller: NativeWindow,
    target: &Path,
    action: (WorkspaceMoreAction, &'static str),
    screenshot: &str,
) -> io::Result<ProjectSaveDialog> {
    let (action, step) = action;
    focus_owned_window(editor, context.timeout)?;
    let state = query_capture_state(context, context.timeout)?;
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
    }
    wait_for_capture_state(context, "project More menu", |state| {
        state.more_actions_visible
            && state.overlay_count == 1
            && state.secondary_menu_bounds.is_some()
    })?;
    let stem = screenshot
        .strip_suffix(".png")
        .ok_or_else(|| io::Error::other("invalid evidence name"))?;
    evidence_step(
        context,
        report,
        editor,
        "project_save_menu_before_input",
        &format!("{stem}-menu.png"),
    )?;
    // Re-read the rendered layout after settling rather than using pre-paint menu bounds.
    let state = query_capture_state(context, context.timeout)?;
    if !state.more_actions_visible || state.overlay_count != 1 {
        return Err(io::Error::other(
            "project More menu closed before selecting Save Editable",
        ));
    }
    let menu = state
        .secondary_menu_bounds
        .ok_or_else(|| io::Error::other("More menu has no bounds"))?;
    let client = client_bounds_for_window(editor.handle)?;
    let menu = translated_rect(menu, client.left, client.top)?;
    let point = more_menu_action_screen_point(
        menu,
        editor.dpi,
        action,
        state.recognition_result_length.is_some(),
        state.recognition_retry.is_some(),
    )?;
    fs::write(
        context.session_root.join(format!("{stem}-menu-layout.txt")),
        format!("client={client:?}\nmenu={menu:?}\npoint={point:?}\n"),
    )?;
    let known = visible_common_dialogs()?;
    inject_settled_mouse_click(editor.handle, point, Duration::from_millis(75))?;
    let dialog = wait_for_save_dialog(editor.handle, controller.handle, &known, context.timeout)?;
    evidence_step(
        context,
        report,
        dialog,
        "project_save_dialog_before_input",
        &format!("{stem}-before-input.png"),
    )?;
    // A common dialog alone does not prove that the Save Editable action was selected.
    // GPUI runs the native dialog on a separate thread, so the editor status remains queryable.
    let (choosing_key, kind) = match action {
        WorkspaceMoreAction::SaveEditable => (
            UiText::EditableProjectSaveChoosing,
            SaveFilenameKind::GeneratedPng,
        ),
        WorkspaceMoreAction::SaveAnnotations => (
            UiText::AnnotationSaveChoosing,
            SaveFilenameKind::Annotations,
        ),
        _ => return Err(io::Error::other("unexpected More save action")),
    };
    let choosing = context.locale.text(choosing_key);
    let state = query_capture_state(context, context.timeout)?;
    let diagnostic = context.session_root.join(format!("{stem}-controls.txt"));
    let (_, inventory) = filename_edit_candidates(dialog.handle, kind)?;
    fs::write(
        context
            .session_root
            .join(format!("{stem}-action-state.txt")),
        format!(
            "editor_status={:?}\nexpected_status={choosing:?}\n",
            state.status
        ),
    )?;
    fs::write(&diagnostic, &inventory)?;
    if state.status != choosing {
        return Err(io::Error::other(format!(
            "Save action {action:?} not confirmed; expected {choosing:?}, observed {:?}; no filename input injected",
            state.status
        )));
    }
    let edit = set_project_save_dialog_path(context, dialog, target, &diagnostic, kind)?;
    evidence_step(context, report, dialog, step, screenshot)?;
    Ok(ProjectSaveDialog {
        window: dialog,
        edit,
        target: target.to_owned(),
    })
}

/// Windows IFileSaveDialog uses this title for the native overwrite confirmation.
/// On Windows Server 2025 its message body is rendered by DirectUI, so HWND text
/// enumeration exposes only the Yes/No button labels (CI run 48914139218).
fn is_overwrite_confirmation_title(title: &str) -> bool {
    title.trim().eq_ignore_ascii_case("Confirm Save As")
}

/// A visible, enabled native button must have an unambiguous English label.
/// Reject a contradictory standard Win32 IDYES (6) / IDNO (7).
fn overwrite_button_choice(class: &str, label: &str, id: i32) -> Option<bool> {
    if !class.eq_ignore_ascii_case("Button") {
        return None;
    }
    let label = label.replace('&', "");
    match label.trim().to_ascii_lowercase().as_str() {
        "yes" if id != 7 => Some(true),
        "no" if id != 6 => Some(false),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn editable_project_overwrite_prompt_requires_exact_title_and_native_buttons() {
    assert!(is_overwrite_confirmation_title("Confirm Save As"));
    assert!(is_overwrite_confirmation_title(" confirm save as "));
    for title in [
        "Save As",
        "Confirm",
        "Confirm File Replace",
        "Access Denied",
        "",
    ] {
        assert!(!is_overwrite_confirmation_title(title));
    }
    assert_eq!(overwrite_button_choice("Button", "&Yes", 6), Some(true));
    assert_eq!(overwrite_button_choice("Button", "&No", 7), Some(false));
    assert_eq!(overwrite_button_choice("Button", "Yes", 100), Some(true));
    assert_eq!(overwrite_button_choice("Button", "&Yes", 7), None);
    assert_eq!(overwrite_button_choice("Button", "&No", 6), None);
    assert_eq!(overwrite_button_choice("Static", "Yes", 6), None);
    assert_eq!(overwrite_button_choice("Button", "Cancel", 2), None);
}

// TaskDialogIndirect can render its main instruction and body in DirectUI
// without exposing those strings as child HWND text. Query the accessibility
// tree of the verified process-owned foreground dialog, not the desktop.
fn final_prompt_accessible_text(dialog: HWND) -> io::Result<String> {
    use windows::Win32::{
        Foundation::HWND as WindowsHwnd,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::{CUIAutomation8, IUIAutomation, TreeScope_Descendants},
    };

    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            // SAFETY: balances the successful initialization on this worker thread.
            unsafe { CoUninitialize() };
        }
    }

    guard_foreground(dialog)?;
    // SAFETY: initialize COM on the acceptance worker and retain its guard until
    // all accessibility interface references are dropped.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
        .ok()
        .map_err(io::Error::other)?;
    let _com = ComGuard;
    // SAFETY: query an owned, verified dialog HWND and its read-only UIA tree.
    let names = unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .map_err(io::Error::other)?;
        let root = automation
            .ElementFromHandle(WindowsHwnd(dialog))
            .map_err(io::Error::other)?;
        let pid = process::id() as i32;
        if root.CurrentProcessId().map_err(io::Error::other)? != pid {
            return Err(io::Error::other(
                "final save UIA root belongs to another process",
            ));
        }
        let condition = automation.CreateTrueCondition().map_err(io::Error::other)?;
        let elements = root
            .FindAll(TreeScope_Descendants, &condition)
            .map_err(io::Error::other)?;
        let count = elements.Length().map_err(io::Error::other)?;
        if !(1..=128).contains(&count) {
            return Err(io::Error::other(format!(
                "unexpected final save UIA descendant count: {count}"
            )));
        }
        let mut names = Vec::new();
        for index in 0..count {
            let element = elements.GetElement(index).map_err(io::Error::other)?;
            if element.CurrentProcessId().map_err(io::Error::other)? != pid
                || element
                    .CurrentIsOffscreen()
                    .map_err(io::Error::other)?
                    .as_bool()
            {
                continue;
            }
            let name = element.CurrentName().map_err(io::Error::other)?.to_string();
            if !name.trim().is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
        names.join(" | ")
    };
    guard_foreground(dialog)?;
    Ok(names)
}

fn final_prompt_matches(
    title: &str,
    text: &str,
    primary: &Path,
    sidecar: Option<&Path>,
    locale: Locale,
) -> bool {
    let folded = text.to_lowercase();
    let contains_member = |path: &Path| {
        let expected = path.display().to_string().to_lowercase();
        folded.split(['\r', '\n', '|']).any(|part| {
            let part = part.trim();
            part == expected
                || [
                    UiText::FinalSaveReplaceMember,
                    UiText::FinalSaveCreateMember,
                ]
                .into_iter()
                .any(|action| {
                    part.strip_prefix(&format!("{}:", locale.text(action).to_lowercase()))
                        .is_some_and(|value| value.trim() == expected)
                })
        })
    };
    title.trim().eq_ignore_ascii_case("Warning")
        && text.contains(locale.text(UiText::FinalSaveOverwriteTitle))
        && contains_member(primary)
        && sidecar.is_none_or(contains_member)
}

#[cfg(test)]
#[test]
fn final_save_native_prompt_requires_exact_member_paths() {
    let primary = Path::new("C:/isolated/target.png");
    let sidecar = Path::new("C:/isolated/target.annotations.json");
    let locale = Locale::English;
    let title = locale.text(UiText::FinalSaveOverwriteTitle);
    let text = format!("{title} | {} | {}", primary.display(), sidecar.display());
    assert!(final_prompt_matches(
        "Warning",
        &text,
        primary,
        Some(sidecar),
        locale
    ));
    assert!(!final_prompt_matches(
        "Confirm Save As",
        &text,
        primary,
        Some(sidecar),
        locale
    ));
    assert!(!final_prompt_matches(
        "Warning",
        title,
        primary,
        Some(sidecar),
        locale
    ));
    assert!(!final_prompt_matches(
        "Warning",
        &format!("{title} | {}", primary.display()),
        primary,
        Some(sidecar),
        locale
    ));
    let other = format!(
        "{title} | {}.bak | {}",
        primary.display(),
        sidecar.display()
    );
    assert!(!final_prompt_matches(
        "Warning",
        &other,
        primary,
        Some(sidecar),
        locale
    ));
    let labeled = format!(
        "{title} | Replace existing file: {}\nCreate new file: {}",
        primary.display(),
        sidecar.display()
    );
    assert!(final_prompt_matches(
        "Warning",
        &labeled,
        primary,
        Some(sidecar),
        locale
    ));
    let shortened = format!("{title} | C:/.../target.png | C:/.../target.annotations.json");
    assert!(!final_prompt_matches(
        "Warning",
        &shortened,
        primary,
        Some(sidecar),
        locale
    ));
}

fn confirmation_button(
    dialog: HWND,
    yes: bool,
    diagnostic: &Path,
    final_members: Option<(&Path, Option<&Path>, Locale)>,
) -> io::Result<PhysicalPoint> {
    guard_foreground(dialog)?;
    let (title, text) = dialog_text(dialog)?;
    let mut inventory = format!("title={title:?}\ntext={text:?}\nrequested_yes={yes}\n");
    let mut choices = [Vec::new(), Vec::new()];
    for child in dialog_children(dialog) {
        if unsafe {
            IsChild(dialog, child) == 0
                || IsWindowVisible(child) == 0
                || IsWindowEnabled(child) == 0
        } {
            continue;
        }
        let class = window_class_name(child)?;
        let label = window_text(child)?;
        let id = unsafe { GetDlgCtrlID(child) };
        use std::fmt::Write as _;
        let _ = writeln!(inventory, "class={class:?} id={id} text={label:?}");
        let choice = if let Some((_, _, locale)) = final_members {
            final_overwrite_button_choice(&class, &label, id, locale)
        } else {
            overwrite_button_choice(&class, &label, id)
        };
        if let Some(choice) = choice {
            owned_window(child)?;
            choices[usize::from(!choice)].push(child);
        }
    }
    // Keep the HWND inventory even if the UIA provider fails.
    fs::write(diagnostic, &inventory)?;
    let expected_prompt = if let Some((primary, sidecar, locale)) = final_members {
        // On Windows Server 2025 the DirectUI body and instruction are not
        // available through GetWindowTextW. Require the same exact content
        // from the process-owned accessibility tree instead; never match only
        // the generic Warning title or the two button labels.
        let accessible = final_prompt_accessible_text(dialog)?;
        use std::fmt::Write as _;
        let _ = writeln!(inventory, "uia_text={accessible:?}");
        fs::write(diagnostic, &inventory)?;
        final_prompt_matches(
            &title,
            &format!("{text} | {accessible}"),
            primary,
            sidecar,
            locale,
        )
    } else {
        is_overwrite_confirmation_title(&title)
    };
    if !expected_prompt {
        return Err(io::Error::other(format!(
            "unexpected confirmation prompt: {title}: {text}; no choice injected"
        )));
    }
    if choices.iter().any(|choice| choice.len() != 1) {
        return Err(io::Error::other(
            "overwrite confirmation did not expose unique enabled approval and refusal buttons; no choice injected",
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
    let point = PhysicalPoint {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    };
    // SAFETY: WindowFromPoint only observes the current native hit target.
    let hit = unsafe {
        WindowFromPoint(POINT {
            x: point.x,
            y: point.y,
        })
    };
    if hit != child && unsafe { IsChild(child, hit) } == 0 {
        return Err(io::Error::other(
            "overwrite choice is obscured; no choice injected",
        ));
    }
    Ok(point)
}

fn final_overwrite_button_choice(
    class: &str,
    label: &str,
    id: i32,
    locale: Locale,
) -> Option<bool> {
    if !class.eq_ignore_ascii_case("Button") {
        return None;
    }
    let label = label.replace('&', "");
    // DirectUI wraps the TaskDialog buttons and reports ID 0 in the observed
    // hosted desktop. Accept that only with the exact localized label; any
    // contradictory nonzero ID remains invalid. The caller also requires a
    // verified owner, full prompt content and exactly one button per choice.
    match id {
        0 | 1 if label.trim() == locale.text(UiText::FinalSaveOverwriteConfirm) => Some(true),
        0 | 2 if label.trim() == locale.text(UiText::FinalSaveOverwriteCancel) => Some(false),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn final_save_native_prompt_buttons_require_exact_action_and_id() {
    for locale in [Locale::English, Locale::SimplifiedChinese] {
        let approve = locale.text(UiText::FinalSaveOverwriteConfirm);
        let cancel = locale.text(UiText::FinalSaveOverwriteCancel);
        assert_eq!(
            final_overwrite_button_choice("Button", approve, 1, locale),
            Some(true)
        );
        assert_eq!(
            final_overwrite_button_choice("Button", cancel, 2, locale),
            Some(false)
        );
        assert_eq!(
            final_overwrite_button_choice("Button", approve, 0, locale),
            Some(true)
        );
        assert_eq!(
            final_overwrite_button_choice("Button", cancel, 0, locale),
            Some(false)
        );
        assert_eq!(
            final_overwrite_button_choice("Button", "Other", 0, locale),
            None
        );
        assert_eq!(
            final_overwrite_button_choice("Button", approve, 2, locale),
            None
        );
        assert_eq!(
            final_overwrite_button_choice("Button", cancel, 1, locale),
            None
        );
        assert_eq!(
            final_overwrite_button_choice("Static", approve, 1, locale),
            None
        );
    }
}

// Canonicalize existing paths or the existing parent of a new file. The
// acceptance runner must not write outside its isolated session directory.
fn ensure_isolated_save_target(path: &Path, root: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => ensure_path_within(path, root),
        Ok(_) => Err(io::Error::other(
            "isolated save target is not a regular file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = path
                .parent()
                .ok_or_else(|| io::Error::other("save target has no parent"))?;
            if path.file_name().is_none() {
                return Err(io::Error::other("save target has no filename"));
            }
            ensure_path_within(parent, root)
        }
        Err(error) => Err(error),
    }
}

fn confirm_final_overwrite(
    context: &WorkerContext,
    report: &mut AcceptanceReport,
    editor: NativeWindow,
    primary: &Path,
    sidecar: Option<&Path>,
    approved: bool,
    screenshot: &str,
) -> io::Result<()> {
    ensure_isolated_save_target(primary, &context.session_root)?;
    if let Some(sidecar) = sidecar {
        ensure_isolated_save_target(sidecar, &context.session_root)?;
    }
    let prompt = wait_for_save_permission_dialog(editor.handle, ptr::null_mut(), context.timeout)?;
    if !owner_chain_contains(prompt.handle, editor.handle) {
        return Err(io::Error::other(
            "final save prompt is not owned by the editor",
        ));
    }
    evidence_step(
        context,
        report,
        prompt,
        "final_save_confirmation",
        screenshot,
    )?;
    let stem = screenshot
        .strip_suffix(".png")
        .ok_or_else(|| io::Error::other("invalid evidence name"))?;
    let point = confirmation_button(
        prompt.handle,
        approved,
        &context.session_root.join(format!("{stem}-controls.txt")),
        Some((primary, sidecar, context.locale)),
    )?;
    inject_mouse_click(prompt.handle, point)?;
    wait_for_window_gone(prompt.handle, context.timeout, "final save confirmation")?;
    wait_for_no_visible_save_dialogs(context.timeout, "final save confirmation cleanup")
}

fn submit_new_chooser_path(context: &WorkerContext, dialog: ProjectSaveDialog) -> io::Result<()> {
    ensure_isolated_save_target(&dialog.target, &context.session_root)?;
    if dialog.target.exists() {
        return Err(io::Error::other(
            "chooser path must not exist before normalization",
        ));
    }
    guard_foreground(dialog.window.handle)?;
    owned_window(dialog.edit.handle)?;
    if unsafe { IsChild(dialog.window.handle, dialog.edit.handle) } == 0 {
        return Err(io::Error::other(
            "filename control no longer belongs to Save As",
        ));
    }
    wait_for_window_focus(dialog.window.handle, dialog.edit.handle, context.timeout)?;
    if window_text(dialog.edit.handle)? != dialog.target.to_string_lossy() {
        return Err(io::Error::other("filename changed before submission"));
    }
    inject_key(dialog.window.handle, VK_RETURN)?;
    wait_for_window_gone(
        dialog.window.handle,
        context.timeout,
        "normalized Save As path",
    )
}

/// Shared guarded filename entry for an isolated, new PNG export. This uses
/// the B8 filename-control inventory and verifies the exact typed path again
/// immediately before submission.
pub(super) fn submit_isolated_new_png(
    context: &WorkerContext,
    window: NativeWindow,
    target: &Path,
    diagnostic: &Path,
) -> io::Result<()> {
    ensure_isolated_save_target(target, &context.session_root)?;
    if target.exists() || target.extension().and_then(|value| value.to_str()) != Some("png") {
        return Err(io::Error::other(
            "new PNG export requires an absent isolated .png path",
        ));
    }
    let edit = set_project_save_dialog_path(
        context,
        window,
        target,
        diagnostic,
        SaveFilenameKind::GeneratedPng,
    )?;
    submit_new_chooser_path(
        context,
        ProjectSaveDialog {
            window,
            edit,
            target: target.to_owned(),
        },
    )
}

fn confirm_overwrite(
    context: &WorkerContext,
    report: &mut AcceptanceReport,
    editor: NativeWindow,
    dialog: ProjectSaveDialog,
    yes: bool,
    step: &'static str,
    screenshot: &str,
) -> io::Result<()> {
    // Bind the confirmation to the real existing fixture and the exact verified
    // filename edit immediately before submitting. No generic Yes/No prompt is accepted.
    ensure_path_within(&dialog.target, &context.session_root)?;
    if !dialog.target.is_file() || !sidecar(&dialog.target).is_file() {
        return Err(io::Error::other(
            "overwrite target is not the existing fixture pair",
        ));
    }
    let save = dialog.window;
    guard_foreground(save.handle)?;
    owned_window(dialog.edit.handle)?;
    if unsafe { IsChild(save.handle, dialog.edit.handle) } == 0 {
        return Err(io::Error::other(
            "verified filename edit no longer belongs to Save As",
        ));
    }
    wait_for_window_focus(save.handle, dialog.edit.handle, context.timeout)?;
    if window_text(dialog.edit.handle)? != dialog.target.to_string_lossy() {
        return Err(io::Error::other(
            "overwrite filename changed before submission",
        ));
    }
    inject_key(save.handle, VK_RETURN)?;
    let prompt = wait_for_save_permission_dialog(editor.handle, save.handle, context.timeout)?;
    thread::sleep(context.settle_delay);
    if !owner_chain_contains(prompt.handle, save.handle) {
        return Err(io::Error::other(
            "overwrite prompt is not owned by the expected Save dialog",
        ));
    }
    evidence_step(context, report, prompt, step, screenshot)?;
    let stem = screenshot
        .strip_suffix(".png")
        .ok_or_else(|| io::Error::other("invalid evidence name"))?;
    let diagnostic = context.session_root.join(format!("{stem}-controls.txt"));
    let point = confirmation_button(prompt.handle, yes, &diagnostic, None)?;
    inject_mouse_click(prompt.handle, point)?;
    wait_for_window_gone(
        prompt.handle,
        context.timeout,
        "overwrite confirmation choice",
    )?;
    if yes {
        wait_for_window_gone(save.handle, context.timeout, "confirmed project Save")?;
        // B8 explicitly authorizes the entire normalized pair after the shell's
        // original-file confirmation. B3 rollback tests must pass both prompts.
        let sidecar = sidecar(&dialog.target);
        confirm_final_overwrite(
            context,
            report,
            editor,
            &dialog.target,
            Some(&sidecar),
            true,
            &format!("{stem}-final.png"),
        )?;
    } else {
        let retained =
            wait_for_owned_foreground_window(save.handle, context.timeout, "refused overwrite")?;
        inject_key(retained.handle, VK_ESCAPE)?;
        wait_for_window_gone(
            save.handle,
            context.timeout,
            "cancel refused overwrite Save",
        )?;
    }
    wait_for_no_visible_save_dialogs(context.timeout, "project Save dialog cleanup")
}

// Returning to Selecting may immediately refresh the status bar with the pixel
// beneath the mouse after a native modal closes. Accept only the exact localized
// dimensions status or a hover status reconstructed from the original frame.
// Do not let arbitrary status text (including Save errors) satisfy this gate.
fn image_refusal_status_matches(locale: Locale, frame: &CaptureFrame, status: &str) -> bool {
    let width = frame.bounds.width().to_string();
    let height = frame.bounds.height().to_string();
    let dimensions = [("width", width.as_str()), ("height", height.as_str())];
    if status == locale.format_template(UiText::SelectionDimensions, &dimensions) {
        return true;
    }
    let Some((_, hover)) = status.split_once(" | (") else {
        return false;
    };
    let Some((coordinates, _)) = hover.split_once(") ") else {
        return false;
    };
    let Some((x, y)) = coordinates.split_once(", ") else {
        return false;
    };
    let (Ok(x), Ok(y)) = (x.parse::<i32>(), y.parse::<i32>()) else {
        return false;
    };
    let Some(color) = frame.pixel_at(PhysicalPoint { x, y }) else {
        return false;
    };
    status
        == locale.format_template(
            UiText::SelectionHoverDetails,
            &[
                dimensions[0],
                dimensions[1],
                ("x", &x.to_string()),
                ("y", &y.to_string()),
                ("color", &color.hex_rgb()),
            ],
        )
}

#[cfg(test)]
#[test]
fn final_save_image_refusal_accepts_only_original_selection_or_verified_hover() {
    let frame = acceptance_capture_frame(2, 1, vec![32, 32, 32, 255, 224, 224, 224, 255]).unwrap();
    for locale in [Locale::English, Locale::SimplifiedChinese] {
        let dimensions = locale.format_template(
            UiText::SelectionDimensions,
            &[("width", "2"), ("height", "1")],
        );
        assert!(image_refusal_status_matches(locale, &frame, &dimensions));
        let hover = |width: &str, x: &str, color: &str| {
            locale.format_template(
                UiText::SelectionHoverDetails,
                &[
                    ("width", width),
                    ("height", "1"),
                    ("x", x),
                    ("y", "0"),
                    ("color", color),
                ],
            )
        };
        assert!(image_refusal_status_matches(
            locale,
            &frame,
            &hover("2", "0", "#202020")
        ));
        assert!(image_refusal_status_matches(
            locale,
            &frame,
            &hover("2", "1", "#E0E0E0")
        ));
        assert!(!image_refusal_status_matches(
            locale,
            &frame,
            &hover("2", "0", "#E0E0E0")
        ));
        assert!(!image_refusal_status_matches(
            locale,
            &frame,
            &hover("2", "2", "#202020")
        ));
        assert!(!image_refusal_status_matches(
            locale,
            &frame,
            &hover("3", "0", "#202020")
        ));
        assert!(!image_refusal_status_matches(locale, &frame, "Save failed"));
        assert!(!image_refusal_status_matches(
            locale,
            &frame,
            "Choose where to save the selection..."
        ));
    }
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
        (WorkspaceMoreAction::SaveEditable, "project_cancel_dialog"),
        "02-project-cancel-dialog.png",
    )?;
    inject_key(dialog.window.handle, VK_ESCAPE)?;
    wait_for_window_gone(dialog.window.handle, context.timeout, "cancel project Save")?;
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
        (WorkspaceMoreAction::SaveEditable, "project_refuse_dialog"),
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

    // The shell sees nonexistent names; only our normalized-path confirmation
    // protects the existing pair. Refuse both missing and changed suffixes.
    for (name, tag) in [
        ("target", "missing-suffix"),
        ("target.txt", "changed-suffix"),
    ] {
        let chosen = directory.join(name);
        let dialog = open_save_dialog(
            context,
            report,
            editor,
            controller,
            &chosen,
            (
                WorkspaceMoreAction::SaveEditable,
                "final_save_project_normalized",
            ),
            &format!("b8-project-{tag}-chooser.png"),
        )?;
        submit_new_chooser_path(context, dialog)?;
        let json = sidecar(&target);
        confirm_final_overwrite(
            context,
            report,
            editor,
            &target,
            Some(&json),
            false,
            &format!("b8-project-{tag}-refused.png"),
        )?;
        same_editor_status(
            context,
            editor,
            &original,
            "normalized project refusal",
            |status| status == context.locale.text(UiText::EditableProjectSaveCancelled),
        )?;
        unchanged(&directory, &target, &old_png, &old_json)?;
    }

    // A sidecar alone is not implicit authorization to overwrite it.
    let orphan_png = directory.join("orphan.png");
    let orphan_json = sidecar(&orphan_png);
    fs::write(&orphan_json, &old_json)?;
    let dialog = open_save_dialog(
        context,
        report,
        editor,
        controller,
        &directory.join("orphan.txt"),
        (
            WorkspaceMoreAction::SaveEditable,
            "final_save_orphan_sidecar",
        ),
        "b8-orphan-chooser.png",
    )?;
    submit_new_chooser_path(context, dialog)?;
    confirm_final_overwrite(
        context,
        report,
        editor,
        &orphan_png,
        Some(&orphan_json),
        false,
        "b8-orphan-refused.png",
    )?;
    same_editor_status(
        context,
        editor,
        &original,
        "orphan sidecar refusal",
        |status| status == context.locale.text(UiText::EditableProjectSaveCancelled),
    )?;
    if orphan_png.exists() || fs::read(&orphan_json)? != old_json {
        return Err(io::Error::other(
            "orphan sidecar refusal changed project members",
        ));
    }
    fs::remove_file(&orphan_json)?;
    unchanged(&directory, &target, &old_png, &old_json)?;

    // Image Save enters Exporting; refusal must return to the same editable selection.
    // Read the actual editor toolbar and use its native client origin.
    let state = query_capture_state(context, context.timeout)?;
    if state.more_actions_visible {
        // Escape closes the More menu before capture cancellation. Verify that
        // the same editor and selection survived before sending another input.
        inject_key(editor.handle, VK_ESCAPE)?;
        wait_for_capture_state(context, "close project More menu", |state| {
            state.session_state == "selecting"
                && state.overlay_count == 1
                && state.operation_generation == original.operation_generation
                && state.selection == original.selection
                && state.annotations == original.annotations
                && !state.more_actions_visible
        })?;
    }
    thread::sleep(context.settle_delay);
    let state = query_capture_state(context, context.timeout)?;
    let toolbar = state
        .action_toolbar_bounds
        .ok_or_else(|| io::Error::other("editor has no rendered result toolbar"))?;
    let client = client_bounds_for_window(editor.handle)?;
    // The acceptance bridge includes the opened image's physical origin.
    let toolbar = translated_rect(
        toolbar,
        client.left - frame.bounds.left,
        client.top - frame.bounds.top,
    )?;
    if state.more_actions_visible
        || state.annotation_tool_group_visible
        || !rect_contains_rect(client, toolbar)
    {
        return Err(io::Error::other(
            "image Save toolbar is not ready for input",
        ));
    }
    let save_point =
        single_row_result_action_point(toolbar, editor.dpi, WorkspaceResultAction::Save)?;
    let known = visible_common_dialogs()?;
    inject_settled_mouse_click(editor.handle, save_point, Duration::from_millis(75))?;
    let save = wait_for_save_dialog(editor.handle, controller.handle, &known, context.timeout)?;
    let choosing = context.locale.text(UiText::SaveSelectionChoosing);
    let state = query_capture_state(context, context.timeout)?;
    if state.session_state != "exporting" || state.status != choosing {
        return Err(io::Error::other("image Save action was not confirmed"));
    }
    let chosen = directory.join("target.txt");
    let edit = set_project_save_dialog_path(
        context,
        save,
        &chosen,
        &context.session_root.join("b8-image-controls.txt"),
        SaveFilenameKind::GeneratedPng,
    )?;
    evidence_step(
        context,
        report,
        save,
        "final_save_image_normalized",
        "b8-image-chooser.png",
    )?;
    submit_new_chooser_path(
        context,
        ProjectSaveDialog {
            window: save,
            edit,
            target: chosen,
        },
    )?;
    confirm_final_overwrite(
        context,
        report,
        editor,
        &target,
        None,
        false,
        "b8-image-refused.png",
    )?;
    same_editor_status(
        context,
        editor,
        &original,
        "normalized image refusal",
        |status| image_refusal_status_matches(context.locale, &frame, status),
    )?;
    unchanged(&directory, &target, &old_png, &old_json)?;
    evidence_step(
        context,
        report,
        editor,
        "final_save_image_refusal_unchanged",
        "b8-image-refusal-unchanged.png",
    )?;

    // Standalone annotation Save uses a different action and suffix normalization.
    let dialog = open_save_dialog(
        context,
        report,
        editor,
        controller,
        &directory.join("target.txt"),
        (
            WorkspaceMoreAction::SaveAnnotations,
            "final_save_annotations_normalized",
        ),
        "b8-annotations-chooser.png",
    )?;
    submit_new_chooser_path(context, dialog)?;
    confirm_final_overwrite(
        context,
        report,
        editor,
        &sidecar(&target),
        None,
        false,
        "b8-annotations-refused.png",
    )?;
    same_editor_status(
        context,
        editor,
        &original,
        "normalized annotations refusal",
        |status| status == context.locale.text(UiText::AnnotationSaveCancelled),
    )?;
    unchanged(&directory, &target, &old_png, &old_json)?;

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
        (WorkspaceMoreAction::SaveEditable, "project_locked_dialog"),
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
        (WorkspaceMoreAction::SaveEditable, "project_retry_dialog"),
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
        normalized_project_refusals_unchanged: true,
        orphan_sidecar_refusal_unchanged: true,
        normalized_image_refusal_unchanged: true,
        normalized_annotations_refusal_unchanged: true,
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
