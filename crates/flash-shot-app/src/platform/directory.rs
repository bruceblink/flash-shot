//! Opens existing directories using the platform file manager.

#[cfg(target_os = "macos")]
#[path = "directory/macos.rs"]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::open;

#[cfg(not(target_os = "macos"))]
pub use flash_shot_infra_windows::directory::*;
