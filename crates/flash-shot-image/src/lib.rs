//! Capture-frame data and image transformations independent from GPUI and Windows capture APIs.

mod export_file;
mod frame;
mod image;

pub use export_file::write_export_file;
pub use frame::{CaptureFrame, PixelColor, PixelFormat};
pub use image::replace_file;
