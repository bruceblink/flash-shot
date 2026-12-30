//! Tracks the single settings window and the latest visibility request.

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::app) enum WindowState {
    #[default]
    Absent,
    Opening {
        show: bool,
    },
    Ready,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WindowAction {
    Open,
    Wait,
    Restore,
    None,
}

impl WindowState {
    /// Coalesces requests while the native window is being created.
    pub(super) fn request(&mut self, show: bool) -> WindowAction {
        match self {
            Self::Absent => {
                *self = Self::Opening { show };
                WindowAction::Open
            }
            Self::Opening { show: pending } => {
                *pending |= show;
                WindowAction::Wait
            }
            Self::Ready if show => WindowAction::Restore,
            Self::Ready => WindowAction::None,
        }
    }

    /// Cancels a pending show without discarding the window being prepared.
    pub(super) fn hide(&mut self) {
        if let Self::Opening { show } = self {
            *show = false;
        }
    }

    /// Returns whether the newly bound window still needs to be shown.
    pub(in crate::app) fn opened(&mut self) -> bool {
        let show = matches!(self, Self::Opening { show: true });
        *self = Self::Ready;
        show
    }

    /// Allows another request after native window creation or binding fails.
    pub(super) fn failed(&mut self) {
        *self = Self::Absent;
    }
}

#[cfg(test)]
mod tests {
    use super::{WindowAction, WindowState};

    #[test]
    fn repeated_requests_share_the_first_open() {
        let mut state = WindowState::default();
        assert_eq!(state.request(false), WindowAction::Open);
        assert_eq!(state.request(true), WindowAction::Wait);
        assert_eq!(state.request(false), WindowAction::Wait);
        assert!(state.opened());
        assert_eq!(state.request(true), WindowAction::Restore);
        assert_eq!(state.request(false), WindowAction::None);
    }

    #[test]
    fn hiding_prevents_a_late_show_and_keeps_the_bound_window() {
        let mut state = WindowState::default();
        assert_eq!(state.request(true), WindowAction::Open);
        state.hide();
        assert!(!state.opened());
        assert_eq!(state.request(true), WindowAction::Restore);
    }

    #[test]
    fn failed_creation_can_be_retried() {
        let mut state = WindowState::default();
        assert_eq!(state.request(true), WindowAction::Open);
        state.failed();
        assert_eq!(state.request(false), WindowAction::Open);
        assert!(!state.opened());
    }
}
