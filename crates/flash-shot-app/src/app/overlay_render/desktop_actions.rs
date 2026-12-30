//! Desktop-dependent actions in the screenshot workspace's More menu.

use super::*;

type DesktopCommand = fn(&mut FlashShotApp, &mut Context<FlashShotApp>);

/// Returns the label, tooltip key and command for a desktop-dependent action.
fn desktop_action_spec(action: SecondaryAction) -> Option<(UiText, &'static str, DesktopCommand)> {
    match action {
        SecondaryAction::ScrollShot => Some((
            UiText::OverlayScrollShot,
            "scroll",
            FlashShotApp::start_manual_scroll,
        )),
        SecondaryAction::RecordArea => Some((
            UiText::OverlayRecordArea,
            "record-area",
            FlashShotApp::start_region_recording,
        )),
        SecondaryAction::RecordWindow => Some((
            UiText::OverlayRecordWindow,
            "record-window",
            FlashShotApp::start_selected_window_recording,
        )),
        _ => None,
    }
}

/// Builds a button only when the current editor includes the action in its focus order.
pub(super) fn desktop_action_button(
    action: SecondaryAction,
    navigation: &SecondaryActionNavigation,
    locale: Locale,
    colors: ThemeColors,
    cx: &Context<CaptureOverlay>,
) -> Option<gpui::Stateful<gpui::Div>> {
    if !navigation.visible_actions.contains(&action) {
        return None;
    }
    let (label, tooltip, command) = desktop_action_spec(action)?;
    Some(secondary_action_button(
        action.id(),
        navigation.for_action(action),
        locale.text(label),
        action.width(),
        colors,
        false,
        Some(secondary_action_tooltip(locale, tooltip)),
        cx.listener(move |this, _, _, cx| {
            let app = this.app.clone();
            cx.defer(move |cx| {
                app.update(cx, command);
            });
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::{SecondaryAction, UiText, desktop_action_spec};

    #[test]
    fn desktop_actions_keep_their_labels_and_tooltip_keys() {
        for (action, label, tooltip) in [
            (
                SecondaryAction::ScrollShot,
                UiText::OverlayScrollShot,
                "scroll",
            ),
            (
                SecondaryAction::RecordArea,
                UiText::OverlayRecordArea,
                "record-area",
            ),
            (
                SecondaryAction::RecordWindow,
                UiText::OverlayRecordWindow,
                "record-window",
            ),
        ] {
            let (actual_label, actual_tooltip, _) = desktop_action_spec(action).unwrap();
            assert_eq!(actual_label, label);
            assert_eq!(actual_tooltip, tooltip);
        }
        assert!(desktop_action_spec(SecondaryAction::Ocr).is_none());
    }
}
