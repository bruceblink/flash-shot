use super::{decode_png, image_size};
use flash_shot_domain::domain::geometry::PhysicalRect;
use flash_shot_platform::capture::{CaptureFrame, PixelFormat};
use std::time::Duration;

fn sample_frame() -> CaptureFrame {
    CaptureFrame {
        bounds: PhysicalRect {
            left: 0,
            top: 0,
            right: 2,
            bottom: 2,
        },
        width: 2,
        height: 2,
        stride: 8,
        format: PixelFormat::Bgra8,
        pixels: vec![3, 2, 1, 255, 30, 20, 10, 128, 6, 5, 4, 64, 9, 8, 7, 0].into(),
        capture_duration: Duration::ZERO,
        cpu_copy_count: 0,
    }
}

#[test]
fn png_round_trip_preserves_rows_channels_and_alpha() {
    let frame = sample_frame();
    let decoded = decode_png(&frame.encode_png().unwrap()).unwrap();
    assert_eq!(decoded.bounds, frame.bounds);
    assert_eq!(decoded.pixels, frame.pixels);
    assert_eq!(decoded.stride, frame.stride);
    decoded.validate().unwrap();
}

#[test]
fn invalid_and_truncated_png_are_rejected() {
    assert!(decode_png(b"not an image").is_err());
    let encoded = sample_frame().encode_png().unwrap();
    assert!(decode_png(&encoded[..encoded.len() / 2]).is_err());
}

#[test]
fn oversized_dimensions_are_rejected_before_pixel_allocation() {
    let error = image_size(100_000, 100_000).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(error.to_string(), "clipboard image exceeds the pixel limit");
    assert!(image_size(0, 1).is_err());
    assert_eq!(image_size(8192, 8192).unwrap(), 256 * 1024 * 1024);
    assert!(image_size(8193, 8192).is_err());
}

#[test]
fn grayscale_rgb_and_alpha_pngs_convert_to_bgra() {
    for (color, source, expected) in [
        (
            png::ColorType::Grayscale,
            vec![42, 90],
            vec![42, 42, 42, 255, 90, 90, 90, 255],
        ),
        (
            png::ColorType::GrayscaleAlpha,
            vec![42, 64, 90, 128],
            vec![42, 42, 42, 64, 90, 90, 90, 128],
        ),
        (
            png::ColorType::Rgb,
            vec![1, 2, 3, 4, 5, 6],
            vec![3, 2, 1, 255, 6, 5, 4, 255],
        ),
    ] {
        let mut encoded = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut encoded, 2, 1);
            encoder.set_color(color);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&source).unwrap();
        }
        let frame = decode_png(&encoded).unwrap();
        assert_eq!(&*frame.pixels, expected);
    }
}
