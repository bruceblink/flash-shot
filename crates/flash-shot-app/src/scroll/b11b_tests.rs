//! B11b: deterministic resource limits and cooperative cancellation.
use super::{
    ManualScrollCapture, ManualScrollState, OverlapOptions, ScanWork, ScrollBudget,
    ScrollCancellation, assemble_vertical_checked, detect_vertical_overlap_checked,
    is_scroll_limit,
};
use crate::{
    domain::geometry::PhysicalRect,
    platform::capture::{CaptureFrame, PixelFormat},
};
use std::{io, sync::Arc, thread, time::Duration};

fn frame(top: u32, height: u32, padding: usize) -> CaptureFrame {
    let width = 4;
    let stride = width as usize * 4 + padding;
    let mut pixels = Vec::new();
    for y in top..top + height {
        for x in 0..width {
            pixels.extend_from_slice(&[
                ((y * 31 + x * 13) % 239) as u8,
                ((y * 73 + x * 17) % 239) as u8,
                ((y * 101 + x * 29) % 239) as u8,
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
        capture_duration: Duration::ZERO,
        cpu_copy_count: 1,
    }
}

fn options() -> OverlapOptions {
    OverlapOptions {
        minimum_rows: 3,
        max_mean_abs_difference: 0,
    }
}
fn budget() -> ScrollBudget {
    ScrollBudget {
        frame_bytes: 1000,
        input_bytes: 1000,
        output_bytes: 1000,
        frames: 8,
        dimension: 100,
        scan_bytes: 1_000_000,
        rescan_bytes: 2_000_000,
    }
}

#[test]
fn b11b_frame_limit_counts_actual_stride_and_rejects_before_claim() {
    let mut capture = ManualScrollCapture::with_budget(ScrollBudget {
        frame_bytes: 160,
        ..budget()
    });
    let err = capture.begin(frame(0, 10, 4)).unwrap_err();
    assert!(is_scroll_limit(&err));
    assert_eq!(capture.state(), ManualScrollState::Idle);
    capture.begin(frame(0, 10, 0)).unwrap();
    let err = capture
        .prepare_append(frame(6, 10, 4), options())
        .unwrap_err();
    assert!(is_scroll_limit(&err));
    assert_eq!(capture.retained_bytes, 160);
    assert_eq!(capture.frame_count(), 1);
    assert!(!capture.append_pending());
}

#[test]
fn b11b_frame_and_retained_input_limits_preserve_finishable_session() {
    for limits in [
        ScrollBudget {
            frames: 2,
            ..budget()
        },
        ScrollBudget {
            input_bytes: 320,
            ..budget()
        },
    ] {
        let mut capture = ManualScrollCapture::with_budget(limits);
        capture.begin(frame(0, 10, 0)).unwrap();
        capture.check_next_viewport(4, 10).unwrap();
        capture.append(frame(6, 10, 0), options()).unwrap();
        assert!(is_scroll_limit(
            &capture.check_next_viewport(4, 10).unwrap_err()
        ));
        assert!(is_scroll_limit(
            &capture.append(frame(12, 10, 0), options()).unwrap_err()
        ));
        assert_eq!(capture.retained_bytes, 320);
        assert_eq!(capture.frame_count(), 2);
        assert_eq!(capture.output_height, 16);
        assert!(capture.can_finish());
        assert_eq!(
            capture.finish(options()).unwrap().frame.pixels,
            frame(0, 16, 0).pixels
        );
    }
}

#[test]
fn b11b_output_limits_are_checked_after_exact_join_before_commit() {
    for limits in [
        ScrollBudget {
            output_bytes: 16 * 18,
            ..budget()
        },
        ScrollBudget {
            dimension: 18,
            ..budget()
        },
    ] {
        let mut capture = ManualScrollCapture::with_budget(limits);
        capture.begin(frame(0, 10, 0)).unwrap();
        capture.append(frame(6, 10, 0), options()).unwrap();
        let work = capture.prepare_append(frame(12, 10, 0), options()).unwrap();
        let err = capture.commit_append(work.check()).unwrap_err();
        assert!(is_scroll_limit(&err));
        assert_eq!(
            (
                capture.frame_count(),
                capture.retained_bytes,
                capture.output_height
            ),
            (2, 320, 16)
        );
        assert!(!capture.append_pending());
        assert!(capture.can_finish());
        // A smaller positive displacement still fits the exact output cap.
        assert_eq!(capture.append(frame(8, 10, 0), options()).unwrap(), 8);
        assert_eq!(
            capture.finish(options()).unwrap().frame.pixels,
            frame(0, 18, 0).pixels
        );
    }
}

#[test]
fn b11b_scan_budget_cannot_return_partial_or_unchecked_alignment() {
    let a = frame(0, 10, 0);
    let b = frame(6, 10, 0);
    let cancellation = ScrollCancellation::default();
    let mut work = ScanWork {
        cancellation: &cancellation,
        remaining: u64::MAX,
    };
    assert_eq!(
        detect_vertical_overlap_checked(&a, &b, options(), &mut work).unwrap(),
        4
    );
    let used = u64::MAX - work.remaining;
    assert!(used > 1);
    // Exact measured work boundary, including search after the correct candidate.
    let mut work = ScanWork {
        cancellation: &cancellation,
        remaining: used - 1,
    };
    assert!(is_scroll_limit(
        &detect_vertical_overlap_checked(&a, &b, options(), &mut work).unwrap_err()
    ));
    let mut capture = ManualScrollCapture::with_budget(ScrollBudget {
        scan_bytes: used - 1,
        ..budget()
    });
    capture.begin(a).unwrap();
    assert!(is_scroll_limit(&capture.append(b, options()).unwrap_err()));
    assert_eq!(capture.frame_count(), 1);
    assert!(!capture.append_pending());
    assert_eq!(capture.output_height, 10);
}

#[test]
fn b11b_cancel_and_drop_signal_pending_workers_and_release_pixel_storage() {
    for explicit in [false, true] {
        let mut capture = ManualScrollCapture::default();
        let first = frame(0, 10, 0);
        let weak_first = Arc::downgrade(&first.pixels);
        let next = frame(6, 10, 0);
        let weak_next = Arc::downgrade(&next.pixels);
        capture.begin(first).unwrap();
        let job = capture.prepare_append(next, options()).unwrap();
        let token = job.cancellation.clone();
        if explicit {
            capture.cancel().unwrap();
        }
        drop(capture);
        assert_eq!(
            token.check().unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        let checked = thread::spawn(move || job.check()).join().unwrap();
        assert_eq!(
            checked.result.unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(weak_first.upgrade().is_none());
        assert!(weak_next.upgrade().is_none());
    }
}

#[test]
fn b11b_cancelled_finish_and_scan_checkpoints_fail_closed() {
    let mut capture = ManualScrollCapture::default();
    capture.begin(frame(0, 10, 0)).unwrap();
    capture.append(frame(6, 10, 0), options()).unwrap();
    let finish = capture.begin_finish().unwrap();
    let cancellation = finish.cancellation();
    let mut work = ScanWork {
        cancellation: &cancellation,
        remaining: 100,
    };
    work.charge(16, 1).unwrap();
    capture.cancel().unwrap();
    assert_eq!(
        work.charge(16, 1).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(
        finish.stitch(options()).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(capture.retained_bytes, 0);
    assert_eq!(capture.output_height, 0);
}

#[test]
fn b11b_finish_rejection_is_recoverable_without_losing_accepted_rows() {
    let mut capture = ManualScrollCapture::with_budget(budget());
    capture.begin(frame(0, 10, 0)).unwrap();
    capture.append(frame(6, 10, 0), options()).unwrap();
    let finish = capture.begin_finish().unwrap();
    let err = assemble_vertical_checked(
        &finish.frames,
        vec![4],
        ScrollBudget {
            output_bytes: 255,
            ..budget()
        },
        &finish.cancellation,
    )
    .unwrap_err();
    assert!(is_scroll_limit(&err));
    drop(finish);
    capture.retry_finish(&err).unwrap();
    assert!(capture.can_finish());
    assert_eq!(capture.frame_count(), 2);
    assert_eq!(
        capture.finish(options()).unwrap().frame.pixels,
        frame(0, 16, 0).pixels
    );
}

#[test]
fn b11b_full_rescan_has_per_pair_and_aggregate_limits() {
    let frames = [frame(0, 10, 0), frame(6, 10, 0), frame(12, 10, 0)];
    let cancellation = ScrollCancellation::default();
    let mut charges = Vec::new();
    for pair in frames.windows(2) {
        let mut work = ScanWork {
            cancellation: &cancellation,
            remaining: u64::MAX,
        };
        assert_eq!(
            detect_vertical_overlap_checked(&pair[0], &pair[1], options(), &mut work).unwrap(),
            4
        );
        charges.push(u64::MAX - work.remaining);
    }
    let pair_max = *charges.iter().max().unwrap();
    let total: u64 = charges.iter().sum();
    let exact = ScrollBudget {
        scan_bytes: pair_max,
        rescan_bytes: total,
        ..budget()
    };
    let stitched =
        super::stitch_vertical_checked(&frames, options(), exact, &cancellation).unwrap();
    assert_eq!(stitched.frame.pixels, frame(0, 22, 0).pixels);
    for limits in [
        ScrollBudget {
            rescan_bytes: total - 1,
            ..exact
        },
        ScrollBudget {
            scan_bytes: pair_max - 1,
            ..exact
        },
    ] {
        assert!(is_scroll_limit(
            &super::stitch_vertical_checked(&frames, options(), limits, &cancellation).unwrap_err()
        ));
    }
}
