//! 本地图片编辑器的操作范围。

use super::{SecondaryAction, WorkspaceInlineAction};

/// 本地图片编辑器不支持依赖桌面坐标的操作。
pub(in crate::app::overlay) fn secondary_action_available(
    action: SecondaryAction,
    local: bool,
) -> bool {
    !local
        || !matches!(
            action,
            SecondaryAction::ScrollShot
                | SecondaryAction::RecordArea
                | SecondaryAction::RecordWindow
        )
}

pub(in crate::app::overlay) fn inline_action_available(
    action: WorkspaceInlineAction,
    local: bool,
) -> bool {
    !local
        || !matches!(
            action,
            WorkspaceInlineAction::Scroll
                | WorkspaceInlineAction::RecordArea
                | WorkspaceInlineAction::RecordWindow
        )
}

#[cfg(test)]
mod local_editor_tests {
    use super::{
        SecondaryAction, WorkspaceInlineAction, inline_action_available, secondary_action_available,
    };

    #[test]
    fn desktop_actions_are_hidden_only_in_local_editors() {
        for action in [
            SecondaryAction::ScrollShot,
            SecondaryAction::RecordArea,
            SecondaryAction::RecordWindow,
        ] {
            assert!(!secondary_action_available(action, true));
            assert!(secondary_action_available(action, false));
        }
        for action in [
            WorkspaceInlineAction::Scroll,
            WorkspaceInlineAction::RecordArea,
            WorkspaceInlineAction::RecordWindow,
        ] {
            assert!(!inline_action_available(action, true));
            assert!(inline_action_available(action, false));
        }
        for action in [
            SecondaryAction::SaveAnnotations,
            SecondaryAction::QuickSave,
            SecondaryAction::Ocr,
        ] {
            assert!(secondary_action_available(action, true));
        }
        assert!(inline_action_available(WorkspaceInlineAction::Ocr, true));
    }
}
