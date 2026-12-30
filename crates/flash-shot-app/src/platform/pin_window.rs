//! 贴图窗口的原生控制。窗口操作只在 GPUI 主线程执行。

#[cfg(target_os = "macos")]
#[path = "pin_window/macos.rs"]
mod platform;

#[cfg(not(target_os = "macos"))]
#[path = "pin_window/windows.rs"]
mod platform;

pub use platform::{PinCenter, PinWindow};

#[cfg(any(target_os = "macos", test))]
#[path = "pin_window/geometry.rs"]
mod geometry;
#[cfg(any(target_os = "macos", test))]
use geometry::{centered_origin, fitted_size};

#[cfg(target_os = "macos")]
pub fn initial_size(width: u32, height: u32) -> gpui::Size<gpui::Pixels> {
    use crate::platform::display::{DisplayProvider, SystemDisplayProvider};
    let display = SystemDisplayProvider
        .displays()
        .ok()
        .and_then(|displays| displays.into_iter().find(|display| display.primary));
    let (scale, area) = display.map_or((1.0, (1200.0, 800.0)), |display| {
        let scale = f64::from(display.scale_factor).max(1.0);
        (
            scale,
            (
                f64::from(display.work_area.width()) / scale,
                f64::from(display.work_area.height()) / scale,
            ),
        )
    });
    let (width, height) = fitted_size((width, height), scale, area);
    gpui::size(gpui::px(width), gpui::px(height))
}

#[cfg(test)]
mod tests {
    use super::{centered_origin, fitted_size};

    #[test]
    fn retina_images_fit_without_upscaling_or_distorting() {
        assert_eq!(
            fitted_size((3456, 2234), 2.0, (1728.0, 1117.0)),
            (900.0, 581.7708)
        );
        assert_eq!(
            fitted_size((400, 200), 2.0, (1000.0, 800.0)),
            (200.0, 100.0)
        );
        assert_eq!(
            fitted_size((2000, 1000), 1.0, (800.0, 600.0)),
            (600.0, 300.0)
        );
    }

    #[test]
    fn preserves_center_on_negative_screen_coordinates() {
        assert_eq!(
            centered_origin((-100.5, 80.0), (401.0, 200.0)),
            (-301.0, -20.0)
        );
    }
}
