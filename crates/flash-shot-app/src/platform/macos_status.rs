//! macOS 菜单栏状态项。所有 AppKit 操作均在主线程执行。

use std::io;

use async_channel::{Receiver, Sender};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::{NSButton, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem};
use objc2_foundation::{MainThreadMarker, NSData, NSObject, NSObjectProtocol, NSString};

use super::tray::TrayEvent;
use crate::i18n::Locale;

#[path = "macos_status/menu_actions.rs"]
mod menu_actions;
use menu_actions::{MENU_GROUPS, MenuAction, menu_title};

struct ActionTargetIvars {
    events: Sender<TrayEvent>,
}

define_class!(
    // SAFETY: NSObject 不要求额外的子类初始化，实例由 define_class 管理。
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ActionTargetIvars]
    struct StatusActionTarget;

    // SAFETY: NSObjectProtocol 不要求额外实现。
    unsafe impl NSObjectProtocol for StatusActionTarget {}

    impl StatusActionTarget {
        #[unsafe(method(performMenuAction:))]
        fn perform_menu_action(&self, sender: &NSMenuItem) {
            if let Some(action) = MenuAction::from_tag(sender.tag()) {
                self.send(action.event());
            }
        }
    }
);

impl StatusActionTarget {
    fn new(mtm: MainThreadMarker, events: Sender<TrayEvent>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ActionTargetIvars { events });
        // SAFETY: 调用 NSObject 的初始化方法，实例已设置必要字段。
        unsafe { msg_send![super(this), init] }
    }

    fn send(&self, event: TrayEvent) {
        if self.ivars().events.try_send(event).is_err() {
            log::warn!(target: "flash_shot::tray", "macos_status_event_unavailable");
        }
    }
}

/// 持有状态项及菜单动作对象。调用方须在 GPUI 主线程保留并释放此对象。
pub struct MacStatusItem {
    item: Retained<NSStatusItem>,
    actions: Vec<(MenuAction, Retained<NSMenuItem>)>,
    _target: Retained<StatusActionTarget>,
}

impl MacStatusItem {
    /// 创建截图和设置菜单，动作通过现有托盘事件通道传递。
    pub fn start(locale: Locale) -> io::Result<(Self, Receiver<TrayEvent>)> {
        let mtm = MainThreadMarker::new().ok_or_else(|| {
            io::Error::other("macOS status item must be created on the main thread")
        })?;
        let image = template_image()?;
        let (sender, receiver) = async_channel::bounded(8);
        let target = StatusActionTarget::new(mtm, sender);
        let (menu, actions) = build_menu(mtm, locale, &target);
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.0);
        let Some(button) = item.button(mtm) else {
            NSStatusBar::systemStatusBar().removeStatusItem(&item);
            return Err(io::Error::other("macOS status item button is unavailable"));
        };
        let button: &NSButton = &button;
        button.setTitle(&NSString::from_str(""));
        button.setImage(Some(&image));
        item.setMenu(Some(&menu));
        Ok((
            Self {
                item,
                actions,
                _target: target,
            },
            receiver,
        ))
    }

    /// 设置保存语言后，在主线程更新现有菜单项，保留动作目标和事件通道。
    pub fn set_locale(&self, locale: Locale) {
        update_menu_locale(&self.actions, locale);
    }
}

/// 更新已有菜单项的文字，保持动作和目标对象不变。
fn update_menu_locale(actions: &[(MenuAction, Retained<NSMenuItem>)], locale: Locale) {
    for (action, item) in actions {
        item.setTitle(&NSString::from_str(menu_title(*action, locale)));
    }
}

/// 创建菜单项并保留其引用，便于切换语言。
fn build_menu(
    mtm: MainThreadMarker,
    locale: Locale,
    target: &StatusActionTarget,
) -> (Retained<NSMenu>, Vec<(MenuAction, Retained<NSMenuItem>)>) {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Flash Shot"));
    let mut actions = Vec::new();
    for (index, group) in MENU_GROUPS.iter().enumerate() {
        if index != 0 {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        for &action in *group {
            // SAFETY: 选择器由 StatusActionTarget 实现，调用方保留目标对象。
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(menu_title(action, locale)),
                    Some(sel!(performMenuAction:)),
                    &NSString::from_str(""),
                )
            };
            item.setTag(action.tag());
            // SAFETY: target 在菜单项使用期间保持有效。
            unsafe { item.setTarget(Some(target)) };
            menu.addItem(&item);
            actions.push((action, item));
        }
    }
    (menu, actions)
}

/// 从内置品牌图形创建模板图标，由 AppKit 根据菜单栏外观着色。
fn template_image() -> io::Result<Retained<NSImage>> {
    let data = NSData::with_bytes(include_bytes!(
        "../../../../resources/branding/status-template.svg"
    ));
    let image = NSImage::initWithData(NSImage::alloc(), &data)
        .filter(|image| image.isValid())
        .ok_or_else(|| io::Error::other("macOS status template image could not be decoded"))?;
    image.setTemplate(true);
    Ok(image)
}

impl Drop for MacStatusItem {
    fn drop(&mut self) {
        // 状态项由主线程对象持有，释放前从系统菜单栏移除。
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}

#[cfg(test)]
mod tests {
    use super::{Locale, MenuAction, menu_title, template_image};
    use crate::platform::tray::TrayEvent;

    #[test]
    fn status_image_decodes_as_template() {
        let image = template_image().expect("品牌模板图标应能由 AppKit 解码");
        assert!(image.isTemplate());
    }

    #[test]
    fn menu_titles_follow_selected_language() {
        assert_eq!(
            menu_title(MenuAction::PinClipboardImage, Locale::English),
            "Pin Clipboard Image"
        );
        assert_eq!(
            menu_title(MenuAction::PinClipboardImage, Locale::SimplifiedChinese),
            "贴出剪贴板图片"
        );
        assert_eq!(
            menu_title(MenuAction::Settings, Locale::English),
            "Open Settings"
        );
        assert_eq!(
            menu_title(MenuAction::Settings, Locale::SimplifiedChinese),
            "打开设置"
        );
        assert_eq!(
            menu_title(MenuAction::Quit, Locale::English),
            "Quit Flash Shot"
        );
        assert_eq!(
            menu_title(MenuAction::Quit, Locale::SimplifiedChinese),
            "退出 Flash Shot"
        );
    }

    #[test]
    fn menu_actions_have_unique_tags_and_dispatch_expected_events() {
        let expected = [
            (MenuAction::Region, TrayEvent::CaptureRequested),
            (
                MenuAction::FullScreen,
                TrayEvent::FullScreenCaptureRequested,
            ),
            (
                MenuAction::FocusedWindow,
                TrayEvent::FocusedWindowCaptureRequested,
            ),
            (MenuAction::Delay3, TrayEvent::DelayedCaptureRequested(3)),
            (MenuAction::Delay5, TrayEvent::DelayedCaptureRequested(5)),
            (MenuAction::OpenImage, TrayEvent::OpenImageRequested),
            (
                MenuAction::PinClipboardImage,
                TrayEvent::PinClipboardImageRequested,
            ),
            (MenuAction::History, TrayEvent::HistoryRequested),
            (MenuAction::Settings, TrayEvent::SettingsRequested),
            (MenuAction::Quit, TrayEvent::QuitRequested),
        ];
        for (index, (action, event)) in expected.iter().enumerate() {
            assert_eq!(action.event(), *event);
            assert_eq!(MenuAction::from_tag(action.tag()), Some(*action));
            assert!(
                expected[..index]
                    .iter()
                    .all(|(other, _)| other.tag() != action.tag())
            );
            assert!(!menu_title(*action, Locale::English).is_empty());
            assert!(!menu_title(*action, Locale::SimplifiedChinese).is_empty());
        }
        assert_eq!(MenuAction::from_tag(-1), None);
        assert_eq!(MenuAction::from_tag(0), None);
        assert_eq!(MenuAction::from_tag(isize::MAX), None);
    }
}
