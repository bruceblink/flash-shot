//! 读取显示器布局和光标坐标，不捕获屏幕。

#[cfg(target_os = "macos")]
fn main() -> std::io::Result<()> {
    use flash_shot_infra_macos::{SystemDisplayProvider, cursor_position};
    use flash_shot_platform::display::DisplayProvider;

    let displays = SystemDisplayProvider.displays()?;
    for display in displays {
        println!(
            "{} primary={} bounds={:?} scale={}",
            display.id, display.primary, display.physical_bounds, display.scale_factor
        );
    }
    println!("cursor={:?}", cursor_position()?);
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "macOS display probe requires macOS",
    ))
}
