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
use geometry::{centered_origin, fitted_size, window_size};

#[cfg(target_os = "macos")]
pub fn initial_size(width: u32, height: u32) -> gpui::Size<gpui::Pixels> {
    let (scale, area) = crate::platform::display::primary_display_metrics();
    let (width, height) = window_size(fitted_size((width, height), scale, area));
    gpui::size(gpui::px(width), gpui::px(height))
}

/// Applies the shared Pin minimum to manual window resizing on macOS.
#[cfg(target_os = "macos")]
pub fn minimum_size() -> gpui::Size<gpui::Pixels> {
    let (width, height) = crate::platform::window_visibility::minimum_pin_size();
    gpui::size(gpui::px(width), gpui::px(height))
}

#[cfg(test)]
mod tests {
    use super::{centered_origin, fitted_size, window_size};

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

    #[test]
    fn tiny_and_narrow_pins_keep_a_reachable_window() {
        for pixels in [(1, 1), (20, 900), (900, 20)] {
            let (width, height) = window_size(fitted_size(pixels, 2.0, (1200.0, 800.0)));
            assert!(width >= 180.0 && height >= 140.0);
        }
    }

    #[test]
    fn equal_logical_sizes_match_on_standard_and_retina_displays() {
        assert_eq!(
            fitted_size((400, 200), 1.0, (1200.0, 800.0)),
            fitted_size((800, 400), 2.0, (1200.0, 800.0))
        );
        assert_eq!(
            window_size(fitted_size((400, 200), 1.0, (1200.0, 800.0))),
            window_size(fitted_size((800, 400), 2.0, (1200.0, 800.0)))
        );
    }
}
