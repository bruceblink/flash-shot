//! 贴图窗口的界面和键盘操作。

use super::*;

impl Render for PinnedImage {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        if self.pending_zoom_size.is_some_and(|target| {
            pin_zoom_target_reached(window.bounds().size, target, window.scale_factor())
        }) {
            self.pending_zoom_size = None;
        }
        let colors = self.colors;
        let locale = self.locale;
        let locked = self.locked;
        if !self.topmost_requested
            && let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            self.topmost_requested = true;
            let hwnd = handle.hwnd.get();
            // Rendering runs from GPUI's native window dispatch. Defer the Win32
            // z-order change so it cannot synchronously re-enter that dispatch.
            cx.defer(move |_| {
                if let Err(error) = crate::platform::window_visibility::make_topmost(hwnd) {
                    log::warn!(target: "flash_shot::pinned", "pinned_window_topmost_failed error={error}");
                }
            });
        }
        let toolbar = workspace_surface(colors, true)
            .id("pinned-toolbar")
            .absolute()
            .top(px(ThemeMetrics::PIN_TOOLBAR_PADDING))
            .left(px(ThemeMetrics::PIN_TOOLBAR_PADDING))
            // Keep the hover toolbar clear of the persistent close button at the top right.
            .right(px(ThemeMetrics::PIN_TOOLBAR_CLOSE_INSET))
            .p(px(ThemeMetrics::PIN_TOOLBAR_PADDING))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(ThemeMetrics::PIN_TOOLBAR_GAP))
            .when(!self.feedback_visible && !self.copy_in_flight, |toolbar| {
                toolbar
                    .invisible()
                    .group_hover("pinned-window", |toolbar| toolbar.visible())
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(ThemeMetrics::PIN_CONTROL_GAP))
                    .child(
                        div()
                            .h(px(ThemeMetrics::PIN_CONTROL_HEIGHT))
                            .px(px(ThemeMetrics::PIN_TOOLBAR_GAP))
                            .flex()
                            .items_center()
                            .rounded_md()
                            .bg(colors.toolbar_surface)
                            .text_xs()
                            .text_color(colors.muted)
                            .child(self.status),
                    )
                    .child(pinned_tool_button(
                        "pinned-lock",
                        pinned_lock_button_label(locale, locked),
                        if locked { "unlock" } else { "lock" },
                        colors,
                        locale,
                        if locked {
                            PinnedButtonTone::Selected
                        } else {
                            PinnedButtonTone::Neutral
                        },
                        cx.listener(|this, _, _, cx| this.toggle_lock_mode(cx)),
                    ))
                    .child(pinned_tool_button(
                        "pinned-save",
                        locale.text(UiText::PinSave),
                        "save",
                        colors,
                        locale,
                        PinnedButtonTone::Neutral,
                        cx.listener(|this, _, _, cx| this.save_image(cx)),
                    ))
                    .child(pinned_tool_button(
                        "pinned-zoom-out",
                        "-",
                        "zoom-out",
                        colors,
                        locale,
                        PinnedButtonTone::Neutral,
                        cx.listener(|this, _, window, cx| this.zoom(0.8, window, cx)),
                    ))
                    .child(pinned_tool_button(
                        "pinned-zoom-in",
                        "+",
                        "zoom-in",
                        colors,
                        locale,
                        PinnedButtonTone::Neutral,
                        cx.listener(|this, _, window, cx| this.zoom(1.25, window, cx)),
                    ))
                    .child(pinned_tool_button(
                        "pinned-opacity",
                        pin_opacity_button_label(locale, self.opacity),
                        "opacity",
                        colors,
                        locale,
                        PinnedButtonTone::Neutral,
                        cx.listener(|this, _, window, cx| this.cycle_opacity(window, cx)),
                    ))
                    .child(pinned_tool_button(
                        "pinned-mouse-through",
                        locale.text(UiText::PinMouseThrough),
                        "mouse-through",
                        colors,
                        locale,
                        if self.mouse_through {
                            PinnedButtonTone::Selected
                        } else {
                            PinnedButtonTone::Neutral
                        },
                        cx.listener(|this, _, window, cx| this.toggle_mouse_through(window, cx)),
                    ))
                    .child(pinned_tool_button(
                        "pinned-solo",
                        locale.text(UiText::PinSolo),
                        "solo",
                        colors,
                        locale,
                        PinnedButtonTone::Neutral,
                        cx.listener(|this, _, window, cx| {
                            this.hide_other_pinned_images(window, cx)
                        }),
                    ))
                    .child(pinned_tool_button(
                        "pinned-show-all",
                        locale.text(UiText::PinShowAll),
                        "show-all",
                        colors,
                        locale,
                        PinnedButtonTone::Neutral,
                        cx.listener(|this, _, window, cx| this.show_all_pinned_images(window, cx)),
                    ))
                    .child(pinned_tool_button(
                        "pinned-copy",
                        locale.text(UiText::PinCopy),
                        "copy",
                        colors,
                        locale,
                        PinnedButtonTone::Primary,
                        cx.listener(|this, _, _, cx| this.copy_image(cx)),
                    )),
            );
        // A Pin has no native title bar, so closing it must never depend on discovering the
        // hover-only toolbar. This compact control remains reachable whenever input is enabled.
        let close_button = div()
            .absolute()
            .top(px(ThemeMetrics::PIN_TOOLBAR_PADDING))
            .right(px(ThemeMetrics::PIN_TOOLBAR_PADDING))
            .child(
                pinned_tool_button(
                    "pinned-close",
                    "X",
                    "close",
                    colors,
                    locale,
                    PinnedButtonTone::Destructive,
                    cx.listener(|this, _, window, cx| this.close(window, cx)),
                )
                .w(px(ThemeMetrics::PIN_CLOSE_SIZE))
                .px_0()
                // Expose the client control as native close chrome so borderless Windows delivers
                // the same close gesture instead of treating it as an unhandled title-bar click.
                .window_control_area(WindowControlArea::Close),
            );
        let image = div()
            .id("pinned-image")
            .size_full()
            .bg(colors.background)
            .child(img(self.image.clone()).size_full());
        // The top controls are client widgets, not title-bar chrome. Restricting native dragging
        // below them keeps their clicks reachable while leaving most of the image draggable.
        let drag_region = div()
            .id("pinned-drag-region")
            .absolute()
            .top(px(PIN_TOP_CONTROLS_HEIGHT))
            .right(px(0.0))
            .bottom(px(0.0))
            .left(px(0.0))
            .when(!locked, |region| {
                #[cfg(target_os = "macos")]
                {
                    region.on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                        window.start_window_move();
                    })
                }
                #[cfg(not(target_os = "macos"))]
                {
                    region.window_control_area(WindowControlArea::Drag)
                }
            });

        div()
            .size_full()
            .relative()
            .group("pinned-window")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match pinned_keyboard_command(&event.keystroke) {
                    Some(PinnedKeyboardCommand::Close) => this.close(window, cx),
                    Some(PinnedKeyboardCommand::Copy) => this.copy_image(cx),
                    Some(PinnedKeyboardCommand::Save) => this.save_image(cx),
                    Some(PinnedKeyboardCommand::ToggleLock) => this.toggle_lock_mode(cx),
                    Some(PinnedKeyboardCommand::ZoomOut) => this.zoom(0.8, window, cx),
                    Some(PinnedKeyboardCommand::ZoomIn) => this.zoom(1.25, window, cx),
                    Some(PinnedKeyboardCommand::CycleOpacity) => this.cycle_opacity(window, cx),
                    Some(PinnedKeyboardCommand::ToggleMouseThrough) => {
                        this.toggle_mouse_through(window, cx)
                    }
                    Some(PinnedKeyboardCommand::HideOthers) => {
                        this.hide_other_pinned_images(window, cx)
                    }
                    Some(PinnedKeyboardCommand::ShowAll) => this.show_all_pinned_images(window, cx),
                    None => {}
                }
            }))
            .bg(colors.background)
            .border_1()
            .border_color(if locked {
                colors.toolbar_focus
            } else {
                colors.border
            })
            .child(image)
            .child(drag_region)
            .child(toolbar)
            .child(close_button)
    }
}
