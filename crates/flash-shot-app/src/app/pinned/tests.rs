#[cfg(test)]
mod tests {
    use super::{
        PinnedKeyboardCommand, copy_pinned_image, next_pin_opacity, next_pin_zoom_size,
        opacity_percentage, pin_feedback_timer_is_current, pin_geometry_change_allowed,
        pin_opacity_button_label, pin_zoom_target_reached, pinned_close_key,
        pinned_control_tooltip, pinned_copy_can_start, pinned_keyboard_command,
        pinned_lock_button_label, pinned_save_result_status,
    };
    use crate::i18n::Locale;
    use crate::{
        domain::geometry::PhysicalRect,
        platform::{
            capture::{CaptureFrame, PixelFormat},
            clipboard::ClipboardService,
        },
    };
    use std::{cell::RefCell, io, sync::Arc, time::Duration};

    #[test]
    fn rapid_pin_zoom_uses_the_pending_target_as_its_next_base() {
        let current = gpui::size(gpui::px(360.0), gpui::px(240.0));
        let first = next_pin_zoom_size(current, None, 1.25);
        let second = next_pin_zoom_size(current, Some(first), 1.25);

        assert_eq!(first, gpui::size(gpui::px(450.0), gpui::px(300.0)));
        assert_eq!(second, gpui::size(gpui::px(563.0), gpui::px(375.0)));
    }

    #[test]
    fn fractional_dpi_round_trip_clears_only_the_matching_zoom_target() {
        let target = gpui::size(gpui::px(563.0), gpui::px(375.0));
        let rounded = gpui::size(gpui::px(563.2), gpui::px(375.2));
        let manually_resized = gpui::size(gpui::px(564.0), gpui::px(375.2));

        assert!(pin_zoom_target_reached(rounded, target, 1.25));
        assert!(!pin_zoom_target_reached(manually_resized, target, 1.25));
    }

    #[derive(Default)]
    struct RecordingClipboard(RefCell<Option<CaptureFrame>>);

    impl ClipboardService for RecordingClipboard {
        fn copy_image(&self, frame: &CaptureFrame) -> io::Result<()> {
            self.0.replace(Some(frame.clone()));
            Ok(())
        }

        fn copy_text(&self, _text: &str) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn pinned_image_copy_keeps_the_composited_frame_intact() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 2,
                bottom: 1,
            },
            width: 2,
            height: 1,
            stride: 8,
            format: PixelFormat::Bgra8,
            pixels: Arc::from([1, 2, 3, 255, 4, 5, 6, 255]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 2,
        };
        let clipboard = RecordingClipboard::default();

        copy_pinned_image(&frame, &clipboard).unwrap();

        let copied = clipboard.0.borrow();
        let copied = copied.as_ref().unwrap();
        assert_eq!(copied.bounds, frame.bounds);
        assert_eq!(copied.pixels.as_ref(), frame.pixels.as_ref());
        assert_eq!(copied.cpu_copy_count, frame.cpu_copy_count);
    }

    #[test]
    fn pinned_copy_rejects_duplicate_clicks_while_its_worker_is_running() {
        assert!(pinned_copy_can_start(false));
        assert!(!pinned_copy_can_start(true));
    }

    #[test]
    fn escape_is_the_only_keyboard_close_command() {
        assert!(pinned_close_key("escape"));
        assert!(!pinned_close_key("enter"));
        assert!(!pinned_close_key("shift-escape"));
    }

    #[test]
    fn compact_pin_controls_explain_their_actions() {
        for control in [
            "zoom-out",
            "zoom-in",
            "lock",
            "unlock",
            "opacity",
            "mouse-through",
            "solo",
            "show-all",
            "copy",
            "save",
            "close",
        ] {
            assert!(!pinned_control_tooltip(Locale::English, control).is_empty());
        }
        assert!(pinned_control_tooltip(Locale::English, "close").contains("Escape"));
        let lock_shortcut = if cfg!(target_os = "macos") { "⌘L" } else { "Ctrl+L" };
        assert!(pinned_control_tooltip(Locale::English, "lock").contains(lock_shortcut));
        assert_eq!(
            pinned_control_tooltip(Locale::SimplifiedChinese, "copy"),
            if cfg!(target_os = "macos") {
                "复制图片（⌘C）"
            } else {
                "复制图片（Ctrl+C）"
            }
        );
    }

    #[test]
    fn focused_pin_shortcuts_keep_copy_and_window_controls_local() {
        let control = gpui::Modifiers {
            control: !cfg!(target_os = "macos"),
            platform: cfg!(target_os = "macos"),
            ..Default::default()
        };
        let key = |key: &str, modifiers| gpui::Keystroke {
            key: key.into(),
            modifiers,
            key_char: None,
        };
        assert_eq!(
            pinned_keyboard_command(&key("escape", Default::default())),
            Some(PinnedKeyboardCommand::Close)
        );
        assert_eq!(
            pinned_keyboard_command(&key("c", control)),
            Some(PinnedKeyboardCommand::Copy)
        );
        assert_eq!(
            pinned_keyboard_command(&key("-", control)),
            Some(PinnedKeyboardCommand::ZoomOut)
        );
        assert_eq!(
            pinned_keyboard_command(&key("s", control)),
            Some(PinnedKeyboardCommand::Save)
        );
        assert_eq!(
            pinned_keyboard_command(&key("l", control)),
            Some(PinnedKeyboardCommand::ToggleLock)
        );
        assert_eq!(
            pinned_keyboard_command(&key("=", control)),
            Some(PinnedKeyboardCommand::ZoomIn)
        );
        assert_eq!(
            pinned_keyboard_command(&key("o", control)),
            Some(PinnedKeyboardCommand::CycleOpacity)
        );
        assert_eq!(
            pinned_keyboard_command(&key("m", control)),
            Some(PinnedKeyboardCommand::ToggleMouseThrough)
        );
        assert_eq!(
            pinned_keyboard_command(&key("h", control)),
            Some(PinnedKeyboardCommand::HideOthers)
        );
        assert_eq!(
            pinned_keyboard_command(&key(
                "h",
                gpui::Modifiers {
                    shift: true,
                    ..control
                },
            )),
            Some(PinnedKeyboardCommand::ShowAll)
        );
        assert_eq!(pinned_keyboard_command(&key("c", Default::default())), None);
        assert_eq!(
            pinned_keyboard_command(&key(
                "c",
                gpui::Modifiers {
                    control: true,
                    platform: true,
                    ..Default::default()
                },
            )),
            None
        );
    }

    #[test]
    fn opacity_control_cycles_through_reference_friendly_levels() {
        assert_eq!(next_pin_opacity(255), 191);
        assert_eq!(next_pin_opacity(191), 128);
        assert_eq!(next_pin_opacity(128), 64);
        assert_eq!(next_pin_opacity(64), 255);
        assert_eq!(next_pin_opacity(99), 255);
        assert_eq!(opacity_percentage(191), 75);
    }

    #[test]
    fn opacity_button_label_uses_the_active_catalog_for_its_dynamic_value() {
        assert_eq!(pin_opacity_button_label(Locale::English, 191), "75%");
        assert_eq!(
            pin_opacity_button_label(Locale::SimplifiedChinese, 191),
            "75%"
        );
    }

    #[test]
    fn pin_geometry_changes_are_rejected_only_while_locked() {
        assert!(pin_geometry_change_allowed(false));
        assert!(!pin_geometry_change_allowed(true));
        assert_eq!(pinned_lock_button_label(Locale::English, false), "Lock");
        assert_eq!(pinned_lock_button_label(Locale::English, true), "Unlock");
        assert_eq!(
            pinned_lock_button_label(Locale::SimplifiedChinese, false),
            "锁定"
        );
        assert_eq!(
            pinned_lock_button_label(Locale::SimplifiedChinese, true),
            "解锁"
        );
    }

    #[test]
    fn pinned_save_result_status_distinguishes_success_and_failure() {
        assert_eq!(
            pinned_save_result_status(Locale::English, true),
            "Saved image"
        );
        assert_eq!(
            pinned_save_result_status(Locale::SimplifiedChinese, false),
            "无法保存图片"
        );
    }

    #[test]
    fn current_pin_feedback_timer_does_not_hide_newer_feedback() {
        assert!(pin_feedback_timer_is_current(4, 4));
        assert!(!pin_feedback_timer_is_current(5, 4));
    }
}
