//! Platform-neutral physical display descriptors and desktop bounds.

use std::io;

use flash_shot_domain::domain::geometry::PhysicalRect;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisplayRotation {
    Landscape,
    Portrait,
    LandscapeFlipped,
    PortraitFlipped,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DisplayInfo {
    pub id: String,
    pub platform_id: u64,
    pub physical_bounds: PhysicalRect,
    pub work_area: PhysicalRect,
    pub dpi_x: u32,
    pub dpi_y: u32,
    pub scale_factor: f32,
    pub rotation: DisplayRotation,
    pub bits_per_pixel: u32,
    pub primary: bool,
}

pub trait DisplayProvider {
    fn displays(&self) -> io::Result<Vec<DisplayInfo>>;
}

/// Reject empty, inverted and unrepresentable extents before using PhysicalRect's arithmetic.
pub(crate) fn validate_physical_bounds(bounds: PhysicalRect) -> io::Result<()> {
    if bounds
        .right
        .checked_sub(bounds.left)
        .is_none_or(|width| width <= 0)
        || bounds
            .bottom
            .checked_sub(bounds.top)
            .is_none_or(|height| height <= 0)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "display has invalid physical bounds",
        ));
    }
    Ok(())
}

pub fn virtual_desktop_bounds(displays: &[DisplayInfo]) -> io::Result<PhysicalRect> {
    let first = displays.first().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "virtual desktop requires at least one display",
        )
    })?;
    for display in displays {
        validate_physical_bounds(display.physical_bounds)?;
    }
    let bounds = displays
        .iter()
        .skip(1)
        .fold(first.physical_bounds, |bounds, display| PhysicalRect {
            left: bounds.left.min(display.physical_bounds.left),
            top: bounds.top.min(display.physical_bounds.top),
            right: bounds.right.max(display.physical_bounds.right),
            bottom: bounds.bottom.max(display.physical_bounds.bottom),
        });
    validate_physical_bounds(bounds)?;
    Ok(bounds)
}
