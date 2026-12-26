//! Window inspection shared types and the active platform implementation.

#[cfg(not(target_os = "macos"))]
pub use flash_shot_infra_windows::window_inspector::*;

#[cfg(target_os = "macos")]
pub use flash_shot_infra_windows::window_inspector::{
    InspectionKind, InspectionTarget, WindowCaptureTarget, WindowInspector,
};

#[cfg(target_os = "macos")]
#[path = "macos_focused_window.rs"]
mod macos_focused_window;
#[cfg(target_os = "macos")]
#[path = "macos_window_inspector.rs"]
mod macos_window_inspector;
#[cfg(target_os = "macos")]
pub use macos_window_inspector::SystemWindowInspector;

#[cfg(target_os = "macos")]
pub fn is_accessibility_permission_error(error: &std::io::Error) -> bool {
    macos_focused_window::is_permission_error(error)
}

#[cfg(all(test, target_os = "macos"))]
pub(crate) fn accessibility_permission_error_for_test() -> std::io::Error {
    macos_focused_window::permission_error()
}
