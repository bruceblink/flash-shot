//! 贴图窗口使用的逻辑坐标和尺寸计算。

/// 根据窗口尺寸计算保留原中心的左下角坐标。
pub(super) fn centered_origin(center: (f64, f64), size: (f64, f64)) -> (f64, f64) {
    (center.0 - size.0 / 2.0, center.1 - size.1 / 2.0)
}

/// 在可用屏幕区域内按原始比例显示图片。原始像素仍用于复制和保存。
pub(super) fn fitted_size(pixels: (u32, u32), scale: f64, area: (f64, f64)) -> (f32, f32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let width = f64::from(pixels.0).max(1.0) / scale;
    let height = f64::from(pixels.1).max(1.0) / scale;
    let fit = (area.0 * 0.75 / width)
        .min(area.1 * 0.75 / height)
        .min(900.0 / width)
        .min(600.0 / height)
        .clamp(f64::EPSILON, 1.0);
    (
        (width * fit).max(1.0) as f32,
        (height * fit).max(1.0) as f32,
    )
}

/// Keeps the native window usable while the image is drawn at its original aspect ratio.
pub(super) fn window_size(fitted: (f32, f32)) -> (f32, f32) {
    let (minimum_width, minimum_height) = crate::platform::window_visibility::minimum_pin_size();
    (fitted.0.max(minimum_width), fitted.1.max(minimum_height))
}
