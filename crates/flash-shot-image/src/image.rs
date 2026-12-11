//! Pixel-correct frame cropping and PNG output independent from the UI viewport.

use std::{
    fs,
    io::{self, BufReader, BufWriter, Write},
    path::Path,
    sync::Arc,
};

use font_kit::{
    canvas::{Canvas, Format, RasterizationOptions},
    family_name::FamilyName,
    hinting::HintingOptions,
    properties::Properties,
    source::SystemSource,
};
use pathfinder_geometry::transform2d::Transform2F;

use flash_shot_domain::domain::{
    annotation::{
        Annotation, AnnotationDocument, AnnotationKind, SEQUENCE_MARKER_RADIUS, arrow_head_points,
        normalized_text_annotation_content,
    },
    geometry::{PhysicalPoint, PhysicalRect},
};

use crate::{CaptureFrame, PixelFormat, write_export_file};

const MOSAIC_BLOCK_SIZE: u32 = 10;
const BLUR_RADIUS: i32 = 4;
const PNG_FILE_WRITE_BUFFER_SIZE: usize = 64 * 1024;

impl CaptureFrame {
    /// Decodes an external PNG into the BGRA frame format used by the editor.
    pub fn open_png(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = fs::File::open(path)?;
        let mut decoder = png::Decoder::new(BufReader::new(file));
        decoder.set_transformations(
            png::Transformations::EXPAND
                | png::Transformations::STRIP_16
                | png::Transformations::ALPHA,
        );
        let mut reader = decoder.read_info().map_err(png_decode_error)?;
        let buffer_size = reader.output_buffer_size().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "PNG output buffer size overflow",
            )
        })?;
        let mut rgba = vec![0; buffer_size];
        let info = reader.next_frame(&mut rgba).map_err(png_decode_error)?;
        if !matches!(info.color_type, png::ColorType::Rgba)
            || info.bit_depth != png::BitDepth::Eight
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "PNG must decode to 8-bit RGBA pixels",
            ));
        }
        let width = info.width;
        let height = info.height;
        if width == 0 || height == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "PNG must not be empty",
            ));
        }
        let stride = width as usize * 4;
        let length = stride
            .checked_mul(height as usize)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "PNG dimensions overflow"))?;
        let mut bgra = Vec::with_capacity(length);
        for pixel in rgba[..info.buffer_size()].as_chunks::<4>().0 {
            bgra.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
        if bgra.len() != length {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "PNG pixel data is truncated",
            ));
        }
        let frame = Self {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            },
            width,
            height,
            stride,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(bgra),
            capture_duration: std::time::Duration::ZERO,
            cpu_copy_count: 1,
        };
        frame.validate()?;
        Ok(frame)
    }

    /// Composites renderer-independent annotations at original physical-pixel
    /// coordinates, producing a new immutable frame suitable for export.
    pub fn composite_annotations(&self, document: &AnnotationDocument) -> io::Result<Self> {
        self.validate()?;
        if self.format != PixelFormat::Bgra8 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported pixel format",
            ));
        }
        // Capture frames are immutable Arc-backed buffers, so an empty document can share the
        // source pixels instead of copying an entire screenshot before export.
        if document.annotations().is_empty() {
            return Ok(self.clone());
        }
        let mut pixels = self.pixels.to_vec();
        for annotation in document.annotations() {
            draw_annotation(&mut pixels, self, annotation);
        }
        Ok(Self {
            bounds: self.bounds,
            width: self.width,
            height: self.height,
            stride: self.stride,
            format: self.format,
            pixels: Arc::from(pixels),
            capture_duration: self.capture_duration,
            cpu_copy_count: self.cpu_copy_count.saturating_add(1),
        })
    }

    /// Finds QR payloads in this frame without writing pixel data to disk.
    pub fn decode_qr_codes(&self) -> io::Result<Vec<String>> {
        self.validate()?;
        if self.format != PixelFormat::Bgra8 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported pixel format",
            ));
        }
        let width = usize::try_from(self.width)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "QR width overflow"))?;
        let height = usize::try_from(self.height)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "QR height overflow"))?;
        let mut image = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| {
            let pixel = &self.pixels[y * self.stride + x * 4..][..4];
            (u16::from(pixel[2]) * 77 + u16::from(pixel[1]) * 150 + u16::from(pixel[0]) * 29)
                .div_ceil(256) as u8
        });
        let mut codes = Vec::new();
        for grid in image.detect_grids() {
            if let Ok((_, content)) = grid.decode()
                && !codes.contains(&content)
            {
                codes.push(content);
            }
        }
        Ok(codes)
    }
}

fn draw_annotation(pixels: &mut [u8], frame: &CaptureFrame, annotation: &Annotation) {
    let color = rgba_bytes(annotation.style.stroke_rgba);
    let fill = annotation.style.fill_rgba.map(rgba_bytes);
    let radius = annotation.stroke_width().div_ceil(2) as i32;
    match annotation.kind {
        AnnotationKind::Watermark {
            origin,
            ref content,
        } => draw_text_annotation(
            pixels,
            frame,
            origin,
            content,
            color,
            annotation.text_font_size(),
        ),
        AnnotationKind::Text {
            origin,
            ref content,
        } => draw_text_annotation(
            pixels,
            frame,
            origin,
            content,
            color,
            annotation.text_font_size(),
        ),
        AnnotationKind::Number { center, value } => {
            draw_number_marker(pixels, frame, center, value, color)
        }
        AnnotationKind::Blur { bounds } => blur_rect(pixels, frame, bounds),
        AnnotationKind::Mosaic { bounds } => mosaic_rect(pixels, frame, bounds),
        AnnotationKind::Highlight { bounds } => fill_rect(pixels, frame, bounds, color),
        AnnotationKind::Rectangle { bounds } => {
            if let Some(fill) = fill {
                fill_rect(pixels, frame, bounds, fill);
            }
            draw_rect(pixels, frame, bounds, color, radius);
        }
        AnnotationKind::Ellipse { bounds } => {
            draw_ellipse(pixels, frame, bounds, color, fill, radius);
        }
        AnnotationKind::Line { start, end } => draw_line(pixels, frame, start, end, color, radius),
        AnnotationKind::Arrow { start, end } => {
            draw_line(pixels, frame, start, end, color, radius);
            draw_arrow_head(pixels, frame, start, end, color, radius);
        }
        AnnotationKind::Freehand { ref points } => {
            for segment in points.windows(2) {
                draw_line(pixels, frame, segment[0], segment[1], color, radius);
            }
        }
    }
}

fn draw_text_annotation(
    pixels: &mut [u8],
    frame: &CaptureFrame,
    origin: PhysicalPoint,
    content: &str,
    color: [u8; 4],
    font_size: u32,
) {
    let content = normalized_text_annotation_content(content);
    if content.is_empty() {
        return;
    }
    let font_size = font_size.clamp(1, 96) as f32;
    let Ok(handle) =
        SystemSource::new().select_best_match(&[FamilyName::SansSerif], &Properties::new())
    else {
        return;
    };
    let Ok(font) = handle.load() else {
        return;
    };
    let mut pen_x = origin.x as f32;
    for character in content.chars() {
        let Some(glyph) = font.glyph_for_char(character) else {
            pen_x += flash_shot_domain::domain::annotation::TEXT_ANNOTATION_ADVANCE as f32;
            continue;
        };
        let Ok(bounds) = font.raster_bounds(
            glyph,
            font_size,
            Transform2F::default(),
            HintingOptions::None,
            RasterizationOptions::GrayscaleAa,
        ) else {
            continue;
        };
        let mut canvas = Canvas::new(bounds.size(), Format::A8);
        if font
            .rasterize_glyph(
                &mut canvas,
                glyph,
                font_size,
                Transform2F::from_translation(-bounds.origin().to_f32()),
                HintingOptions::None,
                RasterizationOptions::GrayscaleAa,
            )
            .is_ok()
        {
            for y in 0..canvas.size.y() {
                for x in 0..canvas.size.x() {
                    let alpha = canvas.pixels[y as usize * canvas.stride + x as usize];
                    if alpha == 0 {
                        continue;
                    }
                    let mut glyph_color = color;
                    glyph_color[3] = (u16::from(color[3]) * u16::from(alpha) / 255) as u8;
                    blend_pixel(
                        pixels,
                        frame,
                        PhysicalPoint {
                            x: pen_x.round() as i32 + bounds.origin_x() + x,
                            y: origin.y + bounds.origin_y() + y,
                        },
                        glyph_color,
                    );
                }
            }
        }
        pen_x += font
            .advance(glyph)
            .map(|advance| advance.x() * font_size / font.metrics().units_per_em as f32)
            .unwrap_or(font_size * 2.0 / 3.0);
    }
}

fn draw_number_marker(
    pixels: &mut [u8],
    frame: &CaptureFrame,
    center: PhysicalPoint,
    value: u32,
    color: [u8; 4],
) {
    let radius = SEQUENCE_MARKER_RADIUS;
    draw_disc(pixels, frame, center, radius, color);
    let digits = value.to_string();
    let width = digits.len() as i32 * 4 - 1;
    let start_x = center.x - width / 2;
    for (index, digit) in digits.bytes().enumerate() {
        draw_bitmap_digit(
            pixels,
            frame,
            start_x + index as i32 * 4,
            center.y - 2,
            digit,
            [255, 255, 255, 255],
        );
    }
}

fn draw_bitmap_digit(
    pixels: &mut [u8],
    frame: &CaptureFrame,
    left: i32,
    top: i32,
    digit: u8,
    color: [u8; 4],
) {
    const DIGITS: [[u8; 5]; 10] = [
        [0b111, 0b101, 0b101, 0b101, 0b111],
        [0b010, 0b110, 0b010, 0b010, 0b111],
        [0b111, 0b001, 0b111, 0b100, 0b111],
        [0b111, 0b001, 0b111, 0b001, 0b111],
        [0b101, 0b101, 0b111, 0b001, 0b001],
        [0b111, 0b100, 0b111, 0b001, 0b111],
        [0b111, 0b100, 0b111, 0b101, 0b111],
        [0b111, 0b001, 0b010, 0b010, 0b010],
        [0b111, 0b101, 0b111, 0b101, 0b111],
        [0b111, 0b101, 0b111, 0b001, 0b111],
    ];
    let Some(rows) = digit
        .checked_sub(b'0')
        .and_then(|index| DIGITS.get(index as usize))
    else {
        return;
    };
    for (row, bits) in rows.iter().enumerate() {
        for column in 0..3 {
            if bits & (1 << (2 - column)) != 0 {
                blend_pixel(
                    pixels,
                    frame,
                    PhysicalPoint {
                        x: left + column,
                        y: top + row as i32,
                    },
                    color,
                );
            }
        }
    }
}

fn blur_rect(pixels: &mut [u8], frame: &CaptureFrame, bounds: PhysicalRect) {
    let left = bounds.left.max(frame.bounds.left);
    let top = bounds.top.max(frame.bounds.top);
    let right = bounds.right.min(frame.bounds.right);
    let bottom = bounds.bottom.min(frame.bounds.bottom);
    if left >= right || top >= bottom {
        return;
    }
    let source = pixels.to_vec();
    for y in top..bottom {
        for x in left..right {
            let sample_left = (x - BLUR_RADIUS).max(left);
            let sample_top = (y - BLUR_RADIUS).max(top);
            let sample_right = (x + BLUR_RADIUS + 1).min(right);
            let sample_bottom = (y + BLUR_RADIUS + 1).min(bottom);
            let mut totals = [0_u64; 4];
            let mut count = 0_u64;
            for sample_y in sample_top..sample_bottom {
                for sample_x in sample_left..sample_right {
                    let offset = frame_offset(frame, sample_x, sample_y);
                    for (channel, total) in totals.iter_mut().enumerate() {
                        *total += u64::from(source[offset + channel]);
                    }
                    count += 1;
                }
            }
            let offset = frame_offset(frame, x, y);
            let average = totals.map(|total| (total / count.max(1)) as u8);
            pixels[offset..offset + 4].copy_from_slice(&average);
        }
    }
}

fn mosaic_rect(pixels: &mut [u8], frame: &CaptureFrame, bounds: PhysicalRect) {
    let left = bounds.left.max(frame.bounds.left);
    let top = bounds.top.max(frame.bounds.top);
    let right = bounds.right.min(frame.bounds.right);
    let bottom = bounds.bottom.min(frame.bounds.bottom);
    if left >= right || top >= bottom {
        return;
    }
    let block_size = MOSAIC_BLOCK_SIZE as i32;
    for block_top in (top..bottom).step_by(MOSAIC_BLOCK_SIZE as usize) {
        for block_left in (left..right).step_by(MOSAIC_BLOCK_SIZE as usize) {
            let block_right = (block_left + block_size).min(right);
            let block_bottom = (block_top + block_size).min(bottom);
            let pixel_count =
                u32::try_from((block_right - block_left) * (block_bottom - block_top))
                    .unwrap_or(u32::MAX)
                    .max(1);
            let mut totals = [0_u64; 4];
            for y in block_top..block_bottom {
                for x in block_left..block_right {
                    let offset = frame_offset(frame, x, y);
                    for (channel, total) in totals.iter_mut().enumerate() {
                        *total += u64::from(pixels[offset + channel]);
                    }
                }
            }
            let average = totals.map(|total| (total / u64::from(pixel_count)) as u8);
            for y in block_top..block_bottom {
                for x in block_left..block_right {
                    let offset = frame_offset(frame, x, y);
                    pixels[offset..offset + 4].copy_from_slice(&average);
                }
            }
        }
    }
}

fn frame_offset(frame: &CaptureFrame, x: i32, y: i32) -> usize {
    (y - frame.bounds.top) as usize * frame.stride + (x - frame.bounds.left) as usize * 4
}

fn rgba_bytes(rgba: u32) -> [u8; 4] {
    rgba.to_be_bytes()
}

fn draw_rect(
    pixels: &mut [u8],
    frame: &CaptureFrame,
    bounds: PhysicalRect,
    color: [u8; 4],
    radius: i32,
) {
    draw_line(
        pixels,
        frame,
        PhysicalPoint {
            x: bounds.left,
            y: bounds.top,
        },
        PhysicalPoint {
            x: bounds.right,
            y: bounds.top,
        },
        color,
        radius,
    );
    draw_line(
        pixels,
        frame,
        PhysicalPoint {
            x: bounds.right,
            y: bounds.top,
        },
        PhysicalPoint {
            x: bounds.right,
            y: bounds.bottom,
        },
        color,
        radius,
    );
    draw_line(
        pixels,
        frame,
        PhysicalPoint {
            x: bounds.right,
            y: bounds.bottom,
        },
        PhysicalPoint {
            x: bounds.left,
            y: bounds.bottom,
        },
        color,
        radius,
    );
    draw_line(
        pixels,
        frame,
        PhysicalPoint {
            x: bounds.left,
            y: bounds.bottom,
        },
        PhysicalPoint {
            x: bounds.left,
            y: bounds.top,
        },
        color,
        radius,
    );
}

fn fill_rect(pixels: &mut [u8], frame: &CaptureFrame, bounds: PhysicalRect, color: [u8; 4]) {
    for y in bounds.top..bounds.bottom {
        for x in bounds.left..bounds.right {
            blend_pixel(pixels, frame, PhysicalPoint { x, y }, color);
        }
    }
}

fn draw_ellipse(
    pixels: &mut [u8],
    frame: &CaptureFrame,
    bounds: PhysicalRect,
    color: [u8; 4],
    fill: Option<[u8; 4]>,
    radius: i32,
) {
    let width = bounds.width() as f64;
    let height = bounds.height() as f64;
    if width == 0.0 || height == 0.0 {
        return;
    }
    let center_x = (f64::from(bounds.left) + f64::from(bounds.right)) / 2.0;
    let center_y = (f64::from(bounds.top) + f64::from(bounds.bottom)) / 2.0;
    let outer_x = width / 2.0 + f64::from(radius);
    let outer_y = height / 2.0 + f64::from(radius);
    let inner_x = (width / 2.0 - f64::from(radius)).max(0.0);
    let inner_y = (height / 2.0 - f64::from(radius)).max(0.0);
    for y in bounds.top.saturating_sub(radius)..=bounds.bottom.saturating_add(radius) {
        for x in bounds.left.saturating_sub(radius)..=bounds.right.saturating_add(radius) {
            let dx = f64::from(x) - center_x;
            let dy = f64::from(y) - center_y;
            let in_outer = (dx / outer_x).powi(2) + (dy / outer_y).powi(2) <= 1.0;
            if !in_outer {
                continue;
            }
            let in_inner = inner_x > 0.0
                && inner_y > 0.0
                && (dx / inner_x).powi(2) + (dy / inner_y).powi(2) < 1.0;
            if in_inner {
                if let Some(fill) = fill {
                    blend_pixel(pixels, frame, PhysicalPoint { x, y }, fill);
                }
            } else {
                blend_pixel(pixels, frame, PhysicalPoint { x, y }, color);
            }
        }
    }
}

fn draw_line(
    pixels: &mut [u8],
    frame: &CaptureFrame,
    start: PhysicalPoint,
    end: PhysicalPoint,
    color: [u8; 4],
    radius: i32,
) {
    let dx = end.x.saturating_sub(start.x).unsigned_abs();
    let dy = end.y.saturating_sub(start.y).unsigned_abs();
    let steps = dx.max(dy).max(1);
    for step in 0..=steps {
        let t = f64::from(step) / f64::from(steps);
        let x = (f64::from(start.x) + f64::from(end.x - start.x) * t).round() as i32;
        let y = (f64::from(start.y) + f64::from(end.y - start.y) * t).round() as i32;
        draw_disc(pixels, frame, PhysicalPoint { x, y }, radius, color);
    }
}

fn draw_arrow_head(
    pixels: &mut [u8],
    frame: &CaptureFrame,
    start: PhysicalPoint,
    end: PhysicalPoint,
    color: [u8; 4],
    radius: i32,
) {
    // Keep export geometry identical to the on-screen preview and draw both wings from the
    // logical endpoint, so reverse drags cannot accidentally point at the start.
    let size = f64::from(radius.max(3) * 4);
    let (left, right) = arrow_head_points(start, end, size);
    for point in [left, right].into_iter().flatten() {
        draw_line(pixels, frame, end, point, color, radius);
    }
}

fn draw_disc(
    pixels: &mut [u8],
    frame: &CaptureFrame,
    center: PhysicalPoint,
    radius: i32,
    color: [u8; 4],
) {
    for y in center.y.saturating_sub(radius)..=center.y.saturating_add(radius) {
        for x in center.x.saturating_sub(radius)..=center.x.saturating_add(radius) {
            let dx = i64::from(x) - i64::from(center.x);
            let dy = i64::from(y) - i64::from(center.y);
            if dx * dx + dy * dy <= i64::from(radius) * i64::from(radius) {
                blend_pixel(pixels, frame, PhysicalPoint { x, y }, color);
            }
        }
    }
}

fn blend_pixel(pixels: &mut [u8], frame: &CaptureFrame, point: PhysicalPoint, color: [u8; 4]) {
    let Some(offset) = pixel_offset(frame, point) else {
        return;
    };
    let alpha = u16::from(color[3]);
    let inverse = 255 - alpha;
    pixels[offset] =
        ((u16::from(color[2]) * alpha + u16::from(pixels[offset]) * inverse) / 255) as u8;
    pixels[offset + 1] =
        ((u16::from(color[1]) * alpha + u16::from(pixels[offset + 1]) * inverse) / 255) as u8;
    pixels[offset + 2] =
        ((u16::from(color[0]) * alpha + u16::from(pixels[offset + 2]) * inverse) / 255) as u8;
    pixels[offset + 3] = (alpha + u16::from(pixels[offset + 3]) * inverse / 255) as u8;
}

fn pixel_offset(frame: &CaptureFrame, point: PhysicalPoint) -> Option<usize> {
    let local = frame.bounds.translate_to_local(point)?;
    Some(local.y as usize * frame.stride + local.x as usize * 4)
}

impl CaptureFrame {
    pub fn crop(&self, selection: PhysicalRect) -> io::Result<Self> {
        self.validate()?;
        let left = selection.left.max(self.bounds.left);
        let top = selection.top.max(self.bounds.top);
        let right = selection.right.min(self.bounds.right);
        let bottom = selection.bottom.min(self.bounds.bottom);
        if left >= right || top >= bottom {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "selection does not intersect the capture frame",
            ));
        }

        let bounds = PhysicalRect {
            left,
            top,
            right,
            bottom,
        };
        let width = bounds.width();
        let height = bounds.height();
        let stride = width as usize * 4;
        // Preserve crop's tightly packed output contract for padded or inconsistent frames. A
        // valid full-frame crop can safely share the immutable source buffer.
        if bounds == self.bounds
            && width == self.width
            && height == self.height
            && self.stride == stride
        {
            return Ok(self.clone());
        }
        let mut pixels = vec![0_u8; stride * height as usize];
        let source_x = (left - self.bounds.left) as usize * 4;
        let source_y = (top - self.bounds.top) as usize;

        for row in 0..height as usize {
            let source_start = (source_y + row) * self.stride + source_x;
            let source_end = source_start + stride;
            let target_start = row * stride;
            pixels[target_start..target_start + stride]
                .copy_from_slice(&self.pixels[source_start..source_end]);
        }

        Ok(Self {
            bounds,
            width,
            height,
            stride,
            format: self.format,
            pixels: Arc::from(pixels),
            capture_duration: self.capture_duration,
            cpu_copy_count: self.cpu_copy_count + 1,
        })
    }

    /// Encodes the BGRA capture as PNG without materializing a second full-size image.
    /// The returned bytes stay in memory so Copy and Save share identical pixel output.
    pub fn encode_png(&self) -> io::Result<Vec<u8>> {
        let mut encoded = Vec::new();
        self.write_png(&mut encoded)?;
        Ok(encoded)
    }

    /// Writes the BGRA capture as PNG to a caller-owned stream using one reusable scanline.
    /// Keeping the sink generic lets file exports avoid retaining the complete encoded image.
    fn write_png<W: Write>(&self, output: W) -> io::Result<()> {
        self.validate()?;
        if self.format != PixelFormat::Bgra8 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported pixel format",
            ));
        }
        let row_bytes = usize::try_from(self.width)
            .ok()
            .and_then(|width| width.checked_mul(4))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "PNG row overflow"))?;
        let mut encoder = png::Encoder::new(output, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(png_error)?;
        let mut stream = writer.stream_writer().map_err(png_error)?;
        // Reuse one scanline while converting BGRA to RGBA. The stream writer compresses
        // rows incrementally, avoiding full-image color and compressed staging buffers.
        let mut rgba_row = vec![0_u8; row_bytes];
        for source_row in self.pixels.chunks_exact(self.stride) {
            let source_pixels = source_row[..row_bytes].as_chunks::<4>().0;
            let target_pixels = rgba_row.as_chunks_mut::<4>().0;
            for (source, target) in source_pixels.iter().zip(target_pixels.iter_mut()) {
                target.copy_from_slice(&[source[2], source[1], source[0], source[3]]);
            }
            stream.write_all(&rgba_row)?;
        }
        stream.finish().map_err(png_error)?;
        writer.finish().map_err(png_error)
    }

    pub fn save_png(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref();
        self.save_png_streaming(path)
    }

    /// Streams PNG bytes into the atomic temporary destination before replacing the final path.
    /// This keeps the source frame and only small encoder buffers live during a file save.
    fn save_png_streaming(&self, path: &Path) -> io::Result<()> {
        write_export_file(path, |file| {
            // Keep the PNG encoder's buffered streaming behavior without holding encoded bytes.
            let mut file = BufWriter::with_capacity(PNG_FILE_WRITE_BUFFER_SIZE, file);
            self.write_png(&mut file)?;
            file.flush()
        })
    }

    /// Saves PNG, JPEG, or WebP according to the path extension.
    /// JPEG drops alpha, while WebP keeps it; each encoder still writes atomically.
    pub fn save_image(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref();
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_else(|| "png".to_owned());
        let encoded = match extension.as_str() {
            "png" => return self.save_png(path),
            "jpg" | "jpeg" => self.encode_raster(::image::ImageFormat::Jpeg, false)?,
            "webp" => self.encode_raster(::image::ImageFormat::WebP, true)?,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "screenshot export must use .png, .jpg, .jpeg, or .webp",
                ));
            }
        };
        self.save_encoded(path, encoded)
    }

    fn rgba_pixels(&self) -> io::Result<Vec<u8>> {
        self.validate()?;
        if self.format != PixelFormat::Bgra8 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported pixel format",
            ));
        }
        let mut rgba = Vec::with_capacity(self.width as usize * self.height as usize * 4);
        for row in self.pixels.chunks_exact(self.stride) {
            for pixel in row[..self.width as usize * 4].as_chunks::<4>().0 {
                rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        }
        Ok(rgba)
    }

    fn encode_raster(
        &self,
        format: ::image::ImageFormat,
        preserve_alpha: bool,
    ) -> io::Result<Vec<u8>> {
        let rgba = self.rgba_pixels()?;
        let mut output = std::io::Cursor::new(Vec::new());
        if preserve_alpha {
            let image =
                ::image::RgbaImage::from_raw(self.width, self.height, rgba).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "screenshot pixels have an invalid size",
                    )
                })?;
            ::image::DynamicImage::ImageRgba8(image)
                .write_to(&mut output, format)
                .map_err(io::Error::other)?;
        } else {
            let rgb: Vec<u8> = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
                .collect();
            let image =
                ::image::RgbImage::from_raw(self.width, self.height, rgb).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "screenshot pixels have an invalid size",
                    )
                })?;
            ::image::DynamicImage::ImageRgb8(image)
                .write_to(&mut output, format)
                .map_err(io::Error::other)?;
        }
        Ok(output.into_inner())
    }

    fn save_encoded(&self, path: &Path, encoded: Vec<u8>) -> io::Result<()> {
        write_export_file(path, |file| file.write_all(&encoded))
    }
}

/// Replaces the destination with an encoded image while preserving the platform's atomicity rule.
#[cfg(windows)]
pub fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: both paths are valid NUL-terminated UTF-16 buffers for the duration of the call.
    if unsafe {
        MoveFileExW(
            source.as_ptr(),
            destination.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Replaces the destination with an encoded image while preserving the platform's atomicity rule.
#[cfg(not(windows))]
pub fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(source, destination)
}

fn png_error(error: png::EncodingError) -> io::Error {
    io::Error::other(error)
}

fn png_decode_error(error: png::DecodingError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flash_shot_domain::domain::annotation::{
        Annotation, AnnotationCommand, AnnotationDocument, AnnotationId, AnnotationKind,
        AnnotationStyle, CommandHistory,
    };
    use std::{
        io::{BufWriter, Cursor, Write},
        time::Duration,
    };

    #[derive(Debug, Default)]
    struct CountingWriter {
        bytes: Vec<u8>,
        write_calls: usize,
    }

    impl Write for CountingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.write_calls += 1;
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn test_frame() -> CaptureFrame {
        CaptureFrame {
            bounds: PhysicalRect {
                left: -2,
                top: 10,
                right: 1,
                bottom: 12,
            },
            width: 3,
            height: 2,
            stride: 12,
            format: PixelFormat::Bgra8,
            pixels: Arc::from([
                1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255, 13, 14, 15, 255, 16, 17,
                18, 255,
            ]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        }
    }

    #[test]
    fn crop_uses_virtual_desktop_physical_coordinates() {
        let cropped = test_frame()
            .crop(PhysicalRect {
                left: -1,
                top: 10,
                right: 1,
                bottom: 12,
            })
            .unwrap();

        assert_eq!(cropped.width, 2);
        assert_eq!(cropped.height, 2);
        assert_eq!(
            cropped.pixels.as_ref(),
            &[4, 5, 6, 255, 7, 8, 9, 255, 13, 14, 15, 255, 16, 17, 18, 255]
        );
        assert_eq!(cropped.cpu_copy_count, 2);
    }

    #[test]
    fn full_frame_crop_reuses_tightly_packed_immutable_pixels() {
        let frame = test_frame();
        let cropped = frame
            .crop(PhysicalRect {
                left: frame.bounds.left - 20,
                top: frame.bounds.top - 20,
                right: frame.bounds.right + 20,
                bottom: frame.bounds.bottom + 20,
            })
            .unwrap();

        assert_eq!(cropped.bounds, frame.bounds);
        assert_eq!(cropped.width, frame.width);
        assert_eq!(cropped.height, frame.height);
        assert_eq!(cropped.stride, frame.stride);
        assert_eq!(cropped.cpu_copy_count, frame.cpu_copy_count);
        assert!(Arc::ptr_eq(&cropped.pixels, &frame.pixels));
    }

    #[test]
    fn full_frame_crop_still_normalizes_padded_rows() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 2,
                bottom: 2,
            },
            width: 2,
            height: 2,
            stride: 12,
            format: PixelFormat::Bgra8,
            pixels: Arc::from([
                1, 2, 3, 255, 4, 5, 6, 255, 90, 91, 92, 93, 7, 8, 9, 255, 10, 11, 12, 255, 94, 95,
                96, 97,
            ]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };

        let cropped = frame.crop(frame.bounds).unwrap();

        assert_eq!(cropped.stride, 8);
        assert_eq!(
            cropped.pixels.as_ref(),
            &[1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
        );
        assert_eq!(cropped.cpu_copy_count, frame.cpu_copy_count + 1);
        assert!(!Arc::ptr_eq(&cropped.pixels, &frame.pixels));
    }

    #[test]
    fn png_converts_bgra_to_pixel_correct_rgba() {
        let frame = test_frame()
            .crop(PhysicalRect {
                left: -2,
                top: 10,
                right: -1,
                bottom: 11,
            })
            .unwrap();
        let encoded = frame.encode_png().unwrap();
        let decoder = png::Decoder::new(Cursor::new(encoded));
        let mut reader = decoder.read_info().unwrap();
        let mut output = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut output).unwrap();

        assert_eq!(info.width, 1);
        assert_eq!(info.height, 1);
        assert_eq!(&output[..info.buffer_size()], &[3, 2, 1, 255]);
    }

    #[test]
    fn png_streams_multiple_padded_rows_without_encoding_stride_bytes() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: -5,
                top: 7,
                right: -3,
                bottom: 9,
            },
            width: 2,
            height: 2,
            stride: 12,
            format: PixelFormat::Bgra8,
            pixels: Arc::from([
                1, 2, 3, 255, 4, 5, 6, 254, 90, 91, 92, 93, 7, 8, 9, 253, 10, 11, 12, 252, 94, 95,
                96, 97,
            ]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };

        let decoder = png::Decoder::new(Cursor::new(frame.encode_png().unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut output = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut output).unwrap();

        assert_eq!(info.width, 2);
        assert_eq!(info.height, 2);
        assert_eq!(
            &output[..info.buffer_size()],
            &[3, 2, 1, 255, 6, 5, 4, 254, 9, 8, 7, 253, 12, 11, 10, 252]
        );
    }

    #[test]
    fn streaming_png_matches_the_previous_encoder_pixels() {
        let frame = test_frame();
        let legacy_rgba = frame.rgba_pixels().unwrap();
        let mut legacy_png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut legacy_png, frame.width, frame.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&legacy_rgba)
                .unwrap();
        }

        let decode = |encoded: Vec<u8>| {
            let decoder = png::Decoder::new(Cursor::new(encoded));
            let mut reader = decoder.read_info().unwrap();
            let mut output = vec![0; reader.output_buffer_size().unwrap()];
            let info = reader.next_frame(&mut output).unwrap();
            output.truncate(info.buffer_size());
            output
        };

        assert_eq!(decode(frame.encode_png().unwrap()), decode(legacy_png));
    }

    #[test]
    fn buffered_png_sink_coalesces_encoder_chunk_writes_without_changing_bytes() {
        const WIDTH: u32 = 96;
        const HEIGHT: u32 = 96;
        let mut pixels = vec![0_u8; WIDTH as usize * HEIGHT as usize * 4];
        let mut state = 0x5A17_9C3D_u32;
        for pixel in pixels.as_chunks_mut::<4>().0 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            pixel.copy_from_slice(&state.to_le_bytes());
        }
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: WIDTH as i32,
                bottom: HEIGHT as i32,
            },
            width: WIDTH,
            height: HEIGHT,
            stride: WIDTH as usize * 4,
            format: PixelFormat::Bgra8,
            pixels: pixels.into(),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };

        let mut direct = CountingWriter::default();
        frame.write_png(&mut direct).unwrap();

        let mut buffered =
            BufWriter::with_capacity(PNG_FILE_WRITE_BUFFER_SIZE, CountingWriter::default());
        frame.write_png(&mut buffered).unwrap();
        buffered.flush().unwrap();
        let buffered = buffered.into_inner().unwrap();

        assert_eq!(buffered.bytes, direct.bytes);
        assert!(direct.write_calls > buffered.write_calls);
        assert_eq!(buffered.write_calls, 1);
    }

    #[test]
    fn save_png_replaces_destination_atomically() {
        let directory = std::env::temp_dir().join(format!(
            "flash-shot-image-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = directory.join("capture.png");
        fs::create_dir_all(&directory).unwrap();
        fs::write(&path, b"old capture").unwrap();
        let legacy = path.with_extension("png.tmp");
        fs::write(&legacy, b"unrelated temporary").unwrap();

        test_frame().save_png(&path).unwrap();

        assert!(fs::metadata(&path).unwrap().len() > 0);
        assert_ne!(fs::read(&path).unwrap(), b"old capture");
        assert_eq!(fs::read(&legacy).unwrap(), b"unrelated temporary");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn streaming_save_png_matches_in_memory_encoding() {
        let directory = std::env::temp_dir().join(format!(
            "flash-shot-image-streaming-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = directory.join("capture.png");
        fs::create_dir_all(&directory).unwrap();

        let frame = test_frame();
        frame.save_png(&path).unwrap();

        assert_eq!(fs::read(&path).unwrap(), frame.encode_png().unwrap());
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn streaming_save_png_removes_the_temporary_file_when_frame_validation_fails() {
        let directory = std::env::temp_dir().join(format!(
            "flash-shot-image-streaming-error-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let path = directory.join("capture.png");
        fs::create_dir_all(&directory).unwrap();

        let legacy = path.with_extension("png.tmp");
        fs::write(&legacy, b"unrelated temporary").unwrap();
        let mut frame = test_frame();
        frame.stride = 8;
        assert!(frame.save_png(&path).is_err());

        assert!(!path.exists());
        assert_eq!(fs::read(&legacy).unwrap(), b"unrelated temporary");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn save_image_encodes_jpeg_and_webp_from_bgra_pixels() {
        let directory = std::env::temp_dir().join(format!(
            "flash-shot-image-formats-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let jpeg = directory.join("capture.jpg");
        let webp = directory.join("capture.webp");

        fs::create_dir_all(&directory).unwrap();
        let jpeg_legacy = jpeg.with_extension("jpg.tmp");
        let webp_legacy = webp.with_extension("webp.tmp");
        fs::write(&jpeg_legacy, b"unrelated jpeg temporary").unwrap();
        fs::write(&webp_legacy, b"unrelated webp temporary").unwrap();
        fs::write(&jpeg, b"old jpeg").unwrap();
        fs::write(&webp, b"old webp").unwrap();

        test_frame().save_image(&jpeg).unwrap();
        test_frame().save_image(&webp).unwrap();

        let jpeg_bytes = fs::read(&jpeg).unwrap();
        let webp_bytes = fs::read(&webp).unwrap();
        assert!(jpeg_bytes.starts_with(&[0xFF, 0xD8]));
        assert_eq!(&webp_bytes[..4], b"RIFF");
        assert_eq!(&webp_bytes[8..12], b"WEBP");
        assert_eq!(fs::read(&jpeg_legacy).unwrap(), b"unrelated jpeg temporary");
        assert_eq!(fs::read(&webp_legacy).unwrap(), b"unrelated webp temporary");
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 4);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn image_exports_clean_owned_temporary_after_replacement_failure() {
        let directory = std::env::temp_dir().join(format!(
            "flash-shot-image-replace-failure-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        for extension in ["png", "jpg", "webp"] {
            let path = directory.join(format!("capture.{extension}"));
            let legacy = path.with_extension(format!("{extension}.tmp"));
            fs::create_dir(&path).unwrap();
            fs::write(path.join("preserve"), b"existing").unwrap();
            fs::write(&legacy, b"unrelated temporary").unwrap();
            assert!(test_frame().save_image(&path).is_err());
            assert_eq!(fs::read(path.join("preserve")).unwrap(), b"existing");
            assert_eq!(fs::read(&legacy).unwrap(), b"unrelated temporary");
            assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
            fs::remove_dir_all(&path).unwrap();
            test_frame().save_image(&path).unwrap();
            assert!(path.is_file());
            assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
            fs::remove_file(&path).unwrap();
            fs::remove_file(&legacy).unwrap();
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_image_exports_preserve_locked_destination_and_retry() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

        let directory = std::env::temp_dir().join(format!(
            "flash-shot-image-locked-export-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&directory).unwrap();
        let frame = test_frame();
        for extension in ["png", "jpg", "jpeg", "webp"] {
            let path = directory.join(format!("capture.{extension}"));
            let legacy = path.with_extension(format!("{extension}.tmp"));
            fs::write(&path, b"original destination").unwrap();
            fs::write(&legacy, b"unrelated temporary").unwrap();
            let locked = fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .open(&path)
                .unwrap();

            assert!(frame.save_image(&path).is_err(), "{extension}");
            assert_eq!(fs::read(&path).unwrap(), b"original destination");
            assert_eq!(fs::read(&legacy).unwrap(), b"unrelated temporary");
            assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);

            drop(locked);
            frame.save_image(&path).unwrap();
            let bytes = fs::read(&path).unwrap();
            if extension == "png" {
                let decoded = CaptureFrame::open_png(&path).unwrap();
                assert_eq!((decoded.width, decoded.height), (frame.width, frame.height));
                assert_eq!(bytes, frame.encode_png().unwrap());
            } else {
                let decoded = ::image::load_from_memory(&bytes).unwrap();
                assert_eq!(
                    (decoded.width(), decoded.height()),
                    (frame.width, frame.height)
                );
            }
            assert_eq!(fs::read(&legacy).unwrap(), b"unrelated temporary");
            assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);
            fs::remove_file(&path).unwrap();
            fs::remove_file(&legacy).unwrap();
        }
        fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn composite_uses_physical_coordinates_and_preserves_source_frame() {
        let frame = test_frame();
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        history
            .apply(
                &mut document,
                AnnotationCommand::Insert(Annotation {
                    id: AnnotationId::new(1),
                    kind: AnnotationKind::Line {
                        start: PhysicalPoint { x: -2, y: 10 },
                        end: PhysicalPoint { x: 0, y: 10 },
                    },
                    style: AnnotationStyle {
                        stroke_rgba: 0xFF0000FF,
                        stroke_width: 1,
                        fill_rgba: None,
                        text_font_size: 24,
                    },
                }),
            )
            .unwrap();

        let composited = frame.composite_annotations(&document).unwrap();

        assert_eq!(
            frame.pixel_at(PhysicalPoint { x: -2, y: 10 }).unwrap().red,
            3
        );
        assert_eq!(
            composited
                .pixel_at(PhysicalPoint { x: -2, y: 10 })
                .unwrap()
                .red,
            255
        );
        assert_eq!(composited.cpu_copy_count, frame.cpu_copy_count + 1);
    }

    #[test]
    fn empty_annotation_document_reuses_immutable_frame_pixels() {
        let frame = test_frame();
        let document = AnnotationDocument::new(frame.bounds).unwrap();

        let composited = frame.composite_annotations(&document).unwrap();

        assert_eq!(composited.bounds, frame.bounds);
        assert_eq!(composited.width, frame.width);
        assert_eq!(composited.height, frame.height);
        assert_eq!(composited.stride, frame.stride);
        assert_eq!(composited.cpu_copy_count, frame.cpu_copy_count);
        assert!(Arc::ptr_eq(&composited.pixels, &frame.pixels));
    }

    #[test]
    fn composite_blends_fill_then_draws_outline_and_clips_to_frame() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 8,
                bottom: 8,
            },
            width: 8,
            height: 8,
            stride: 32,
            format: PixelFormat::Bgra8,
            pixels: Arc::from([10, 10, 10, 255].repeat(64)),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        history
            .apply(
                &mut document,
                AnnotationCommand::Insert(Annotation {
                    id: AnnotationId::new(2),
                    kind: AnnotationKind::Rectangle {
                        bounds: PhysicalRect {
                            left: -2,
                            top: -2,
                            right: 7,
                            bottom: 7,
                        },
                    },
                    style: AnnotationStyle {
                        stroke_rgba: 0x0000FFFF,
                        fill_rgba: Some(0x00FF0080),
                        stroke_width: 1,
                        text_font_size: 24,
                    },
                }),
            )
            .unwrap();

        let composited = frame.composite_annotations(&document).unwrap();

        let interior = composited.pixel_at(PhysicalPoint { x: 4, y: 4 }).unwrap();
        assert_eq!(interior.green, 132);
        assert_eq!(interior.alpha, 255);
        let edge = composited.pixel_at(PhysicalPoint { x: 6, y: 4 }).unwrap();
        assert_eq!(edge.blue, 255);
    }

    #[test]
    fn composite_blends_highlight_as_a_filled_physical_pixel_rect() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 4,
                bottom: 4,
            },
            width: 4,
            height: 4,
            stride: 16,
            format: PixelFormat::Bgra8,
            pixels: Arc::from([20, 20, 20, 255].repeat(16)),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        history
            .apply(
                &mut document,
                AnnotationCommand::Insert(Annotation {
                    id: AnnotationId::new(6),
                    kind: AnnotationKind::Highlight {
                        bounds: PhysicalRect {
                            left: 1,
                            top: 1,
                            right: 3,
                            bottom: 3,
                        },
                    },
                    style: AnnotationStyle {
                        stroke_rgba: 0xFFCC0080,
                        fill_rgba: None,
                        stroke_width: 1,
                        text_font_size: 24,
                    },
                }),
            )
            .unwrap();

        let composited = frame.composite_annotations(&document).unwrap();
        let highlighted = composited.pixel_at(PhysicalPoint { x: 1, y: 1 }).unwrap();
        assert_eq!(
            (highlighted.red, highlighted.green, highlighted.blue),
            (137, 112, 9)
        );
        assert_eq!(
            composited
                .pixel_at(PhysicalPoint { x: 3, y: 3 })
                .unwrap()
                .red,
            20
        );
    }

    #[test]
    fn composite_pixelates_mosaic_rects_at_original_physical_pixels() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 12,
                bottom: 2,
            },
            width: 12,
            height: 2,
            stride: 48,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(
                (0_u8..24)
                    .flat_map(|value| {
                        [value, value.saturating_add(1), value.saturating_add(2), 255]
                    })
                    .collect::<Vec<_>>(),
            ),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        history
            .apply(
                &mut document,
                AnnotationCommand::Insert(Annotation {
                    id: AnnotationId::new(7),
                    kind: AnnotationKind::Mosaic {
                        bounds: PhysicalRect {
                            left: 1,
                            top: 0,
                            right: 12,
                            bottom: 2,
                        },
                    },
                    style: AnnotationStyle::default(),
                }),
            )
            .unwrap();

        let composited = frame.composite_annotations(&document).unwrap();
        assert_eq!(
            composited.pixel_at(PhysicalPoint { x: 0, y: 0 }),
            frame.pixel_at(PhysicalPoint { x: 0, y: 0 })
        );
        assert_eq!(
            composited.pixel_at(PhysicalPoint { x: 1, y: 0 }),
            composited.pixel_at(PhysicalPoint { x: 10, y: 1 })
        );
        assert_ne!(
            composited.pixel_at(PhysicalPoint { x: 1, y: 0 }),
            composited.pixel_at(PhysicalPoint { x: 11, y: 0 })
        );
    }

    #[test]
    fn composite_blurs_from_a_stable_region_snapshot() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 10,
                bottom: 1,
            },
            width: 10,
            height: 1,
            stride: 40,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(
                (0_u8..10)
                    .flat_map(|value| [0, 0, value.saturating_mul(20), 255])
                    .collect::<Vec<_>>(),
            ),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        history
            .apply(
                &mut document,
                AnnotationCommand::Insert(Annotation {
                    id: AnnotationId::new(8),
                    kind: AnnotationKind::Blur {
                        bounds: frame.bounds,
                    },
                    style: AnnotationStyle::default(),
                }),
            )
            .unwrap();

        let composited = frame.composite_annotations(&document).unwrap();
        assert_eq!(
            composited
                .pixel_at(PhysicalPoint { x: 0, y: 0 })
                .unwrap()
                .red,
            40
        );
        assert_eq!(
            composited
                .pixel_at(PhysicalPoint { x: 5, y: 0 })
                .unwrap()
                .red,
            100
        );
        assert_eq!(
            composited
                .pixel_at(PhysicalPoint { x: 9, y: 0 })
                .unwrap()
                .red,
            140
        );
    }

    #[test]
    fn composite_renders_ellipse_arrow_and_freehand_without_viewport_scaling() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 32,
                bottom: 32,
            },
            width: 32,
            height: 32,
            stride: 128,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(vec![0; 32 * 32 * 4]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        for (id, kind) in [
            (
                3,
                AnnotationKind::Ellipse {
                    bounds: PhysicalRect {
                        left: 2,
                        top: 2,
                        right: 12,
                        bottom: 12,
                    },
                },
            ),
            (
                4,
                AnnotationKind::Arrow {
                    start: PhysicalPoint { x: 15, y: 4 },
                    end: PhysicalPoint { x: 27, y: 12 },
                },
            ),
            (
                5,
                AnnotationKind::Freehand {
                    points: vec![
                        PhysicalPoint { x: 4, y: 20 },
                        PhysicalPoint { x: 12, y: 24 },
                        PhysicalPoint { x: 20, y: 20 },
                    ],
                },
            ),
        ] {
            history
                .apply(
                    &mut document,
                    AnnotationCommand::Insert(Annotation {
                        id: AnnotationId::new(id),
                        kind,
                        style: AnnotationStyle::default(),
                    }),
                )
                .unwrap();
        }

        let composited = frame.composite_annotations(&document).unwrap();

        assert_ne!(
            composited
                .pixel_at(PhysicalPoint { x: 7, y: 2 })
                .unwrap()
                .alpha,
            0
        );
        assert_ne!(
            composited
                .pixel_at(PhysicalPoint { x: 27, y: 12 })
                .unwrap()
                .alpha,
            0
        );
        assert_ne!(
            composited
                .pixel_at(PhysicalPoint { x: 12, y: 24 })
                .unwrap()
                .alpha,
            0
        );
    }

    #[test]
    fn composite_places_vertical_arrowheads_behind_the_endpoint() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 64,
                bottom: 64,
            },
            width: 64,
            height: 64,
            stride: 256,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(vec![0; 64 * 64 * 4]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        history
            .apply(
                &mut document,
                AnnotationCommand::Insert(Annotation {
                    id: AnnotationId::new(6),
                    kind: AnnotationKind::Arrow {
                        start: PhysicalPoint { x: 32, y: 10 },
                        end: PhysicalPoint { x: 32, y: 42 },
                    },
                    style: AnnotationStyle::default(),
                }),
            )
            .unwrap();

        let composited = frame.composite_annotations(&document).unwrap();

        assert_ne!(
            composited
                .pixel_at(PhysicalPoint { x: 38, y: 32 })
                .unwrap()
                .alpha,
            0
        );
        assert_eq!(
            composited
                .pixel_at(PhysicalPoint { x: 38, y: 52 })
                .unwrap()
                .alpha,
            0
        );
    }

    #[test]
    fn composite_renders_sequence_markers_in_original_image_pixels() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 64,
                bottom: 64,
            },
            width: 64,
            height: 64,
            stride: 256,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(vec![0; 64 * 64 * 4]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        history
            .apply(
                &mut document,
                AnnotationCommand::Insert(Annotation {
                    id: AnnotationId::new(9),
                    kind: AnnotationKind::Number {
                        center: PhysicalPoint { x: 32, y: 32 },
                        value: 12,
                    },
                    style: AnnotationStyle {
                        stroke_rgba: 0xFF0000FF,
                        fill_rgba: None,
                        stroke_width: 1,
                        text_font_size: 24,
                    },
                }),
            )
            .unwrap();

        let composited = frame.composite_annotations(&document).unwrap();
        let edge = composited.pixel_at(PhysicalPoint { x: 32, y: 18 }).unwrap();
        let digit = composited.pixel_at(PhysicalPoint { x: 30, y: 30 }).unwrap();
        assert_eq!(
            (edge.red, edge.green, edge.blue, edge.alpha),
            (255, 0, 0, 255)
        );
        assert_eq!(
            (digit.red, digit.green, digit.blue, digit.alpha),
            (255, 255, 255, 255)
        );
        assert_eq!(
            composited.pixel_at(PhysicalPoint { x: 32, y: 17 }),
            frame.pixel_at(PhysicalPoint { x: 32, y: 17 })
        );
    }

    #[test]
    fn composite_renders_text_with_system_font_at_original_pixels() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 96,
                bottom: 64,
            },
            width: 96,
            height: 64,
            stride: 384,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(vec![0; 96 * 64 * 4]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        history
            .apply(
                &mut document,
                AnnotationCommand::Insert(Annotation {
                    id: AnnotationId::new(10),
                    kind: AnnotationKind::Text {
                        origin: PhysicalPoint { x: 8, y: 8 },
                        content: "Text".to_owned(),
                    },
                    style: AnnotationStyle {
                        stroke_rgba: 0x00FF00FF,
                        fill_rgba: None,
                        stroke_width: 1,
                        text_font_size: 24,
                    },
                }),
            )
            .unwrap();

        let composited = frame.composite_annotations(&document).unwrap();
        assert!(
            composited
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[1] > 0)
        );
    }

    #[test]
    fn composite_uses_the_explicit_text_font_size() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 128,
                bottom: 96,
            },
            width: 128,
            height: 96,
            stride: 512,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(vec![0; 128 * 96 * 4]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        for (id, origin, font_size) in [
            (12, PhysicalPoint { x: 8, y: 60 }, 16),
            (13, PhysicalPoint { x: 72, y: 60 }, 48),
        ] {
            history
                .apply(
                    &mut document,
                    AnnotationCommand::Insert(Annotation {
                        id: AnnotationId::new(id),
                        kind: AnnotationKind::Text {
                            origin,
                            content: "M".to_owned(),
                        },
                        style: AnnotationStyle {
                            stroke_rgba: 0xFFFFFFFF,
                            fill_rgba: None,
                            stroke_width: 1,
                            text_font_size: font_size,
                        },
                    }),
                )
                .unwrap();
        }

        let composited = frame.composite_annotations(&document).unwrap();
        let small_height = nonzero_green_height(&composited, 0, 63).unwrap();
        let large_height = nonzero_green_height(&composited, 64, 127).unwrap();
        assert!(large_height > small_height);
    }

    fn nonzero_green_height(frame: &CaptureFrame, left: i32, right: i32) -> Option<i32> {
        let rows = (frame.bounds.top..frame.bounds.bottom).filter(|&y| {
            (left..right).any(|x| {
                frame
                    .pixel_at(PhysicalPoint { x, y })
                    .is_some_and(|pixel| pixel.green > 0)
            })
        });
        Some(rows.clone().max()? - rows.min()? + 1)
    }

    #[test]
    fn open_png_converts_rgba_into_editor_bgra_pixels() {
        let directory = std::env::temp_dir().join(format!(
            "flash-shot-open-png-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("image.png");
        let mut encoder = png::Encoder::new(fs::File::create(&path).unwrap(), 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[3, 2, 1, 255, 6, 5, 4, 128])
            .unwrap();

        let frame = CaptureFrame::open_png(&path).unwrap();
        assert_eq!((frame.width, frame.height, frame.stride), (2, 1, 8));
        assert_eq!(frame.pixels.as_ref(), &[1, 2, 3, 255, 4, 5, 6, 128]);
        assert_eq!(frame.bounds.right, 2);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn open_png_expands_rgb_pixels_with_an_opaque_alpha_channel() {
        let directory = std::env::temp_dir().join(format!(
            "flash-shot-open-rgb-png-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("image.png");
        let mut encoder = png::Encoder::new(fs::File::create(&path).unwrap(), 1, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[3, 2, 1])
            .unwrap();

        let frame = CaptureFrame::open_png(&path).unwrap();

        assert_eq!(frame.pixels.as_ref(), &[1, 2, 3, 255]);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn qr_decoder_returns_no_payload_for_an_ordinary_frame() {
        let frame = CaptureFrame {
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
            pixels: Arc::from([255; 16]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };

        assert!(frame.decode_qr_codes().unwrap().is_empty());
    }

    #[test]
    fn qr_decoder_reads_a_generated_code_from_bgra_pixels() {
        const SCALE: usize = 8;
        const QUIET_ZONE: usize = 4;
        let content = "https://flash-shot.local/qr";
        let code = qrcode::QrCode::new(content.as_bytes()).unwrap();
        let code_width = code.width();
        let width = (code_width + QUIET_ZONE * 2) * SCALE;
        let colors = code.to_colors();
        let mut pixels = vec![255; width * width * 4];
        for y in 0..code_width {
            for x in 0..code_width {
                if colors[y * code_width + x] != qrcode::Color::Dark {
                    continue;
                }
                for pixel_y in 0..SCALE {
                    for pixel_x in 0..SCALE {
                        let x = (x + QUIET_ZONE) * SCALE + pixel_x;
                        let y = (y + QUIET_ZONE) * SCALE + pixel_y;
                        let offset = (y * width + x) * 4;
                        pixels[offset..offset + 3].fill(0);
                    }
                }
            }
        }
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: width as i32,
            },
            width: width as u32,
            height: width as u32,
            stride: width * 4,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(pixels),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };

        assert_eq!(frame.decode_qr_codes().unwrap(), vec![content]);
    }

    #[test]
    fn composite_renders_a_watermark_at_original_pixels() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 128,
                bottom: 64,
            },
            width: 128,
            height: 64,
            stride: 512,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(vec![0; 128 * 64 * 4]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        history
            .apply(
                &mut document,
                AnnotationCommand::Insert(Annotation {
                    id: AnnotationId::new(11),
                    kind: AnnotationKind::Watermark {
                        origin: PhysicalPoint { x: 8, y: 8 },
                        content: "Confidential".to_owned(),
                    },
                    style: AnnotationStyle {
                        stroke_rgba: 0xFF0000FF,
                        fill_rgba: None,
                        stroke_width: 1,
                        text_font_size: 24,
                    },
                }),
            )
            .unwrap();

        let composited = frame.composite_annotations(&document).unwrap();
        assert!(
            composited
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[2] > 0)
        );
    }

    #[test]
    fn composite_export_keeps_text_watermark_and_two_arrow_directions_aligned() {
        const WIDTH: u32 = 160;
        const HEIGHT: u32 = 128;
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: WIDTH as i32,
                bottom: HEIGHT as i32,
            },
            width: WIDTH,
            height: HEIGHT,
            stride: WIDTH as usize * 4,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(vec![0; WIDTH as usize * HEIGHT as usize * 4]),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        let annotations = [
            Annotation {
                id: AnnotationId::new(30),
                kind: AnnotationKind::Text {
                    origin: PhysicalPoint { x: 8, y: 4 },
                    content: "Hello, 中文 😀\nignored".to_owned(),
                },
                style: AnnotationStyle {
                    stroke_rgba: 0x00FF00FF,
                    text_font_size: 32,
                    ..AnnotationStyle::default()
                },
            },
            Annotation {
                id: AnnotationId::new(31),
                kind: AnnotationKind::Watermark {
                    origin: PhysicalPoint { x: 8, y: 96 },
                    content: "Confidential".to_owned(),
                },
                style: AnnotationStyle {
                    stroke_rgba: 0xFF0000FF,
                    text_font_size: 24,
                    ..AnnotationStyle::default()
                },
            },
            Annotation {
                id: AnnotationId::new(32),
                kind: AnnotationKind::Arrow {
                    start: PhysicalPoint { x: 20, y: 48 },
                    end: PhysicalPoint { x: 80, y: 48 },
                },
                style: AnnotationStyle::default(),
            },
            Annotation {
                id: AnnotationId::new(33),
                kind: AnnotationKind::Arrow {
                    start: PhysicalPoint { x: 140, y: 80 },
                    end: PhysicalPoint { x: 100, y: 80 },
                },
                style: AnnotationStyle::default(),
            },
        ];
        for annotation in annotations {
            history
                .apply(&mut document, AnnotationCommand::Insert(annotation))
                .unwrap();
        }

        let composited = frame.composite_annotations(&document).unwrap();
        let has_pixel = |x: i32, y: i32| {
            composited
                .pixel_at(PhysicalPoint { x, y })
                .is_some_and(|pixel| pixel.alpha > 0)
        };
        assert!((0..64).any(|x| (0..40).any(|y| has_pixel(x, y))));
        assert!((0..64).any(|x| (88..128).any(|y| has_pixel(x, y))));
        // The first arrow points right: its wings are behind x=80, not behind its start.
        assert!(has_pixel(70, 42));
        assert!(has_pixel(70, 54));
        assert!(!has_pixel(30, 42));
        // The second arrow was dragged right-to-left and must point at its x=100 endpoint.
        assert!(has_pixel(110, 74));
        assert!(has_pixel(110, 86));
        assert!(!has_pixel(130, 74));

        let directory = std::env::temp_dir().join(format!(
            "flash-shot-annotation-export-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("annotated.png");
        composited.save_png(&path).unwrap();
        assert!(path.is_file());
        assert!(!path.with_extension("png.tmp").exists());

        let decoder = png::Decoder::new(BufReader::new(fs::File::open(&path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut output = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut output).unwrap();
        output.truncate(info.buffer_size());
        let expected: Vec<u8> = composited
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]])
            .collect();
        assert_eq!((info.width, info.height), (WIDTH, HEIGHT));
        assert_eq!(output, expected);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn composite_matches_the_multi_tool_golden_pixel_fingerprint() {
        let frame = CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: 0,
                right: 48,
                bottom: 36,
            },
            width: 48,
            height: 36,
            stride: 192,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(
                (0..36)
                    .flat_map(|y| {
                        (0..48).flat_map(move |x| {
                            [
                                (x * 3 + y) as u8,
                                (x + y * 5) as u8,
                                (x * 7 + y * 2) as u8,
                                255,
                            ]
                        })
                    })
                    .collect::<Vec<_>>(),
            ),
            capture_duration: Duration::ZERO,
            cpu_copy_count: 1,
        };
        let mut document = AnnotationDocument::new(frame.bounds).unwrap();
        let mut history = CommandHistory::default();
        let annotations = [
            Annotation {
                id: AnnotationId::new(20),
                kind: AnnotationKind::Rectangle {
                    bounds: PhysicalRect {
                        left: 2,
                        top: 2,
                        right: 22,
                        bottom: 18,
                    },
                },
                style: AnnotationStyle {
                    stroke_rgba: 0xFF3B30CC,
                    fill_rgba: Some(0xFF3B3044),
                    stroke_width: 2,
                    text_font_size: 24,
                },
            },
            Annotation {
                id: AnnotationId::new(21),
                kind: AnnotationKind::Ellipse {
                    bounds: PhysicalRect {
                        left: 18,
                        top: 5,
                        right: 40,
                        bottom: 25,
                    },
                },
                style: AnnotationStyle {
                    stroke_rgba: 0x007AFFFF,
                    fill_rgba: Some(0x007AFF55),
                    stroke_width: 2,
                    text_font_size: 24,
                },
            },
            Annotation {
                id: AnnotationId::new(22),
                kind: AnnotationKind::Arrow {
                    start: PhysicalPoint { x: 3, y: 31 },
                    end: PhysicalPoint { x: 43, y: 27 },
                },
                style: AnnotationStyle {
                    stroke_rgba: 0x34C759FF,
                    fill_rgba: None,
                    stroke_width: 2,
                    text_font_size: 24,
                },
            },
            Annotation {
                id: AnnotationId::new(23),
                kind: AnnotationKind::Freehand {
                    points: vec![
                        PhysicalPoint { x: 4, y: 22 },
                        PhysicalPoint { x: 11, y: 27 },
                        PhysicalPoint { x: 17, y: 22 },
                    ],
                },
                style: AnnotationStyle {
                    stroke_rgba: 0xAF52DEFF,
                    fill_rgba: None,
                    stroke_width: 2,
                    text_font_size: 24,
                },
            },
            Annotation {
                id: AnnotationId::new(24),
                kind: AnnotationKind::Highlight {
                    bounds: PhysicalRect {
                        left: 26,
                        top: 2,
                        right: 46,
                        bottom: 8,
                    },
                },
                style: AnnotationStyle {
                    stroke_rgba: 0xFFCC0066,
                    fill_rgba: None,
                    stroke_width: 1,
                    text_font_size: 24,
                },
            },
            Annotation {
                id: AnnotationId::new(25),
                kind: AnnotationKind::Mosaic {
                    bounds: PhysicalRect {
                        left: 28,
                        top: 26,
                        right: 47,
                        bottom: 35,
                    },
                },
                style: AnnotationStyle::default(),
            },
            Annotation {
                id: AnnotationId::new(26),
                kind: AnnotationKind::Blur {
                    bounds: PhysicalRect {
                        left: 1,
                        top: 29,
                        right: 17,
                        bottom: 35,
                    },
                },
                style: AnnotationStyle::default(),
            },
        ];
        for annotation in annotations {
            history
                .apply(&mut document, AnnotationCommand::Insert(annotation))
                .unwrap();
        }

        let composited = frame.composite_annotations(&document).unwrap();
        assert_eq!(fnv1a64(&composited.pixels), 338_323_085_988_053_068);
    }

    fn fnv1a64(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        })
    }
}
