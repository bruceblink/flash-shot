//! Reads the preferred macOS UI language for a new settings profile.

use super::{Locale, UiText};
use objc2_foundation::NSLocale;

/// Returns the first preferred language, matching the Windows selection policy.
pub(super) fn preferred_language() -> Option<String> {
    NSLocale::preferredLanguages()
        .firstObject()
        .map(|language| language.to_string())
}

/// Returns macOS shortcuts for focused Pin and image editor actions.
pub(super) const fn local_shortcut_hint(locale: Locale, key: UiText) -> Option<&'static str> {
    use Locale::{English, SimplifiedChinese};
    use UiText::*;
    Some(match (key, locale) {
        (PinZoomOutTooltip, English) => "Zoom out (⌘-)",
        (PinZoomOutTooltip, SimplifiedChinese) => "缩小（⌘-）",
        (PinZoomInTooltip, English) => "Zoom in (⌘+)",
        (PinZoomInTooltip, SimplifiedChinese) => "放大（⌘+）",
        (PinLockTooltip, English) => "Lock Pin position and size (⌘L)",
        (PinLockTooltip, SimplifiedChinese) => "锁定贴图位置和大小（⌘L）",
        (PinUnlockTooltip, English) => "Unlock Pin position and size (⌘L)",
        (PinUnlockTooltip, SimplifiedChinese) => "解锁贴图位置和大小（⌘L）",
        (PinOpacityTooltip, English) => "Cycle opacity (⌘O)",
        (PinOpacityTooltip, SimplifiedChinese) => "循环调整不透明度（⌘O）",
        (PinMouseThroughTooltip, English) => {
            "Toggle mouse-through (⌘M). In Settings, open Capture and select Restore pin input."
        }
        (PinMouseThroughTooltip, SimplifiedChinese) => {
            "切换鼠标穿透（⌘M）。在设置的「截图」页选择「恢复 Pin 输入」。"
        }
        (PinMouseThroughNotification, English) => {
            "Mouse-through enabled. In Settings, open Capture and select Restore pin input."
        }
        (PinMouseThroughNotification, SimplifiedChinese) => {
            "鼠标穿透已启用。在设置的「截图」页选择「恢复 Pin 输入」。"
        }
        (PinSoloTooltip, English) => "Hide other pinned images (⌘H)",
        (PinSoloTooltip, SimplifiedChinese) => "隐藏其他贴图（⌘H）",
        (PinShowAllTooltip, English) => "Show all pinned images (⇧⌘H)",
        (PinShowAllTooltip, SimplifiedChinese) => "显示全部贴图（⇧⌘H）",
        (PinCopyTooltip, English) => "Copy image (⌘C)",
        (PinCopyTooltip, SimplifiedChinese) => "复制图片（⌘C）",
        (PinSaveTooltip, English) => "Save image (⌘S)",
        (PinSaveTooltip, SimplifiedChinese) => "保存图片（⌘S）",
        (OverlaySaveTooltip, English) => "Save selection as a PNG (⌘S)",
        (OverlaySaveTooltip, SimplifiedChinese) => "将选区保存为 PNG（⌘S）",
        _ => return None,
    })
}
