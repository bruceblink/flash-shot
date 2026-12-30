//! Starts platform-specific background services used by the settings surface.

use super::{Context, FlashShotApp, TrayService, UserSettings};

#[cfg(windows)]
pub(super) fn start(
    production_services: bool,
    settings: &UserSettings,
    capture_shortcut_enabled: bool,
    cx: &mut Context<FlashShotApp>,
) -> (Option<TrayService>, bool) {
    use super::{AutoStartState, TrayAutoStartState, TrayLocale};
    use crate::platform::autostart::{AutoStartService, SystemAutoStart};

    if !production_services {
        return (None, false);
    }
    let tray = match TrayService::start() {
        Ok((service, events)) => {
            FlashShotApp::listen_for_tray(events, cx);
            Some(service)
        }
        Err(error) => {
            log::warn!(target: "flash_shot::tray", "tray_unavailable error={error}");
            None
        }
    };
    let auto_start = std::env::current_exe()
        .ok()
        .map(|executable| SystemAutoStart.state(&executable));
    let enabled = match auto_start.as_ref() {
        Some(Ok(AutoStartState::Enabled)) => true,
        Some(Ok(AutoStartState::Disabled | AutoStartState::ManagedByAnotherExecutable)) => false,
        Some(Err(error)) => {
            log::warn!(target: "flash_shot::autostart", "auto_start_state_read_failed error={error}");
            false
        }
        None => false,
    };
    if let Some(tray) = tray.as_ref() {
        if let Some(Ok(state)) = auto_start {
            tray.set_auto_start_state(match state {
                AutoStartState::Enabled => TrayAutoStartState::Enabled,
                AutoStartState::Disabled => TrayAutoStartState::Disabled,
                AutoStartState::ManagedByAnotherExecutable => {
                    TrayAutoStartState::ManagedByAnotherExecutable
                }
            });
        }
        tray.set_locale(match settings.locale {
            crate::i18n::Locale::English => TrayLocale::English,
            crate::i18n::Locale::SimplifiedChinese => TrayLocale::SimplifiedChinese,
        });
        tray.set_capture_cursor_enabled(settings.include_cursor);
        tray.set_capture_shortcut_enabled(capture_shortcut_enabled);
    }
    (tray, enabled)
}

/// macOS owns its status item separately, and has no Windows sign-in entry.
#[cfg(not(windows))]
pub(super) fn start(
    _production_services: bool,
    _settings: &UserSettings,
    _capture_shortcut_enabled: bool,
    _cx: &mut Context<FlashShotApp>,
) -> (Option<TrayService>, bool) {
    (None, false)
}
