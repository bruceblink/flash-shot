//! B4: fixed input and output oracles, independent of the overlap detector.

use super::{
    ManualScrollCapture, ManualScrollState, OverlapOptions, detect_vertical_overlap,
    stitch_vertical,
};
use crate::{
    domain::geometry::PhysicalRect,
    platform::capture::{CaptureFrame, PixelFormat},
};
use sha2::{Digest, Sha256};
use std::{io, sync::Arc, time::Duration};

fn frame(width: u32, height: u32, padding: usize, pixels: Vec<u8>) -> CaptureFrame {
    let row_bytes = width as usize * 4;
    let stride = row_bytes + padding;
    assert_eq!(pixels.len(), row_bytes * height as usize);
    let mut storage = Vec::with_capacity(stride * height as usize);
    for row in pixels.chunks_exact(row_bytes) {
        storage.extend_from_slice(row);
        storage.resize(storage.len() + padding, 0xa5);
    }
    CaptureFrame {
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
        pixels: Arc::from(storage),
        capture_duration: Duration::ZERO,
        cpu_copy_count: 1,
    }
}

fn gray_rows(values: &[u8], width: u32, padding: usize) -> CaptureFrame {
    let pixels = values
        .iter()
        .flat_map(|&v| (0..width).flat_map(move |_| [v, v, v, 255]))
        .collect();
    frame(width, values.len() as u32, padding, pixels)
}

fn sparse_page() -> [u8; 120] {
    let mut page = [255; 120];
    page[50] = 0;
    page[110] = 0;
    page
}

#[test]
fn b4_sparse_white_page_preserves_both_black_rows() {
    let page = sparse_page();
    let a = gray_rows(&page[..100], 1, 0);
    let b = gray_rows(&page[20..], 1, 0);
    let result = stitch_vertical(&[a, b], OverlapOptions::default()).unwrap();
    assert_eq!(result.overlaps, [80]);
    assert_eq!(result.frame.height, 120);
    assert_eq!(result.frame.pixels, gray_rows(&page, 1, 0).pixels);
}

#[test]
fn b4_blank_overlap_is_not_evidence_of_a_displacement() {
    let mut a = [255; 100];
    let mut b = [255; 100];
    a[0] = 0;
    b[99] = 0;
    let error = detect_vertical_overlap(
        &gray_rows(&a, 2, 0),
        &gray_rows(&b, 2, 0),
        OverlapOptions::default(),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("no reliable vertical overlap"));
}

#[test]
fn b4_repeating_pattern_has_multiple_informative_alignments() {
    let page: Vec<u8> = (0..130)
        .map(|y| if y % 20 < 10 { 0 } else { 255 })
        .collect();
    let a = gray_rows(&page[..100], 4, 0);
    let b = gray_rows(&page[30..], 4, 0);
    let error = detect_vertical_overlap(&a, &b, OverlapOptions::default()).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("ambiguous vertical overlap"));
}

#[test]
fn b4_unique_alignment_tolerates_bounded_channel_noise_and_preserves_source_rows() {
    let values = [
        10, 120, 210, 40, 170, 90, 250, 65, 135, 25, 200, 100, 150, 45, 220, 80,
    ];
    let a = gray_rows(&values[..10], 3, 0);
    let lower: Vec<_> = values[6..].iter().map(|v| v + 2).collect();
    let b = gray_rows(&lower, 3, 8);
    let result = stitch_vertical(
        &[a.clone(), b],
        OverlapOptions {
            minimum_rows: 3,
            max_mean_abs_difference: 6,
        },
    )
    .unwrap();
    let expected = [&values[..10], &lower[4..]].concat();
    assert_eq!(result.overlaps, [4]);
    assert_eq!(result.frame.height, 16);
    assert_eq!(result.frame.pixels, gray_rows(&expected, 3, 0).pixels);
    assert_eq!(&result.frame.pixels[..a.pixels.len()], a.pixels.as_ref());
}

#[test]
fn b4_nearly_stationary_viewport_cannot_prove_movement() {
    let upper = [
        20, 160, 40, 190, 80, 140, 30, 110, 50, 180, 70, 150, 100, 200, 90, 210, 60, 130,
    ];
    let lower: Vec<_> = upper.iter().map(|v| v + 1).collect();
    let error = detect_vertical_overlap(
        &gray_rows(&upper, 2, 0),
        &gray_rows(&lower, 2, 0),
        OverlapOptions::default(),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("indistinguishable from zero"));
}

#[test]
fn b4_low_contrast_rows_do_not_prove_alignment() {
    let a: Vec<_> = (0..100).map(|y| 100 + y % 10).collect();
    let b: Vec<_> = (5..105).map(|y| 100 + y % 10).collect();
    assert!(
        detect_vertical_overlap(
            &gray_rows(&a, 2, 0),
            &gray_rows(&b, 2, 0),
            OverlapOptions::default()
        )
        .is_err()
    );
}

#[test]
fn b4_displaced_single_pixel_is_not_hidden_by_white_background() {
    let page = sparse_page();
    let a = gray_rows(&page[..100], 128, 0);
    let mut b = gray_rows(&page[20..], 128, 0);
    // The shared black row is corrupted in one channel of one pixel.
    let offset = 30 * b.stride;
    Arc::make_mut(&mut b.pixels)[offset] = 255;
    assert!(detect_vertical_overlap(&a, &b, OverlapOptions::default()).is_err());
}

#[test]
fn b4_unchanged_visible_rows_ignore_stride_padding() {
    let a = gray_rows(&sparse_page()[..100], 2, 0);
    let b = gray_rows(&sparse_page()[..100], 2, 8);
    let error = detect_vertical_overlap(&a, &b, OverlapOptions::default()).unwrap_err();
    assert_eq!(error.to_string(), "scroll frame did not reveal new content");
}

#[test]
fn b4_rejected_frame_preserves_session_and_allows_retry() {
    let page = sparse_page();
    let mut capture = ManualScrollCapture::default();
    capture.begin(gray_rows(&page[..100], 1, 0)).unwrap();
    let mut blank = [255; 100];
    blank[99] = 0;
    assert!(
        capture
            .append(gray_rows(&blank, 1, 0), OverlapOptions::default())
            .is_err()
    );
    assert_eq!(capture.state(), ManualScrollState::Collecting);
    assert_eq!(capture.frame_count(), 1);
    assert!(!capture.can_finish());
    assert_eq!(
        capture
            .append(gray_rows(&page[20..], 1, 0), OverlapOptions::default())
            .unwrap(),
        80
    );
    let result = capture.finish(OverlapOptions::default()).unwrap();
    assert_eq!(result.frame.pixels, gray_rows(&page, 1, 0).pixels);
}

#[test]
fn b4_full_height_overlap_cannot_remove_entire_next_frame() {
    let values = [10, 120, 210, 40, 170, 90, 250, 65, 135, 25];
    let a = gray_rows(&values, 1, 0);
    let b = gray_rows(&values[6..], 1, 0);
    assert!(
        detect_vertical_overlap(
            &a,
            &b,
            OverlapOptions {
                minimum_rows: 3,
                max_mean_abs_difference: 0
            }
        )
        .is_err()
    );
}

// Lossless run-length representation of the two actual native PNGs from
// CI 48967829850, artifact 16614033080, scroll-roundtrip/screenshots.
// PNG SHA-256: initial 89e63cb25855902a5c8fe7ce26e27ae98f10d4b570d30306fd18ebd7068484f7;
// second 1c0c8eeac175b4cf3ac93a56ce5d86cb8994c7aef45a7b5559ae6e79b603fd17.
// Measured row/column lengths and color indices, not an algorithm-generated overlap.
fn historical_native_frame(second: bool) -> CaptureFrame {
    const PALETTE: [[u8; 4]; 12] = [
        [28, 78, 128, 255],
        [178, 58, 72, 255],
        [44, 138, 99, 255],
        [196, 123, 45, 255],
        [92, 63, 166, 255],
        [142, 90, 42, 255],
        [45, 114, 143, 255],
        [165, 63, 114, 255],
        [62, 140, 74, 255],
        [192, 79, 42, 255],
        [77, 93, 154, 255],
        [155, 106, 36, 255],
    ];
    const ROWS: [usize; 9] = [32, 48, 48, 48, 48, 48, 48, 48, 12];
    const COLS: [usize; 5] = [84, 128, 128, 128, 126];
    const FIRST: [[usize; 5]; 9] = [
        [0, 3, 6, 9, 0],
        [7, 10, 1, 4, 7],
        [2, 5, 8, 11, 2],
        [9, 0, 3, 6, 9],
        [4, 7, 10, 1, 4],
        [11, 2, 5, 8, 11],
        [6, 9, 0, 3, 6],
        [1, 4, 7, 10, 1],
        [8, 11, 2, 5, 8],
    ];
    const SECOND: [[usize; 5]; 9] = [
        [6, 9, 0, 3, 6],
        [1, 4, 7, 10, 1],
        [8, 11, 2, 5, 8],
        [3, 6, 9, 0, 3],
        [10, 1, 4, 7, 10],
        [5, 8, 11, 2, 5],
        [0, 3, 6, 9, 0],
        [7, 10, 1, 4, 7],
        [2, 5, 8, 11, 2],
    ];
    let indices = if second { SECOND } else { FIRST };
    let mut pixels = Vec::with_capacity(594 * 380 * 4);
    for (height, colors) in ROWS.into_iter().zip(indices) {
        let row: Vec<u8> = COLS
            .into_iter()
            .zip(colors)
            .flat_map(|(width, color)| PALETTE[color].repeat(width))
            .collect();
        for _ in 0..height {
            pixels.extend_from_slice(&row);
        }
    }
    frame(594, 380, 0, pixels)
}

#[test]
fn b4_historical_native_fixture_preserves_all_668_rows() {
    let a = historical_native_frame(false);
    let b = historical_native_frame(true);
    assert_eq!(
        format!("{:x}", Sha256::digest(&a.pixels)),
        "5bc6d6821e0d546aadde822c7a22459d2071252854dacfaec3099b3730d16204"
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(&b.pixels)),
        "88507ae01343f77dd9e7ef16a7d97280e97a9e745b439dce7563d082c846a791"
    );
    let result = stitch_vertical(&[a, b], OverlapOptions::default()).unwrap();
    assert_eq!(result.overlaps, [92]);
    assert_eq!((result.frame.width, result.frame.height), (594, 668));
    assert_eq!(
        format!("{:x}", Sha256::digest(&result.frame.pixels)),
        "03e311f3e366d1ce2ba55cd9c8167c83c9b7bb77e51f37915669f58373c8dc7d"
    );
}
