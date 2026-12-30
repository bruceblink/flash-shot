//! Lightweight always-on-top windows for keeping a captured selection visible.

use std::{sync::Arc, time::Duration};

use gpui::{
    AsyncApp, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Keystroke, Pixels, Render,
    SharedString, Size, WeakEntity, Window, WindowControlArea, div, img, prelude::*, px, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::FlashShotApp;
use super::overlay_toolbar::{
    WorkspaceButtonConfig, WorkspaceButtonTone, workspace_surface, workspace_text_button,
};
use crate::{
    i18n::{Locale, UiText},
    platform::{capture::CaptureFrame, clipboard::ClipboardService},
    theme::ThemeMetrics,
};

const PIN_OPACITY_STEPS: [u8; 4] = [255, 191, 128, 64];
const PIN_FEEDBACK_VISIBLE_FOR: Duration = Duration::from_secs(3);
const PIN_TOP_CONTROLS_HEIGHT: f32 = ThemeMetrics::PIN_TOP_CONTROLS_HEIGHT;

/// Describes each compact pin control without requiring the image window to stay large.
fn pinned_control_tooltip(locale: Locale, control: &str) -> &'static str {
    match control {
        "zoom-out" => locale.text(UiText::PinZoomOutTooltip),
        "zoom-in" => locale.text(UiText::PinZoomInTooltip),
        "lock" => locale.text(UiText::PinLockTooltip),
        "unlock" => locale.text(UiText::PinUnlockTooltip),
        "opacity" => locale.text(UiText::PinOpacityTooltip),
        "mouse-through" => locale.text(UiText::PinMouseThroughTooltip),
        "solo" => locale.text(UiText::PinSoloTooltip),
        "show-all" => locale.text(UiText::PinShowAllTooltip),
        "copy" => locale.text(UiText::PinCopyTooltip),
        "save" => locale.text(UiText::PinSaveTooltip),
        "close" => locale.text(UiText::PinCloseTooltip),
        _ => "",
    }
}

pub(super) struct PinnedImage {
    image: Arc<gpui::RenderImage>,
    frame: CaptureFrame,
    app: Entity<FlashShotApp>,
    colors: crate::theme::ThemeColors,
    theme_mode: crate::theme::ThemeMode,
    locale: Locale,
    focus_handle: FocusHandle,
    topmost_requested: bool,
    locked: bool,
    opacity: u8,
    mouse_through: bool,
    status: &'static str,
    feedback_visible: bool,
    feedback_generation: u64,
    copy_in_flight: bool,
    pending_zoom_size: Option<Size<Pixels>>,
}

#[path = "pinned/controls.rs"]
mod controls;
use controls::copy_pinned_image;
#[path = "pinned/render.rs"]
mod render;

impl PinnedImage {
    /// Creates a Pin with an immutable image snapshot and the locale active when its window opens.
    pub(super) fn new(
        image: Arc<gpui::RenderImage>,
        frame: CaptureFrame,
        app: Entity<FlashShotApp>,
        colors: crate::theme::ThemeColors,
        theme_mode: crate::theme::ThemeMode,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            image,
            frame,
            app,
            colors,
            theme_mode,
            locale,
            focus_handle: cx.focus_handle(),
            topmost_requested: false,
            locked: false,
            opacity: 255,
            mouse_through: false,
            status: locale.text(UiText::PinCapture),
            feedback_visible: false,
            feedback_generation: 0,
            copy_in_flight: false,
            pending_zoom_size: None,
        }
    }

    pub(super) fn copy_image(&mut self, cx: &mut Context<Self>) {
        if !pinned_copy_can_start(self.copy_in_flight) {
            self.show_operation_feedback(self.locale.text(UiText::PinCopyingImage), cx);
            return;
        }
        let Some((write_id, clipboard)) = self.app.update(cx, |app, cx| {
            app.try_begin_clipboard_write(UiText::ClipboardActionPinnedImage, cx)
                .map(|write_id| (write_id, app.image_clipboard.clone()))
        }) else {
            self.show_operation_feedback(self.locale.text(UiText::PinWaitingClipboard), cx);
            return;
        };

        // Keep native clipboard encoding and retries off GPUI's event thread. The shared lease
        // prevents another screen surface from replacing the system clipboard while this Pin runs.
        self.copy_in_flight = true;
        self.show_operation_feedback(self.locale.text(UiText::PinCopyingImage), cx);
        let frame = self.frame.clone();
        let app = self.app.clone();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                let result = cx
                    .background_executor()
                    .spawn(async move { copy_pinned_image(&frame, clipboard.as_ref()) })
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| this.finish_copy_status(result, cx));
                }
                // A Pin may close before its worker returns. The app-level lease must still be
                // released so a later screenshot, history, or Pin copy cannot remain blocked.
                app.update(&mut cx, |app, _| {
                    app.finish_clipboard_write(write_id);
                });
            }
        })
        .detach();
    }

    /// Applies a completed background copy only to this Pin's small feedback state.
    fn finish_copy_status(&mut self, result: std::io::Result<()>, cx: &mut Context<Self>) {
        self.copy_in_flight = false;
        let feedback = match result {
            Ok(()) => self.locale.text(UiText::PinCopiedImage),
            Err(error) => {
                log::warn!(target: "flash_shot::pinned", "pinned_window_copy_failed error={error}");
                self.locale.text(UiText::PinCopyFailed)
            }
        };
        self.show_operation_feedback(feedback, cx);
    }

    /// Delegates the file write to the capture service so history ownership stays centralized.
    pub(super) fn save_image(&mut self, cx: &mut Context<Self>) {
        let frame = self.frame.clone();
        let pin = cx.entity().downgrade();
        let accepted = self
            .app
            .update(cx, |app, cx| app.quick_save_pinned_frame(frame, pin, cx));
        let feedback = if accepted {
            self.locale.text(UiText::PinSavingImage)
        } else {
            self.locale.text(UiText::PinSaveBusy)
        };
        self.show_operation_feedback(feedback, cx);
    }

    /// Keeps controls visible while a no-input acceptance runner exercises native Pin actions.
    #[cfg(windows)]
    pub(super) fn show_controls_for_acceptance(&mut self, cx: &mut Context<Self>) {
        self.show_operation_feedback(self.locale.text(UiText::PinCapture), cx);
    }

    /// Applies the app-level language and color palette to an existing Pin window.
    ///
    /// Pins normally snapshot these values when they open, but Settings can change them while a
    /// Pin remains visible. Clearing transient feedback avoids leaving an old-language message
    /// on screen; the immutable source frame and all window state stay unchanged.
    pub(super) fn update_appearance(
        &mut self,
        colors: crate::theme::ThemeColors,
        theme_mode: crate::theme::ThemeMode,
        locale: Locale,
        cx: &mut Context<Self>,
    ) {
        self.colors = colors;
        self.theme_mode = theme_mode;
        self.locale = locale;
        self.status = locale.text(UiText::PinCapture);
        self.feedback_visible = false;
        cx.notify();
    }

    /// Returns the active Pin language and theme labels for the isolated lifecycle report.
    #[cfg(windows)]
    pub(super) fn appearance_for_acceptance(&self) -> (&'static str, &'static str) {
        let theme = match self.theme_mode {
            crate::theme::ThemeMode::Dark => "dark",
            crate::theme::ThemeMode::Light => "light",
        };
        let locale = match self.locale {
            Locale::English => "en",
            Locale::SimplifiedChinese => "zh-CN",
        };
        (locale, theme)
    }

    /// Returns the human-readable labels used by the settings input acceptance state bridge.
    #[cfg(windows)]
    pub(super) fn appearance_labels_for_acceptance(
        &self,
    ) -> (&'static str, &'static str, u32, u32, bool) {
        (
            self.locale.label(),
            self.theme_mode.label(),
            self.frame.width,
            self.frame.height,
            self.locked,
        )
    }

    /// Exposes only task completion to the no-input Pin lifecycle probe.
    #[cfg(windows)]
    pub(super) const fn copy_in_flight_for_acceptance(&self) -> bool {
        self.copy_in_flight
    }

    /// Returns the uncapped source dimensions while the native acceptance runner owns this Pin.
    pub(super) const fn source_bounds_for_acceptance(
        &self,
    ) -> crate::domain::geometry::PhysicalRect {
        self.frame.bounds
    }

    /// Clones the immutable Pin source so acceptance can compare content without screen scraping.
    pub(super) fn frame_for_acceptance(&self) -> crate::platform::capture::CaptureFrame {
        self.frame.clone()
    }

    /// Applies the async save result to the originating pin while ignoring a closed window.
    pub(super) fn finish_save_status(&mut self, saved: bool, cx: &mut Context<Self>) {
        self.show_operation_feedback(pinned_save_result_status(self.locale, saved), cx);
    }

    /// Keeps a completed action visible long enough for keyboard and pointer users to read it.
    fn show_operation_feedback(&mut self, status: &'static str, cx: &mut Context<Self>) {
        self.status = status;
        self.feedback_visible = true;
        self.feedback_generation = self.feedback_generation.wrapping_add(1);
        let generation = self.feedback_generation;
        cx.notify();
        cx.spawn(move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let mut cx = cx.clone();
            async move {
                cx.background_executor()
                    .timer(PIN_FEEDBACK_VISIBLE_FOR)
                    .await;
                if let Some(this) = this.upgrade() {
                    this.update(&mut cx, |this, cx| {
                        if pin_feedback_timer_is_current(this.feedback_generation, generation) {
                            this.feedback_visible = false;
                            cx.notify();
                        }
                    });
                }
            }
        })
        .detach();
    }
}

/// Allows only one background clipboard write for an individual Pin window at a time.
const fn pinned_copy_can_start(copy_in_flight: bool) -> bool {
    !copy_in_flight
}

impl Focusable for PinnedImage {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Returns the native handle only for the focused pin's visibility commands.
#[cfg(windows)]
pub(super) fn native_window_handle(window: &Window) -> Option<isize> {
    HasWindowHandle::window_handle(window)
        .ok()
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        })
}

/// Builds one consistent pin control with readable state, focus, hover, and tooltip feedback.
#[derive(Clone, Copy)]
enum PinnedButtonTone {
    Neutral,
    Selected,
    Primary,
    Destructive,
}

/// Maps the Pin-specific state vocabulary onto the shared workspace button visuals.
fn pinned_tool_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    control: &'static str,
    colors: crate::theme::ThemeColors,
    locale: Locale,
    tone: PinnedButtonTone,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let label = label.into();
    let (tone, active) = match tone {
        PinnedButtonTone::Neutral => (WorkspaceButtonTone::Neutral, false),
        PinnedButtonTone::Selected => (WorkspaceButtonTone::Neutral, true),
        PinnedButtonTone::Primary => (WorkspaceButtonTone::Primary, false),
        PinnedButtonTone::Destructive => (WorkspaceButtonTone::Destructive, false),
    };
    workspace_text_button(
        id,
        label,
        WorkspaceButtonConfig::text(
            None,
            ThemeMetrics::PIN_CONTROL_HEIGHT,
            colors,
            tone,
            active,
            true,
            Some(pinned_control_tooltip(locale, control)),
        ),
        on_click,
    )
}

/// Keeps the local Escape shortcut separate from text or capture shortcuts.
fn pinned_close_key(key: &str) -> bool {
    key == "escape"
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PinnedKeyboardCommand {
    Close,
    Copy,
    Save,
    ToggleLock,
    ZoomOut,
    ZoomIn,
    CycleOpacity,
    ToggleMouseThrough,
    HideOthers,
    ShowAll,
}

/// Maps focused-window keys to local pin actions without changing global shortcuts.
fn pinned_keyboard_command(keystroke: &Keystroke) -> Option<PinnedKeyboardCommand> {
    let modifiers = keystroke.modifiers;
    if pinned_close_key(&keystroke.key) && !modifiers.shift {
        return Some(PinnedKeyboardCommand::Close);
    }
    if crate::app::native_secondary_modifier(&modifiers)
        && !(modifiers.control && modifiers.platform)
        && !modifiers.alt
        && !modifiers.function
    {
        return match keystroke.key.as_str() {
            "c" => Some(PinnedKeyboardCommand::Copy),
            "s" => Some(PinnedKeyboardCommand::Save),
            "l" => Some(PinnedKeyboardCommand::ToggleLock),
            "-" => Some(PinnedKeyboardCommand::ZoomOut),
            "=" | "+" => Some(PinnedKeyboardCommand::ZoomIn),
            "o" => Some(PinnedKeyboardCommand::CycleOpacity),
            "m" => Some(PinnedKeyboardCommand::ToggleMouseThrough),
            "h" if modifiers.shift => Some(PinnedKeyboardCommand::ShowAll),
            "h" => Some(PinnedKeyboardCommand::HideOthers),
            _ => None,
        };
    }
    None
}

fn next_pin_opacity(current: u8) -> u8 {
    PIN_OPACITY_STEPS
        .iter()
        .position(|opacity| *opacity == current)
        .and_then(|index| PIN_OPACITY_STEPS.get(index + 1))
        .copied()
        .unwrap_or(PIN_OPACITY_STEPS[0])
}

/// Uses an already queued size as the base so rapid zoom commands accumulate predictably.
fn next_pin_zoom_size(
    current: Size<Pixels>,
    pending: Option<Size<Pixels>>,
    scale: f32,
) -> Size<Pixels> {
    let base = pending.unwrap_or(current);
    let (width, height) = crate::platform::window_visibility::scaled_pin_size(
        f32::from(base.width),
        f32::from(base.height),
        scale,
    );
    size(px(width), px(height))
}

/// Treats sizes as equal when both resolve to the same device pixels at the window's DPI.
fn pin_zoom_target_reached(actual: Size<Pixels>, target: Size<Pixels>, scale_factor: f32) -> bool {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let device_extent = |extent: Pixels| (f32::from(extent) * scale).round();
    device_extent(actual.width) == device_extent(target.width)
        && device_extent(actual.height) == device_extent(target.height)
}

/// Prevents every Pin size or position action while its geometry lock is active.
const fn pin_geometry_change_allowed(locked: bool) -> bool {
    !locked
}

/// Uses the active catalog for the visible Pin lock action.
fn pinned_lock_button_label(locale: Locale, locked: bool) -> &'static str {
    locale.text(if locked {
        UiText::PinUnlock
    } else {
        UiText::PinLock
    })
}

fn opacity_percentage(opacity: u8) -> u8 {
    ((u16::from(opacity) * 100 + 127) / 255) as u8
}

/// Formats the compact opacity value through the active catalog while preserving the control size.
fn pin_opacity_button_label(locale: Locale, opacity: u8) -> String {
    let percent = opacity_percentage(opacity).to_string();
    locale.format_template(UiText::PinOpacityValue, &[("percent", &percent)])
}

/// Converts a bounded opacity level into a localized feedback label for the active Pin.
fn pin_opacity_label(locale: Locale, opacity: u8) -> &'static str {
    match opacity {
        255 => locale.text(UiText::PinOpacity100),
        191 => locale.text(UiText::PinOpacity75),
        128 => locale.text(UiText::PinOpacity50),
        _ => locale.text(UiText::PinOpacity25),
    }
}

/// Keeps the Pin toolbar's completion text short enough to remain visible beside its controls.
fn pinned_save_result_status(locale: Locale, saved: bool) -> &'static str {
    if saved {
        locale.text(UiText::PinSavedImage)
    } else {
        locale.text(UiText::PinSaveFailed)
    }
}

/// Rejects a stale delay so an older action cannot hide newer feedback early.
fn pin_feedback_timer_is_current(current_generation: u64, timer_generation: u64) -> bool {
    current_generation == timer_generation
}

#[cfg(test)]
include!("pinned/tests.rs");
