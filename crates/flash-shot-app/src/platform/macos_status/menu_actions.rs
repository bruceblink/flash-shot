//! macOS 菜单动作及其本地化文字。

use super::{Locale, TrayEvent};
use crate::i18n::UiText;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(isize)]
pub(super) enum MenuAction {
    Region = 1,
    FullScreen,
    FocusedWindow,
    Delay3,
    Delay5,
    OpenImage,
    History,
    Settings,
    Quit,
    PinClipboardImage,
}

/// 分隔线由各组之间的菜单构建逻辑插入。
pub(super) const MENU_GROUPS: &[&[MenuAction]] = &[
    &[
        MenuAction::Region,
        MenuAction::FullScreen,
        MenuAction::FocusedWindow,
    ],
    &[MenuAction::Delay3, MenuAction::Delay5],
    &[
        MenuAction::OpenImage,
        MenuAction::PinClipboardImage,
        MenuAction::History,
    ],
    &[MenuAction::Settings, MenuAction::Quit],
];

impl MenuAction {
    pub(super) fn tag(self) -> isize {
        self as isize
    }

    pub(super) fn from_tag(tag: isize) -> Option<Self> {
        MENU_GROUPS
            .iter()
            .flat_map(|group| group.iter().copied())
            .find(|action| action.tag() == tag)
    }

    pub(super) fn event(self) -> TrayEvent {
        match self {
            Self::Region => TrayEvent::CaptureRequested,
            Self::FullScreen => TrayEvent::FullScreenCaptureRequested,
            Self::FocusedWindow => TrayEvent::FocusedWindowCaptureRequested,
            Self::Delay3 => TrayEvent::DelayedCaptureRequested(3),
            Self::Delay5 => TrayEvent::DelayedCaptureRequested(5),
            Self::OpenImage => TrayEvent::OpenImageRequested,
            Self::PinClipboardImage => TrayEvent::PinClipboardImageRequested,
            Self::History => TrayEvent::HistoryRequested,
            Self::Settings => TrayEvent::SettingsRequested,
            Self::Quit => TrayEvent::QuitRequested,
        }
    }
}

pub(super) fn menu_title(action: MenuAction, locale: Locale) -> &'static str {
    use Locale::{English, SimplifiedChinese};
    match (action, locale) {
        (MenuAction::Region, _) => locale.text(UiText::RegionCapture),
        (MenuAction::FullScreen, _) => locale.text(UiText::FullScreen),
        (MenuAction::FocusedWindow, _) => locale.text(UiText::FocusedWindow),
        (MenuAction::Delay3, English) => "Capture in 3 Seconds",
        (MenuAction::Delay3, SimplifiedChinese) => "3 秒后截图",
        (MenuAction::Delay5, English) => "Capture in 5 Seconds",
        (MenuAction::Delay5, SimplifiedChinese) => "5 秒后截图",
        (MenuAction::OpenImage, English) => "Open Image",
        (MenuAction::OpenImage, SimplifiedChinese) => "打开图片",
        (MenuAction::PinClipboardImage, English) => "Pin Clipboard Image",
        (MenuAction::PinClipboardImage, SimplifiedChinese) => "贴出剪贴板图片",
        (MenuAction::History, English) => "Screenshot History",
        (MenuAction::History, SimplifiedChinese) => "图库",
        (MenuAction::Settings, English) => "Open Settings",
        (MenuAction::Settings, SimplifiedChinese) => "打开设置",
        (MenuAction::Quit, English) => "Quit Flash Shot",
        (MenuAction::Quit, SimplifiedChinese) => "退出 Flash Shot",
    }
}
