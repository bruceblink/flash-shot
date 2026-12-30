use super::{Locale, UiText};

#[test]
fn local_shortcuts_use_command_in_both_languages() {
    let cases = [
        (UiText::PinZoomOutTooltip, "⌘-"),
        (UiText::PinZoomInTooltip, "⌘+"),
        (UiText::PinLockTooltip, "⌘L"),
        (UiText::PinUnlockTooltip, "⌘L"),
        (UiText::PinOpacityTooltip, "⌘O"),
        (UiText::PinMouseThroughTooltip, "⌘M"),
        (UiText::PinSoloTooltip, "⌘H"),
        (UiText::PinShowAllTooltip, "⇧⌘H"),
        (UiText::PinCopyTooltip, "⌘C"),
        (UiText::PinSaveTooltip, "⌘S"),
        (UiText::OverlaySaveTooltip, "⌘S"),
    ];
    for (key, shortcut) in cases {
        for locale in [Locale::English, Locale::SimplifiedChinese] {
            let text = locale.text(key);
            assert!(text.contains(shortcut), "{text} should contain {shortcut}");
            assert!(!text.contains("Ctrl"), "{text}");
        }
    }
}

#[test]
fn mouse_through_explains_recovery_in_both_languages() {
    for key in [
        UiText::PinMouseThroughTooltip,
        UiText::PinMouseThroughNotification,
    ] {
        for (locale, settings, capture, restore) in [
            (Locale::English, "Settings", "Capture", "Restore pin input"),
            (Locale::SimplifiedChinese, "设置", "截图", "恢复 Pin 输入"),
        ] {
            let text = locale.text(key);
            for label in [settings, capture, restore] {
                assert!(text.contains(label), "{text} should contain {label}");
            }
            assert!(locale.text(UiText::Capture).contains(capture));
            assert_eq!(locale.text(UiText::RestorePinInput), restore);
        }
    }
}
