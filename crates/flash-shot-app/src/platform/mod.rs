//! Platform services behind product-oriented data types.

pub mod autostart;
pub mod capture;
pub mod clipboard;
pub mod cursor;
pub mod directory;
pub mod display;
#[cfg(target_os = "macos")]
pub mod macos_status;
pub mod pin_window;
pub mod process_group;
pub mod process_pause;
pub mod scroll;
pub mod settings_window;
pub mod shortcut;
pub mod tray;
pub mod window_inspector;
pub mod window_visibility;
