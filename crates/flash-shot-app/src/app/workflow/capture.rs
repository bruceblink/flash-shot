//! Screenshot capture lifecycle and overlay-selection workflows.

use super::*;
#[path = "capture/actions.rs"]
mod actions;
#[path = "capture/lifecycle.rs"]
mod lifecycle;
#[path = "capture/selection.rs"]
mod selection;
#[path = "capture/shutdown.rs"]
mod shutdown;
#[path = "capture/state.rs"]
mod state;
#[cfg(target_os = "macos")]
use crate::i18n::{Locale, UiText};

const CAPTURE_TEARDOWN_RETRY_INTERVAL: Duration = Duration::from_millis(1);

/// 结束未找到前台窗口的截图会话，并生成可供界面显示的原因。
pub(super) fn fail_unavailable_focused_window(
    session: &mut crate::domain::session::CaptureSession,
    locale: crate::i18n::Locale,
) -> String {
    let message = locale
        .text(crate::i18n::UiText::CaptureFocusedWindowUnavailable)
        .to_owned();
    let _ = session.fail(message.clone());
    message
}

/// 将 Mac 权限错误转换为可操作的提示，其他错误保留原始诊断信息。
#[cfg(target_os = "macos")]
pub(super) fn macos_capture_failure_status(locale: Locale, error: &std::io::Error) -> String {
    if crate::platform::window_inspector::is_accessibility_permission_error(error) {
        locale
            .text(UiText::CaptureAccessibilityPermissionRequired)
            .to_owned()
    } else if error.kind() == std::io::ErrorKind::PermissionDenied {
        locale
            .text(UiText::CaptureScreenPermissionRequired)
            .to_owned()
    } else {
        let message = match error.kind() {
            std::io::ErrorKind::Unsupported => UiText::CaptureUnsupported,
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => UiText::CaptureRetry,
            _ => UiText::CaptureFailed,
        };
        localized_error_status(locale, message, error)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod failure_feedback_tests {
    use super::macos_capture_failure_status;
    use crate::i18n::Locale;
    use std::io;

    #[test]
    fn only_explicit_user_stop_counts_as_cancellation() {
        let stopped = io::Error::new(
            io::ErrorKind::Interrupted,
            flash_shot_infra_macos::CaptureStoppedByUser,
        );
        use super::lifecycle::finish_user_stop;
        use crate::domain::session::{CaptureSession, CaptureSessionState};
        let mut session = CaptureSession::default();
        session.begin().unwrap();
        for kind in [io::ErrorKind::Interrupted, io::ErrorKind::PermissionDenied] {
            assert!(!finish_user_stop(&mut session, &kind.into()));
            assert_eq!(session.state(), CaptureSessionState::Capturing);
        }
        assert!(finish_user_stop(&mut session, &stopped));
        assert_eq!(session.state(), CaptureSessionState::Idle);
        assert_eq!(session.failure(), None);
        session.begin().unwrap();
    }

    #[test]
    fn permission_denial_explains_how_to_retry_in_each_language() {
        let error = io::Error::new(io::ErrorKind::PermissionDenied, "screen capture denied");
        let english = macos_capture_failure_status(Locale::English, &error);
        let chinese = macos_capture_failure_status(Locale::SimplifiedChinese, &error);
        assert!(english.contains("Privacy & Security"));
        assert!(english.contains("Screen Recording"));
        assert!(chinese.contains("隐私与安全性"));
        assert!(chinese.contains("屏幕录制"));
    }

    #[test]
    fn accessibility_denial_explains_the_correct_permission() {
        let error = crate::platform::window_inspector::accessibility_permission_error_for_test();
        let english = macos_capture_failure_status(Locale::English, &error);
        let chinese = macos_capture_failure_status(Locale::SimplifiedChinese, &error);
        assert!(english.contains("Accessibility"));
        assert!(!english.contains("Screen Recording"));
        assert!(chinese.contains("辅助功能"));
        assert!(!chinese.contains("屏幕录制"));
    }

    #[test]
    fn unsupported_and_transient_capture_failures_are_distinct() {
        for (locale, unsupported, retry) in [
            (Locale::English, "not supported", "Try again"),
            (Locale::SimplifiedChinese, "不支持", "重试"),
        ] {
            for (kind, hint) in [
                (io::ErrorKind::Unsupported, unsupported),
                (io::ErrorKind::WouldBlock, retry),
                (io::ErrorKind::TimedOut, retry),
            ] {
                let status =
                    macos_capture_failure_status(locale, &io::Error::new(kind, "diagnostic"));
                assert!(status.contains(hint), "{status}");
                assert!(status.contains("diagnostic"));
            }
        }
    }

    #[test]
    fn other_capture_failures_keep_the_original_error() {
        let error = io::Error::other("display disconnected");
        assert_eq!(
            macos_capture_failure_status(Locale::SimplifiedChinese, &error),
            "截图失败：display disconnected"
        );
    }
}

impl FlashShotApp {
    pub(in crate::app) fn start_capture(&mut self, cx: &mut Context<Self>) {
        self.start_capture_with_options(self.capture_delay_seconds, false, cx);
    }

    pub(in crate::app) fn start_delayed_capture(
        &mut self,
        delay_seconds: u8,
        cx: &mut Context<Self>,
    ) {
        self.start_capture_with_options(delay_seconds, false, cx);
    }

    pub(in crate::app) fn start_full_screen_capture(&mut self, cx: &mut Context<Self>) {
        self.start_capture_with_options(0, true, cx);
    }

    /// Hides Flash Shot, captures the active external window, and opens it as an editable selection.
    pub(in crate::app) fn start_focused_window_capture(&mut self, cx: &mut Context<Self>) {
        if self.delayed_capture_generation.is_some() {
            return;
        }
        if !self.capture_restart_operations_idle() {
            return;
        }
        if self.capture_teardown_pending {
            self.defer_capture_until_teardown(0, false, true, cx);
            return;
        }
        if let Some(status) = capture_start_conflict_status(
            self.recording_control.is_some() || self.recording_acceptance_active,
            self.recording_start_in_flight,
            self.recording_stopping,
        ) {
            self.status = self.settings.locale.text(status).to_owned();
            cx.notify();
            return;
        }
        if !self.prepare_capture_restart(cx) {
            return;
        }
        self.start_capture_immediately(false, true, cx);
    }
}

/// Keeps screenshot capture from starting while FFmpeg owns the desktop capture pipeline.
pub(super) fn capture_start_conflict_status(
    recording_active: bool,
    recording_starting: bool,
    recording_stopping: bool,
) -> Option<crate::i18n::UiText> {
    if recording_stopping {
        Some(crate::i18n::UiText::CaptureRecordingStoppingConflict)
    } else if recording_active {
        Some(crate::i18n::UiText::CaptureRecordingActiveConflict)
    } else if recording_starting {
        Some(crate::i18n::UiText::CaptureRecordingStartingConflict)
    } else {
        None
    }
}

/// Marks lifecycle states that a new screenshot command can safely replace.
///
/// Capturing and exporting keep asynchronous work in flight, so their requests remain ignored;
/// a visible selection or terminal state can be reset before capturing the desktop again.
pub(super) const fn capture_session_can_restart(state: CaptureSessionState) -> bool {
    matches!(
        state,
        CaptureSessionState::Selecting
            | CaptureSessionState::Completed
            | CaptureSessionState::Cancelled
            | CaptureSessionState::Failed
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureTeardownRetryDecision {
    Cancel,
    Wait,
    Start,
}

/// Decides whether a deferred retry still owns the capture request and whether teardown is done.
fn capture_teardown_retry_decision(
    teardown_pending: bool,
    current_generation: u64,
    retry_generation: u64,
) -> CaptureTeardownRetryDecision {
    if current_generation != retry_generation {
        CaptureTeardownRetryDecision::Cancel
    } else if teardown_pending {
        CaptureTeardownRetryDecision::Wait
    } else {
        CaptureTeardownRetryDecision::Start
    }
}

/// Clips the native foreground-window rectangle to the captured virtual desktop.
pub(super) fn focused_window_selection(
    focused_window: Option<PhysicalRect>,
    frame_bounds: PhysicalRect,
) -> Option<PhysicalRect> {
    focused_window.and_then(|target| intersect_rect(target, frame_bounds))
}

#[cfg(test)]
mod tests {
    use super::{
        CaptureTeardownRetryDecision, capture_teardown_retry_decision,
        fail_unavailable_focused_window,
    };
    use crate::{
        domain::session::{CaptureSession, CaptureSessionState},
        i18n::{Locale, UiText},
    };

    #[test]
    fn missing_focused_window_ends_session_and_allows_retry() {
        let mut session = CaptureSession::default();
        session.begin().unwrap();
        session.frames_ready().unwrap();
        let message = fail_unavailable_focused_window(&mut session, Locale::SimplifiedChinese);
        assert_eq!(
            message,
            Locale::SimplifiedChinese.text(UiText::CaptureFocusedWindowUnavailable)
        );
        assert_eq!(session.failure(), Some(message.as_str()));
        assert_eq!(session.state(), CaptureSessionState::Failed);
        session.reset().unwrap();
        session.begin().unwrap();
        assert_eq!(session.state(), CaptureSessionState::Capturing);
    }

    #[test]
    fn teardown_retry_waits_for_quiescence_and_rejects_stale_requests() {
        assert_eq!(
            capture_teardown_retry_decision(true, 8, 8),
            CaptureTeardownRetryDecision::Wait
        );
        assert_eq!(
            capture_teardown_retry_decision(false, 8, 8),
            CaptureTeardownRetryDecision::Start
        );
        assert_eq!(
            capture_teardown_retry_decision(false, 9, 8),
            CaptureTeardownRetryDecision::Cancel
        );
    }
}
