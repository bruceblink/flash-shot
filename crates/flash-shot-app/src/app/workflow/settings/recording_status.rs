//! Keeps startup feedback when the recording workflow is idle.

use crate::RecordingUiAcceptanceState;

/// An idle recording state leaves the current startup feedback untouched.
pub(super) fn apply_recording_status(
    status: &mut String,
    state: RecordingUiAcceptanceState,
    recording_status: String,
) {
    if state != RecordingUiAcceptanceState::Idle {
        *status = recording_status;
    }
}

#[cfg(test)]
mod tests {
    use super::apply_recording_status;
    use crate::RecordingUiAcceptanceState;

    #[test]
    fn idle_preserves_startup_shortcut_and_service_feedback() {
        for initial in ["Shortcut disabled", "Shortcut registration failed", "Ready"] {
            let mut status = initial.to_owned();
            apply_recording_status(
                &mut status,
                RecordingUiAcceptanceState::Idle,
                "Recording ready".to_owned(),
            );
            assert_eq!(status, initial);
        }
    }

    #[test]
    fn active_recording_states_replace_startup_feedback() {
        let mut status = "Shortcut disabled".to_owned();
        apply_recording_status(
            &mut status,
            RecordingUiAcceptanceState::Starting,
            "Preparing".to_owned(),
        );
        assert_eq!(status, "Preparing");
    }
}
