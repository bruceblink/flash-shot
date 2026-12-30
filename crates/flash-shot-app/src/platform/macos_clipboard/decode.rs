//! 将剪贴板 PNG 转为编辑器使用的 BGRA 帧。

use flash_shot_domain::domain::geometry::PhysicalRect;
use flash_shot_platform::capture::{CaptureFrame, PixelFormat};
use std::{
    io::{self, Cursor},
    time::Duration,
};

pub(super) const MAX_IMAGE_BYTES: usize = 256 * 1024 * 1024;

fn invalid_image(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// 在分配像素缓冲区前检查尺寸和整数范围。
pub(super) fn image_size(width: u32, height: u32) -> io::Result<usize> {
    if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
        return Err(invalid_image("invalid clipboard image dimensions"));
    }
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .filter(|bytes| *bytes <= MAX_IMAGE_BYTES)
        .ok_or_else(|| invalid_image("clipboard image exceeds the pixel limit"))
}

pub(super) fn decode_png(bytes: &[u8]) -> io::Result<CaptureFrame> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(invalid_image("clipboard PNG exceeds the input limit"));
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().map_err(io::Error::other)?;
    let width = reader.info().width;
    let height = reader.info().height;
    let length = image_size(width, height)?;
    let (color, depth) = reader.output_color_type();
    let channels = match (color, depth) {
        (png::ColorType::Rgba, png::BitDepth::Eight) => 4,
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => 2,
        _ => return Err(invalid_image("unsupported clipboard PNG pixel format")),
    };
    let buffer_size = reader
        .output_buffer_size()
        .filter(|size| *size == length / 4 * channels)
        .ok_or_else(|| invalid_image("unexpected clipboard PNG output size"))?;
    let mut pixels = vec![0; buffer_size];
    let info = reader.next_frame(&mut pixels).map_err(io::Error::other)?;
    if info.color_type != color || info.bit_depth != depth {
        return Err(invalid_image("clipboard PNG must decode to RGBA8"));
    }
    let bgra = if channels == 4 {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        pixels
    } else {
        let mut bgra = Vec::with_capacity(length);
        for pixel in pixels.as_chunks::<2>().0 {
            bgra.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
        }
        bgra
    };
    let frame = CaptureFrame {
        bounds: PhysicalRect {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        },
        width,
        height,
        stride: width as usize * 4,
        format: PixelFormat::Bgra8,
        pixels: bgra.into(),
        capture_duration: Duration::ZERO,
        cpu_copy_count: 1,
    };
    frame.validate()?;
    Ok(frame)
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
