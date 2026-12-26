//! Application display boundary: shared descriptors and the current native adapter.

#[cfg(target_os = "macos")]
pub use flash_shot_infra_macos::SystemDisplayProvider;
#[cfg(not(target_os = "macos"))]
pub use flash_shot_infra_windows::display::SystemDisplayProvider;
pub use flash_shot_platform::display::{
    DisplayInfo, DisplayProvider, DisplayRotation, virtual_desktop_bounds,
};
