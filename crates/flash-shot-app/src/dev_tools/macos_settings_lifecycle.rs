//! macOS 隐藏设置窗口的离屏生命周期核验。
//!
//! 仅使用隔离目录。此工具不显示或激活窗口，也不读取屏幕或剪贴板。

use crate::{
    app::{
        FlashShotApp,
        macos_settings::{
            WindowRequest, request_window, retain_app, window_observation, window_ready,
        },
        request_application_quit,
    },
    history::ScreenshotHistory,
    performance::PerformanceRecorder,
    settings::UserSettings,
};
use gpui::{AppContext, AsyncApp, WeakEntity};
use std::{
    env, fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const PROFILE_ENV: &str = "FLASH_SHOT_PROFILE_DIR";
const TOOL_NAME: &str = "macos-settings-lifecycle";
const WINDOW_TIMEOUT: Duration = Duration::from_secs(4);
const PROCESS_TIMEOUT: Duration = Duration::from_secs(15);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// 只接受明确指定且尚不存在的隔离目录。
fn profile_path(value: Option<PathBuf>, selected: bool) -> io::Result<PathBuf> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid isolated profile");
    let path = value.filter(|_| selected).ok_or_else(invalid)?;
    if !path.is_absolute() || !path.parent().is_some_and(Path::is_dir) {
        return Err(invalid());
    }
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path),
        _ => Err(invalid()),
    }
}

/// 仅在开发工具明确选中时创建隔离目录并启动无显示核验。
pub(super) fn entrypoint() {
    if let Err(error) = run() {
        eprintln!("macOS settings lifecycle check failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let root = profile_path(
        env::var_os(PROFILE_ENV).map(PathBuf::from),
        env::var(crate::dev_tools::DEV_TOOL_ENV).as_deref() == Ok(TOOL_NAME),
    )?;
    fs::create_dir(&root)?;
    fs::create_dir(root.join("config"))?;
    let performance = PerformanceRecorder::new(root.join("data/metrics"))?;
    let history = ScreenshotHistory::open(root.join("history"))?;
    let mut settings = UserSettings::default();
    settings.capture_shortcut_enabled = false;
    let verified = Arc::new(AtomicBool::new(false));
    let (done, watchdog) = mpsc::channel();
    thread::spawn(move || {
        if matches!(
            watchdog.recv_timeout(PROCESS_TIMEOUT),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            eprintln!("macOS settings lifecycle check timed out");
            std::process::exit(2);
        }
    });
    let completed = verified.clone();
    let settings_path = root.join("config/settings.json");
    let report_path = root.join("settings-lifecycle-result.json");
    crate::run_native_application(true, move |cx| {
        let app = cx.new(|cx| {
            FlashShotApp::new_for_acceptance(performance, history, settings, settings_path, cx)
        });
        let weak = app.downgrade();
        retain_app(cx, app);
        cx.spawn(async move |cx| {
            let outcome = exercise(weak, cx).await;
            // AppKit may terminate the process without returning from the native
            // run loop. Persist and flush the evidence before requesting quit.
            if write_report(&report_path, outcome).is_err() {
                eprintln!("could not write macOS settings lifecycle result");
                std::process::exit(1);
            }
            if outcome.is_err() {
                std::process::exit(1);
            }
            completed.store(true, Ordering::Release);
            cx.update(request_application_quit);
        })
        .detach();
    })
    .map_err(|_| io::Error::other("application initialization failed"))?;
    let _ = done.send(());
    if verified.load(Ordering::Acquire) {
        Ok(())
    } else {
        Err(io::Error::other("application quit before verification"))
    }
}

/// 在请求原生退出前保存结果，供外部进程同时核对报告和退出码。
fn write_report(path: &Path, outcome: Result<(), &'static str>) -> io::Result<()> {
    let report = serde_json::json!({
        "passed": outcome.is_ok(),
        "failure": outcome.err(),
        "screen_access": false,
        "window_display_requested": false,
    });
    let encoded = serde_json::to_vec_pretty(&report).map_err(io::Error::other)?;
    fs::write(path, &encoded)?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{}", String::from_utf8_lossy(&encoded))?;
    stdout.flush()
}

/// 验证无窗口驻留、并发请求去重和已绑定窗口复用。
async fn exercise(app: WeakEntity<FlashShotApp>, cx: &mut AsyncApp) -> Result<(), &'static str> {
    cx.background_executor().timer(POLL_INTERVAL).await;
    if app.upgrade().is_none() {
        return Err("application_released");
    }
    if !cx.update(|cx| cx.windows().is_empty()) {
        return Err("unexpected_initial_window");
    }
    request_hidden(&app, cx)?;
    let deadline = Instant::now() + WINDOW_TIMEOUT;
    let id = loop {
        if let Some((id, visible, key)) = observe(&app, cx)? {
            if visible || key || cx.update(|cx| cx.windows().len()) != 1 {
                return Err("unexpected_window_state");
            }
            break id;
        }
        if Instant::now() >= deadline {
            return Err("window_binding_timeout");
        }
        cx.background_executor().timer(POLL_INTERVAL).await;
    };
    request_hidden(&app, cx)?;
    cx.background_executor().timer(POLL_INTERVAL).await;
    let Some((reused, visible, key)) = observe(&app, cx)? else {
        return Err("window_binding_lost");
    };
    if id != reused || visible || key || cx.update(|cx| cx.windows().len()) != 1 {
        return Err("window_not_reused_hidden");
    }
    Ok(())
}

fn request_hidden(app: &WeakEntity<FlashShotApp>, cx: &mut AsyncApp) -> Result<(), &'static str> {
    app.update(cx, |app, cx| {
        request_window(app, WindowRequest::PrepareHidden, cx);
        request_window(app, WindowRequest::PrepareHidden, cx);
    })
    .map_err(|_| "application_released")
}

fn observe(
    app: &WeakEntity<FlashShotApp>,
    cx: &mut AsyncApp,
) -> Result<Option<(gpui::WindowId, bool, bool)>, &'static str> {
    app.update(cx, |app, _| {
        if window_ready(app) {
            window_observation(app)
        } else {
            None
        }
    })
    .map_err(|_| "application_released")
}

#[cfg(test)]
mod tests {
    use super::profile_path;
    use std::path::PathBuf;

    #[test]
    fn requires_explicit_selection_and_absolute_new_path() {
        assert!(profile_path(None, true).is_err());
        assert!(profile_path(Some(PathBuf::from("relative")), true).is_err());
        assert!(profile_path(Some(std::env::temp_dir()), false).is_err());
        assert!(profile_path(Some(std::env::temp_dir()), true).is_err());
    }
}
