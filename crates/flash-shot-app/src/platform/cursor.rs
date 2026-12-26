//! Compatibility exports for global cursor infrastructure.

#[cfg(target_os = "macos")]
pub use flash_shot_infra_macos::{cursor_position as position, move_cursor as move_to};
#[cfg(not(target_os = "macos"))]
pub use flash_shot_infra_windows::cursor::*;
