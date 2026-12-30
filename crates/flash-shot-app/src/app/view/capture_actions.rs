//! 设置页截图入口的可用状态。

use crate::domain::session::CaptureSessionState;

/// 返回设置页能否发起截图。
pub(super) fn capture_actions_available(state: CaptureSessionState, preflight_ready: bool) -> bool {
    matches!(
        state,
        CaptureSessionState::Idle
            | CaptureSessionState::Failed
            | CaptureSessionState::Cancelled
            | CaptureSessionState::Completed
    ) && preflight_ready
}

/// 延时截图期间，主按钮用于取消当前请求。
pub(super) fn capture_header_available(actions_available: bool, delay_pending: bool) -> bool {
    actions_available || delay_pending
}

#[cfg(test)]
mod tests {
    use super::{capture_actions_available, capture_header_available};
    use crate::domain::session::CaptureSessionState as State;

    #[test]
    fn terminal_sessions_allow_retry_when_preflight_is_ready() {
        for state in [
            State::Idle,
            State::Failed,
            State::Cancelled,
            State::Completed,
        ] {
            assert!(capture_actions_available(state, true), "{state:?}");
            assert!(!capture_actions_available(state, false), "{state:?}");
        }
    }

    #[test]
    fn active_capture_and_editing_are_not_replaced_from_settings() {
        for state in [State::Capturing, State::Selecting, State::Exporting] {
            assert!(!capture_actions_available(state, true), "{state:?}");
        }
    }

    #[test]
    fn header_can_cancel_a_pending_delay_even_when_capture_is_unavailable() {
        assert!(capture_header_available(false, true));
        assert!(capture_header_available(true, false));
        assert!(!capture_header_available(false, false));
    }

    #[test]
    fn quick_actions_expose_their_label_and_disable_activation() {
        use gpui::{Element as _, IntoElement as _, Role, accesskit};

        for enabled in [false, true] {
            let button = super::super::quick_action_button(
                "test-capture",
                "截图",
                Default::default(),
                enabled,
                true,
                false,
                |_, _, _| {},
            )
            .into_element();
            assert_eq!(button.a11y_role(), Some(Role::Button));
            let mut node = accesskit::Node::new(Role::Button);
            button.write_a11y_info(&mut node);
            assert_eq!(node.label(), Some("截图"));
            assert_eq!(node.is_disabled(), !enabled);
            assert_eq!(node.supports_action(accesskit::Action::Click), enabled);
        }
    }
}
