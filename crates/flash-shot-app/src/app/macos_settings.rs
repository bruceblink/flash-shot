//! Owns the macOS tray application and creates its settings window on demand.

#[path = "macos_settings/state.rs"]
mod state;
use state::WindowAction;
pub(super) use state::WindowState;

use super::FlashShotApp;
use crate::{
    history::ScreenshotHistory,
    i18n::UiText,
    performance::PerformanceRecorder,
    platform::{macos_status::MacStatusItem, settings_window::SettingsWindow},
    settings::UserSettings,
};
use gpui::{
    ActivationPolicy, App, AppContext, AsyncApp, Context, Entity, TitlebarOptions, WeakEntity,
    WindowBounds, WindowKind, WindowOptions, px, size,
};
use std::{path::PathBuf, time::Instant};

/// Keeps the service alive even when there are no windows.
struct RetainedTrayApp {
    _app: Entity<FlashShotApp>,
}

impl gpui::Global for RetainedTrayApp {}

pub(crate) fn retain_app(cx: &mut App, app: Entity<FlashShotApp>) {
    cx.set_global(RetainedTrayApp { _app: app });
}

/// Starts the tray and registers services before measuring readiness.
pub(crate) fn start_tray(
    cx: &mut App,
    started_at: Instant,
    performance: PerformanceRecorder,
    history: ScreenshotHistory,
    settings: UserSettings,
    settings_path: PathBuf,
) {
    let (status, events) = match MacStatusItem::start(settings.locale) {
        Ok(status) => status,
        Err(error) => {
            log::error!(target: "flash_shot::tray", "macos_status_start_failed error={error}");
            cx.quit();
            return;
        }
    };
    cx.set_activation_policy(ActivationPolicy::Accessory);
    let startup_performance = performance.clone();
    let app = cx.new(|cx| FlashShotApp::new(performance, history, settings, settings_path, cx));
    app.update(cx, |app, cx| app.install_mac_status(status, events, cx));
    retain_app(cx, app);
    log::info!(target: "flash_shot::lifecycle", "macos_tray_ready settings_window=deferred");
    startup_performance.record_duration("startup_to_service_ready", started_at.elapsed());
}

#[derive(Clone, Copy)]
pub(crate) enum WindowRequest {
    Show,
    /// Create the same window without displaying or activating it for isolated checks.
    #[cfg(feature = "dev-tools")]
    PrepareHidden,
}

impl WindowRequest {
    fn show(self) -> bool {
        matches!(self, Self::Show)
    }
}

/// Opens or restores the single settings window. A later hide cancels a pending show.
pub(crate) fn request_window(
    app: &mut FlashShotApp,
    request: WindowRequest,
    cx: &mut Context<FlashShotApp>,
) {
    match app.macos_settings_state.request(request.show()) {
        WindowAction::Open => open_window(cx),
        WindowAction::Restore => restore_window(app, cx),
        WindowAction::Wait | WindowAction::None => {}
    }
}

fn open_window(cx: &mut Context<FlashShotApp>) {
    let app = cx.entity();
    let close_app = app.downgrade();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(520.0), px(640.0)), cx)),
        window_min_size: Some(size(px(420.0), px(420.0))),
        titlebar: Some(TitlebarOptions {
            title: Some("Flash Shot".into()),
            ..Default::default()
        }),
        kind: WindowKind::Normal,
        show: false,
        focus: false,
        is_movable: true,
        is_resizable: true,
        ..Default::default()
    };
    log::info!(target: "flash_shot::settings", "settings_window_open_requested");
    let task = cx.open_window(options, move |window, cx| {
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(app) = close_app.upgrade() {
                app.update(cx, |app, _| app.hide_settings_window());
            }
            false
        });
        app
    });
    cx.spawn(
        async move |this: WeakEntity<FlashShotApp>, cx: &mut AsyncApp| {
            let result = task.await;
            let mut cx = cx.clone();
            match result {
                Ok(handle) => {
                    let result = handle.update(&mut cx, |app, window, cx| {
                        let Some(native) = SettingsWindow::from_window(window) else {
                            window.remove_window();
                            return Err("native window binding failed");
                        };
                        let show = app.set_settings_window_handle(native);
                        if show {
                            restore_window(app, cx);
                        }
                        cx.notify();
                        Ok(())
                    });
                    match result {
                        Ok(Ok(())) => {
                            log::info!(target: "flash_shot::settings", "settings_window_bound")
                        }
                        Ok(Err(error)) => report_open_failure(&this, &mut cx, error),
                        Err(error) => report_open_failure(&this, &mut cx, &error.to_string()),
                    }
                }
                Err(error) => report_open_failure(&this, &mut cx, &error.to_string()),
            }
        },
    )
    .detach();
}

fn report_open_failure(this: &WeakEntity<FlashShotApp>, cx: &mut AsyncApp, error: &str) {
    log::warn!(target: "flash_shot::settings", "settings_window_open_failed error={error}");
    if let Some(app) = this.upgrade() {
        app.update(cx, |app, cx| {
            app.macos_settings_state.failed();
            app.status = app
                .settings
                .locale
                .format_template(UiText::SettingsOpenFailed, &[("error", error)]);
            cx.notify();
        });
    }
}

fn restore_window(app: &mut FlashShotApp, cx: &mut Context<FlashShotApp>) {
    if let Some(handle) = app.settings_window_handle.as_ref() {
        match handle.restore() {
            Ok(()) => cx.activate(true),
            Err(error) => {
                let detail = error.to_string();
                app.status = app
                    .settings
                    .locale
                    .format_template(UiText::SettingsOpenFailed, &[("error", &detail)]);
                log::warn!(target: "flash_shot::settings", "settings_window_restore_failed error={error}");
            }
        }
    }
    cx.notify();
}

pub(super) fn cancel_show(app: &mut FlashShotApp) {
    app.macos_settings_state.hide();
}

#[cfg(feature = "dev-tools")]
pub(crate) fn window_ready(app: &FlashShotApp) -> bool {
    app.settings_window_handle.is_some()
}

#[cfg(feature = "dev-tools")]
pub(crate) fn window_observation(app: &FlashShotApp) -> Option<(gpui::WindowId, bool, bool)> {
    app.settings_window_handle
        .as_ref()
        .map(SettingsWindow::observation)
}
