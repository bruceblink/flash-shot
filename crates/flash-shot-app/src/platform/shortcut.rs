//! 全局快捷键接口。Windows 和 macOS 使用各自的原生注册机制。

#[cfg(not(target_os = "macos"))]
pub use flash_shot_infra_windows::shortcut::*;

#[cfg(target_os = "macos")]
pub use flash_shot_infra_windows::shortcut::{
    CaptureShortcut, ShortcutAction, ShortcutBinding, ShortcutEvent, ShortcutKey,
    ShortcutParseError,
};

#[cfg(target_os = "macos")]
#[path = "macos_shortcut.rs"]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::GlobalShortcutService;

/// Mac 键盘通常没有 Print Screen。已有配置保持原值，由注册结果报告不支持。
pub const CAPTURE_SHORTCUT_PRESETS: &[&str] = if cfg!(target_os = "macos") {
    &["Ctrl+Shift+S", "Ctrl+Alt+S", "Shift+F12"]
} else {
    &flash_shot_infra_windows::shortcut::CaptureShortcut::PRESETS
};

/// 仅为未设置快捷键的新配置选择当前平台的默认值。
pub fn default_capture_shortcut() -> CaptureShortcut {
    if cfg!(target_os = "macos") {
        "Ctrl+Shift+S".parse().expect("built-in shortcut is valid")
    } else {
        CaptureShortcut::default()
    }
}

/// 新配置避开已分配给全屏或前台窗口的快捷键。已保存的主快捷键由调用方保留。
pub fn default_capture_shortcut_avoiding(occupied: [Option<&str>; 2]) -> CaptureShortcut {
    if cfg!(target_os = "macos") {
        let occupied =
            occupied.map(|value| value.and_then(|value| value.parse::<CaptureShortcut>().ok()));
        for preset in CAPTURE_SHORTCUT_PRESETS {
            let shortcut =
                CaptureShortcut::parse_preset(preset).expect("built-in shortcut is valid");
            if !occupied.contains(&Some(shortcut)) {
                return shortcut;
            }
        }
    }
    default_capture_shortcut()
}

pub fn capture_shortcut_from_environment(
    occupied: [Option<&str>; 2],
) -> Result<CaptureShortcut, flash_shot_infra_windows::shortcut::ShortcutParseError> {
    match std::env::var("FLASH_SHOT_CAPTURE_HOTKEY") {
        Ok(value) if !value.trim().is_empty() => value.parse(),
        Ok(_) | Err(std::env::VarError::NotPresent) => {
            Ok(default_capture_shortcut_avoiding(occupied))
        }
        Err(std::env::VarError::NotUnicode(_)) => {
            Err(flash_shot_infra_windows::shortcut::ShortcutParseError)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CAPTURE_SHORTCUT_PRESETS, CaptureShortcut, default_capture_shortcut};

    #[cfg(target_os = "macos")]
    #[test]
    fn unsaved_capture_shortcut_avoids_both_secondary_actions() {
        let shortcut =
            super::default_capture_shortcut_avoiding([Some("Ctrl+Shift+S"), Some("Ctrl+Alt+S")]);
        assert_eq!(shortcut.to_string(), "Shift+F12");
        assert_eq!(
            super::default_capture_shortcut_avoiding([None, Some("Ctrl+Shift+S")]).to_string(),
            "Ctrl+Alt+S"
        );
    }

    #[test]
    fn platform_default_is_available_in_settings() {
        let shortcut = default_capture_shortcut().to_string();
        assert!(CAPTURE_SHORTCUT_PRESETS.contains(&shortcut.as_str()));
        for preset in CAPTURE_SHORTCUT_PRESETS {
            assert!(CaptureShortcut::parse_preset(preset).is_ok());
        }
    }
}
