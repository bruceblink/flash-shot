//! Application capture boundary: shared contracts and the current native adapter.

#[cfg(target_os = "macos")]
pub use flash_shot_infra_macos::{
    SystemCaptureBackend, capture_displays, capture_displays_with_options, capture_virtual_desktop,
    capture_with_options,
};
#[cfg(not(target_os = "macos"))]
pub use flash_shot_infra_windows::capture::{
    SystemCaptureBackend, capture_displays, capture_displays_with_options, capture_virtual_desktop,
    capture_with_options,
};
pub use flash_shot_platform::capture::{
    CaptureBackend, CaptureFrame, CaptureOptions, DisplayCapture, PixelColor, PixelFormat,
    VirtualDesktopCapture, compose_virtual_desktop,
};
