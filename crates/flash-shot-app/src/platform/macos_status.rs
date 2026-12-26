//! macOS 菜单栏状态项。所有 AppKit 操作均在主线程执行。

use std::io;

use async_channel::{Receiver, Sender};
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::{NSButton, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem};
use objc2_foundation::{MainThreadMarker, NSData, NSObject, NSObjectProtocol, NSString};

use super::tray::TrayEvent;
use crate::i18n::Locale;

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
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: &NSMenuItem) {
            self.send(TrayEvent::SettingsRequested);
        }

        #[unsafe(method(quitFlashShot:))]
        fn quit_flash_shot(&self, _sender: &NSMenuItem) {
            self.send(TrayEvent::QuitRequested);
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
    settings: Retained<NSMenuItem>,
    quit: Retained<NSMenuItem>,
    _target: Retained<StatusActionTarget>,
}

impl MacStatusItem {
    /// 创建仅包含设置和退出的菜单，动作通过现有托盘事件通道传递。
    pub fn start(locale: Locale) -> io::Result<(Self, Receiver<TrayEvent>)> {
        let mtm = MainThreadMarker::new().ok_or_else(|| {
            io::Error::other("macOS status item must be created on the main thread")
        })?;
        let image = template_image()?;
        let (sender, receiver) = async_channel::bounded(8);
        let target = StatusActionTarget::new(mtm, sender);
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Flash Shot"));
        let (settings, quit) = menu_titles(locale);
        // SAFETY: 选择器由 StatusActionTarget 实现，目标在状态项存活期间保持有效。
        let (settings, quit) = unsafe {
            let settings = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(settings),
                Some(sel!(openSettings:)),
                &NSString::from_str(""),
            );
            settings.setTarget(Some(&*target));
            menu.addItem(&settings);
            let quit = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(quit),
                Some(sel!(quitFlashShot:)),
                &NSString::from_str(""),
            );
            quit.setTarget(Some(&*target));
            menu.addItem(&quit);
            (settings, quit)
        };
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
                settings,
                quit,
                _target: target,
            },
            receiver,
        ))
    }

    /// 设置保存语言后，在主线程更新现有菜单项，保留动作目标和事件通道。
    pub fn set_locale(&self, locale: Locale) {
        let (settings, quit) = menu_titles(locale);
        self.settings.setTitle(&NSString::from_str(settings));
        self.quit.setTitle(&NSString::from_str(quit));
    }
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

/// 返回状态项的两条菜单文字，供创建和语言切换共用。
fn menu_titles(locale: Locale) -> (&'static str, &'static str) {
    match locale {
        Locale::English => ("Open Settings", "Quit Flash Shot"),
        Locale::SimplifiedChinese => ("打开设置", "退出 Flash Shot"),
    }
}

impl Drop for MacStatusItem {
    fn drop(&mut self) {
        // 状态项由主线程对象持有，释放前从系统菜单栏移除。
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}

#[cfg(test)]
mod tests {
    use super::{Locale, menu_titles, template_image};

    #[test]
    fn status_image_decodes_as_template() {
        let image = template_image().expect("品牌模板图标应能由 AppKit 解码");
        assert!(image.isTemplate());
    }

    #[test]
    fn menu_titles_follow_selected_language() {
        assert_eq!(
            menu_titles(Locale::English),
            ("Open Settings", "Quit Flash Shot")
        );
        assert_eq!(
            menu_titles(Locale::SimplifiedChinese),
            ("打开设置", "退出 Flash Shot")
        );
    }
}
