//! Application display boundary: shared descriptors and the current native adapter.

#[cfg(target_os = "macos")]
pub use flash_shot_infra_macos::SystemDisplayProvider;
#[cfg(not(target_os = "macos"))]
pub use flash_shot_infra_windows::display::SystemDisplayProvider;
pub use flash_shot_platform::display::{
    DisplayInfo, DisplayProvider, DisplayRotation, virtual_desktop_bounds,
};

/// Returns the primary display scale and work area in logical points for macOS windows.
#[cfg(target_os = "macos")]
pub fn primary_display_metrics() -> (f64, (f64, f64)) {
    SystemDisplayProvider
        .displays()
        .ok()
        .and_then(|displays| displays.into_iter().find(|display| display.primary))
        .map_or((1.0, (1200.0, 800.0)), |display| {
            let scale = f64::from(display.scale_factor).max(1.0);
            (
                scale,
                (
                    f64::from(display.work_area.width()) / scale,
                    f64::from(display.work_area.height()) / scale,
                ),
            )
        })
}
