//! Windows-facing display and screenshot infrastructure.

pub mod audio_endpoint;
pub mod audio_pcm;
pub mod audio_session;
pub mod autostart;
pub mod capture;
pub mod clipboard;
pub mod cursor;
pub mod directory;
pub mod display;
pub mod process_group;
pub mod process_pause;
pub mod scroll;
pub mod shortcut;
pub mod tray;
pub mod window_inspector;
pub mod window_visibility;

#[cfg(all(test, windows))]
mod native_desktop_tests {
    // Only the explicit native desktop test runner sets this variable. Keep
    // the guard before any desktop reads, native window creation, notifications
    // or hotkey registration. Even --include-ignored alone is not permission.
    pub(crate) fn require_permission() {
        assert!(
            std::env::var("FLASH_SHOT_ALLOW_NATIVE_DESKTOP_TESTS").as_deref() == Ok("1"),
            "native desktop tests require explicit permission: FLASH_SHOT_ALLOW_NATIVE_DESKTOP_TESTS=1"
        );
    }
}
