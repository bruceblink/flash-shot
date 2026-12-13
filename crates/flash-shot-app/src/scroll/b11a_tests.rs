//! B11a: immutable background append identity and exact checked assembly.

use super::{
    ManualScrollCapture, ManualScrollState, OverlapOptions, assemble_vertical, stitch_vertical,
};
use crate::{
    domain::geometry::PhysicalRect,
    platform::capture::{CaptureFrame, PixelFormat},
};
use std::{io, sync::Arc, thread, time::Duration};

fn options() -> OverlapOptions {
    OverlapOptions {
        minimum_rows: 3,
        max_mean_abs_difference: 0,
    }
}

fn frame(top: u32, height: u32, padding: usize, noise: u8) -> CaptureFrame {
    let width = 4_u32;
    let row_bytes = width as usize * 4;
    let stride = row_bytes + padding;
    let mut pixels = Vec::new();
    for y in top..top + height {
        for x in 0..width {
            pixels.extend_from_slice(&[
                ((y * 31 + x * 13) % 239) as u8 + noise,
                ((y * 73 + x * 17) % 239) as u8 + noise,
                ((y * 101 + x * 29) % 239) as u8 + noise,
                255,
            ]);
        }
        pixels.resize(pixels.len() + padding, 0x85);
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
        pixels: pixels.into(),
        capture_duration: Duration::from_millis(u64::from(top)),
        cpu_copy_count: 1,
    }
}

#[test]
fn b11a_worker_checks_without_mutating_and_commit_reuses_verified_joins() {
    let mut capture = ManualScrollCapture::default();
    capture.begin(frame(0, 10, 0, 0)).unwrap();
    let request = capture
        .prepare_append(frame(6, 10, 8, 0), options())
        .unwrap();
    assert_eq!(capture.frame_count(), 1);
    assert!(capture.append_pending());
    assert!(!capture.can_finish());
    assert_eq!(
        capture
            .prepare_append(frame(6, 10, 0, 0), options())
            .unwrap_err()
            .kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(
        capture.begin_finish().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );

    let checked = thread::spawn(move || request.check()).join().unwrap();
    assert!(capture.owns_append(&checked));
    assert_eq!(capture.frame_count(), 1);
    assert_eq!(capture.commit_append(checked).unwrap(), 4);
    assert_eq!(capture.frame_count(), 2);
    assert!(!capture.append_pending());
    assert!(capture.can_finish());
    capture.append(frame(12, 10, 4, 0), options()).unwrap();

    let finish = capture.begin_finish().unwrap();
    assert_eq!(finish.joins.len(), 2);
    assert!(
        finish
            .joins
            .iter()
            .all(|join| join.rows == 4 && join.options == options())
    );
    let result = thread::spawn(move || finish.stitch(options()))
        .join()
        .unwrap()
        .unwrap();
    assert_eq!(result.overlaps, [4, 4]);
    assert_eq!(result.frame.height, 22);
    assert_eq!(result.frame.pixels, frame(0, 22, 0, 0).pixels);
    assert_eq!(result.frame.capture_duration, Duration::from_millis(12));
    assert_eq!(result.frame.cpu_copy_count, 4);
    capture.finish_succeeded().unwrap();
}

#[test]
fn b11a_cancelled_worker_cannot_mutate_new_session_or_release_its_lease() {
    let mut capture = ManualScrollCapture::default();
    let first = frame(0, 10, 0, 0);
    let weak = Arc::downgrade(&first.pixels);
    capture.begin(first).unwrap();
    let old = capture
        .prepare_append(frame(6, 10, 0, 0), options())
        .unwrap();
    capture.cancel().unwrap();
    assert_eq!(capture.frame_count(), 0);
    assert!(!capture.append_pending());
    // Worker alone keeps its immutable predecessor alive until it returns.
    assert!(weak.upgrade().is_some());
    capture.reset().unwrap();
    capture.begin(frame(0, 10, 0, 0)).unwrap();
    let next = capture
        .prepare_append(frame(5, 10, 0, 0), options())
        .unwrap();

    let old_result = thread::spawn(move || old.check()).join().unwrap();
    assert!(weak.upgrade().is_none());
    assert!(!capture.owns_append(&old_result));
    assert!(capture.commit_append(old_result).is_err());
    assert_eq!(capture.frame_count(), 1);
    assert_eq!(capture.failure(), None);
    assert!(capture.append_pending());
    assert_eq!(capture.commit_append(next.check()).unwrap(), 5);
    assert_eq!(
        capture.finish(options()).unwrap().frame.pixels,
        frame(0, 15, 0, 0).pixels
    );
}

#[test]
fn b11a_failed_match_preserves_accepted_frames_and_can_retry_or_finish() {
    let mut capture = ManualScrollCapture::default();
    capture.begin(frame(0, 10, 0, 0)).unwrap();
    capture.append(frame(6, 10, 0, 0), options()).unwrap();
    let request = capture
        .prepare_append(frame(70, 10, 0, 0), options())
        .unwrap();
    assert!(!capture.can_finish());
    assert!(capture.commit_append(request.check()).is_err());
    assert_eq!(capture.state(), ManualScrollState::Collecting);
    assert_eq!(capture.frame_count(), 2);
    assert_eq!(capture.joins.len(), 1);
    assert!(capture.failure().is_some());
    assert!(capture.can_finish());
    assert!(!capture.append_pending());
    let request = capture
        .prepare_append(frame(12, 10, 0, 0), options())
        .unwrap();
    assert_eq!(capture.commit_append(request.check()).unwrap(), 4);
    assert_eq!(capture.failure(), None);
    assert_eq!(
        capture.finish(options()).unwrap().frame.pixels,
        frame(0, 22, 0, 0).pixels
    );
}

#[test]
fn b11a_foreign_failed_completion_does_not_clear_current_lease() {
    let mut first = ManualScrollCapture::default();
    let mut second = ManualScrollCapture::default();
    first.begin(frame(0, 10, 0, 0)).unwrap();
    second.begin(frame(0, 10, 0, 0)).unwrap();
    let foreign = first
        .prepare_append(frame(70, 10, 0, 0), options())
        .unwrap()
        .check();
    let current = second
        .prepare_append(frame(6, 10, 0, 0), options())
        .unwrap()
        .check();
    assert!(!second.owns_append(&foreign));
    assert!(second.commit_append(foreign).is_err());
    assert_eq!(second.failure(), None);
    assert!(second.owns_append(&current));
    assert_eq!(second.commit_append(current).unwrap(), 4);
}

#[test]
fn b11a_changed_finish_options_revalidate_previously_tolerated_noise() {
    let tolerant = OverlapOptions {
        minimum_rows: 3,
        max_mean_abs_difference: 2,
    };
    let mut capture = ManualScrollCapture::default();
    capture.begin(frame(0, 10, 0, 0)).unwrap();
    assert_eq!(capture.append(frame(6, 10, 0, 1), tolerant).unwrap(), 4);
    let finish = capture.begin_finish().unwrap();
    assert_eq!(finish.joins[0].options, tolerant);
    assert!(
        finish.stitch(options()).is_err(),
        "stricter Finish must not trust a weaker cached join"
    );
}

#[test]
fn b11a_private_assembly_rejects_invalid_join_geometry_before_output() {
    let frames = [frame(0, 10, 0, 0), frame(6, 10, 8, 0)];
    for joins in [vec![], vec![0], vec![10], vec![11], vec![4, 4]] {
        assert!(assemble_vertical(&frames, joins).is_err());
    }
    let cached = assemble_vertical(&frames, vec![4]).unwrap();
    let rescanned = stitch_vertical(&frames, options()).unwrap();
    assert_eq!(cached.frame.pixels, rescanned.frame.pixels);
    assert_eq!(cached.frame.pixels, frame(0, 16, 0, 0).pixels);
    assert_eq!(cached.overlaps, rescanned.overlaps);
}
