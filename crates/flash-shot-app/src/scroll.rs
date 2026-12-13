//! Pure physical-pixel overlap detection and vertical screenshot stitching.

use std::{io, sync::Arc};

use crate::{
    domain::geometry::PhysicalRect,
    platform::capture::{CaptureFrame, PixelFormat},
};

/// Matching limits for adjacent frames in a manual vertical scrolling session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OverlapOptions {
    /// Minimum number of shared rows that proves two frames belong together.
    pub minimum_rows: u32,
    /// Allowed absolute difference per visible channel byte in shared rows.
    /// The legacy field name is retained; the local bound also bounds the mean.
    /// A whole-frame average alone can hide mismatched sparse content.
    pub max_mean_abs_difference: u8,
}

impl Default for OverlapOptions {
    fn default() -> Self {
        Self {
            minimum_rows: 16,
            max_mean_abs_difference: 6,
        }
    }
}

/// A stitched physical-pixel frame and the overlap removed before each appended frame.
#[derive(Clone, Debug)]
pub struct StitchedCapture {
    pub frame: CaptureFrame,
    pub overlaps: Vec<u32>,
}

/// Explicit lifecycle for user-driven manual scroll capture.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ManualScrollState {
    #[default]
    Idle,
    Collecting,
    /// The collected frames are being stitched away from the UI thread.
    Finishing,
    Completed,
    Cancelled,
    Failed,
}

/// One immutable, background-safe append request. Its identity is valid
/// only for the collecting session that created it.
#[derive(Debug)]
pub struct ManualScrollAppend {
    lease: Arc<()>,
    previous: CaptureFrame,
    next: CaptureFrame,
    options: OverlapOptions,
}

/// An opaque checked result; callers cannot manufacture a successful join.
#[derive(Debug)]
pub struct CheckedScrollAppend {
    lease: Arc<()>,
    result: io::Result<(CaptureFrame, VerifiedOverlap)>,
}

#[derive(Clone, Copy, Debug)]
struct VerifiedOverlap {
    rows: u32,
    options: OverlapOptions,
}

impl ManualScrollAppend {
    pub fn check(self) -> CheckedScrollAppend {
        let result =
            detect_vertical_overlap(&self.previous, &self.next, self.options).map(|rows| {
                (
                    self.next,
                    VerifiedOverlap {
                        rows,
                        options: self.options,
                    },
                )
            });
        CheckedScrollAppend {
            lease: self.lease,
            result,
        }
    }
}

/// Owns the immutable viewports and checked joins claimed by Finish.
#[derive(Debug)]
pub struct ManualScrollFinish {
    frames: Vec<CaptureFrame>,
    joins: Vec<VerifiedOverlap>,
}

impl ManualScrollFinish {
    /// Reuse only joins checked with these exact options. A caller changing
    /// options must revalidate the sequence, never reuse weaker evidence.
    pub fn stitch(self, options: OverlapOptions) -> io::Result<StitchedCapture> {
        if self.joins.iter().any(|join| join.options != options) {
            return stitch_vertical(&self.frames, options);
        }
        let mut overlaps = Vec::new();
        overlaps
            .try_reserve_exact(self.joins.len())
            .map_err(io::Error::other)?;
        overlaps.extend(self.joins.iter().map(|join| join.rows));
        assemble_vertical(&self.frames, overlaps)
    }
}

/// Collects compatible viewport frames until the user finishes a manual scroll session.
#[derive(Debug, Default)]
pub struct ManualScrollCapture {
    state: ManualScrollState,
    frames: Vec<CaptureFrame>,
    joins: Vec<VerifiedOverlap>,
    pending_append: Option<Arc<()>>,
    failure: Option<String>,
}

impl ManualScrollCapture {
    pub const fn state(&self) -> ManualScrollState {
        self.state
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Reports whether this session has enough viewports to produce a scrolling result.
    ///
    /// The initial viewport establishes the capture area; one later viewport is required to
    /// prove an overlap and add newly revealed content.
    pub fn can_finish(&self) -> bool {
        self.state == ManualScrollState::Collecting
            && self.frames.len() >= 2
            && self.pending_append.is_none()
    }

    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn begin(&mut self, first: CaptureFrame) -> io::Result<()> {
        self.require(ManualScrollState::Idle, "begin")?;
        first.validate()?;
        self.frames = vec![first];
        self.failure = None;
        self.state = ManualScrollState::Collecting;
        Ok(())
    }

    /// Claims a single append without scanning pixels on the caller's thread.
    /// The caller must commit the checked result or cancel the session.
    pub fn prepare_append(
        &mut self,
        frame: CaptureFrame,
        options: OverlapOptions,
    ) -> io::Result<ManualScrollAppend> {
        self.require(ManualScrollState::Collecting, "append")?;
        if self.pending_append.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "scroll append already in progress",
            ));
        }
        let previous = self
            .frames
            .last()
            .expect("collecting sessions have a first frame")
            .clone();
        let lease = Arc::new(());
        self.pending_append = Some(lease.clone());
        Ok(ManualScrollAppend {
            lease,
            previous,
            next: frame,
            options,
        })
    }

    pub fn append_pending(&self) -> bool {
        self.pending_append.is_some()
    }

    /// Check the opaque completion identity before touching any session state.
    pub fn owns_append(&self, checked: &CheckedScrollAppend) -> bool {
        self.state == ManualScrollState::Collecting
            && self
                .pending_append
                .as_ref()
                .is_some_and(|lease| Arc::ptr_eq(lease, &checked.lease))
    }

    /// Accept only the currently claimed result, including failure outcomes.
    /// Cancel/reset invalidates the lease even if a later session has the same
    /// number of frames or reuses the same immutable first viewport.
    pub fn commit_append(&mut self, checked: CheckedScrollAppend) -> io::Result<u32> {
        self.require(ManualScrollState::Collecting, "commit append")?;
        if !self.owns_append(&checked) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "stale scroll append result",
            ));
        }
        self.pending_append = None;
        let outcome = checked.result.and_then(|(frame, join)| {
            self.frames.try_reserve(1).map_err(io::Error::other)?;
            self.joins.try_reserve(1).map_err(io::Error::other)?;
            self.frames.push(frame);
            self.joins.push(join);
            Ok(join.rows)
        });
        self.failure = outcome.as_ref().err().map(ToString::to_string);
        outcome
    }

    /// Synchronous entry for non-UI callers; shares the same checked-join path.
    pub fn append(&mut self, frame: CaptureFrame, options: OverlapOptions) -> io::Result<u32> {
        let checked = self.prepare_append(frame, options)?.check();
        self.commit_append(checked)
    }

    /// Claims the current frames for one Finish operation and prevents duplicate requests.
    pub fn begin_finish(&mut self) -> io::Result<ManualScrollFinish> {
        self.require(ManualScrollState::Collecting, "finish")?;
        if self.pending_append.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "scroll append already in progress",
            ));
        }
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(self.frames.len())
            .map_err(io::Error::other)?;
        frames.extend(self.frames.iter().cloned());
        let mut joins = Vec::new();
        joins
            .try_reserve_exact(self.joins.len())
            .map_err(io::Error::other)?;
        joins.extend_from_slice(&self.joins);
        self.state = ManualScrollState::Finishing;
        self.failure = None;
        Ok(ManualScrollFinish { frames, joins })
    }

    /// Returns the number of frames claimed by the current finish operation.
    pub fn finishing_frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Marks a background stitch as completed so the caller can open the editor.
    pub fn finish_succeeded(&mut self) -> io::Result<()> {
        self.require(ManualScrollState::Finishing, "complete finish")?;
        self.state = ManualScrollState::Completed;
        Ok(())
    }

    /// Stores a stitch failure while retaining the explicit terminal lifecycle state.
    pub fn finish_failed(&mut self, error: &io::Error) -> io::Result<()> {
        self.require(ManualScrollState::Finishing, "fail finish")?;
        self.state = ManualScrollState::Failed;
        self.failure = Some(error.to_string());
        Ok(())
    }

    pub fn finish(&mut self, options: OverlapOptions) -> io::Result<StitchedCapture> {
        let work = self.begin_finish()?;
        match work.stitch(options) {
            Ok(stitched) => {
                self.finish_succeeded()?;
                Ok(stitched)
            }
            Err(error) => {
                self.finish_failed(&error)?;
                Err(error)
            }
        }
    }

    pub fn cancel(&mut self) -> io::Result<()> {
        if !matches!(
            self.state,
            ManualScrollState::Collecting | ManualScrollState::Finishing
        ) {
            return Err(invalid_transition(self.state, "cancel"));
        }
        self.frames.clear();
        self.joins.clear();
        self.pending_append = None;
        self.state = ManualScrollState::Cancelled;
        Ok(())
    }

    pub fn reset(&mut self) -> io::Result<()> {
        if !matches!(
            self.state,
            ManualScrollState::Completed | ManualScrollState::Cancelled | ManualScrollState::Failed
        ) {
            return Err(invalid_transition(self.state, "reset"));
        }
        *self = Self::default();
        Ok(())
    }

    fn require(&self, expected: ManualScrollState, operation: &'static str) -> io::Result<()> {
        if self.state == expected {
            Ok(())
        } else {
            Err(invalid_transition(self.state, operation))
        }
    }
}

/// Finds a unique, informative suffix/prefix alignment between adjacent viewports.
///
/// Matching every visible byte within the tolerance prevents a small amount of
/// displaced text from being hidden by a large uniform background. A reliable
/// overlap must also contain vertical variation above the noise bound. If two
/// different displacements satisfy those conditions, choosing either would risk
/// silently removing or duplicating rows, so the caller must retry.
pub fn detect_vertical_overlap(
    upper: &CaptureFrame,
    lower: &CaptureFrame,
    options: OverlapOptions,
) -> io::Result<u32> {
    validate_pair(upper, lower, options)?;
    let tolerance = options.max_mean_abs_difference;
    if same_visible_pixels(upper, lower) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "scroll frame did not reveal new content",
        ));
    }
    // A nearly unchanged viewport is not evidence of positive movement.
    // Unlike the exact unchanged case, do not claim the end of the page.
    if upper.height == lower.height && overlap_matches(upper, lower, upper.height, tolerance) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "scroll displacement is indistinguishable from zero",
        ));
    }
    let Some(upper_signal) = minimum_informative_rows(upper, true, tolerance) else {
        return Err(no_reliable_overlap());
    };
    let Some(lower_signal) = minimum_informative_rows(lower, false, tolerance) else {
        return Err(no_reliable_overlap());
    };
    let minimum = options.minimum_rows.max(upper_signal).max(lower_signal);
    // Require positive movement and at least one new row.
    let maximum = upper.height.min(lower.height) - 1;
    let mut matched = None;
    for rows in minimum..=maximum {
        if !overlap_matches(upper, lower, rows, tolerance) {
            continue;
        }
        if matched.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ambiguous vertical overlap; multiple scroll displacements match",
            ));
        }
        matched = Some(rows);
    }
    matched.ok_or_else(no_reliable_overlap)
}

fn no_reliable_overlap() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "no reliable vertical overlap found",
    )
}

/// Finds the shortest suffix or prefix that contains observable vertical signal.
/// Differences no greater than twice the per-channel noise bound are not enough
/// to distinguish two row contents. Ignore any stride padding.
fn minimum_informative_rows(frame: &CaptureFrame, suffix: bool, tolerance: u8) -> Option<u32> {
    let row_bytes = frame.width as usize * 4;
    let row_at = |index: u32| {
        let start = index as usize * frame.stride;
        &frame.pixels[start..start + row_bytes]
    };
    let boundary = row_at(if suffix { frame.height - 1 } else { 0 });
    let signal_floor = u16::from(tolerance) * 2;
    (1..frame.height)
        .find(|&distance| {
            let index = if suffix {
                frame.height - 1 - distance
            } else {
                distance
            };
            row_at(index)
                .iter()
                .zip(boundary)
                .any(|(&a, &b)| u16::from(a.abs_diff(b)) > signal_floor)
        })
        .map(|distance| distance + 1)
}

/// Tests the actual visible bytes, short-circuiting on a displaced feature.
/// No frame allocation, resampling, or discarded-pixel approximation.
fn overlap_matches(upper: &CaptureFrame, lower: &CaptureFrame, rows: u32, tolerance: u8) -> bool {
    let row_bytes = upper.width as usize * 4;
    let upper_start = (upper.height - rows) as usize * upper.stride;
    upper.pixels[upper_start..]
        .chunks_exact(upper.stride)
        .zip(lower.pixels.chunks_exact(lower.stride))
        .all(|(a, b)| {
            let a = &a[..row_bytes];
            let b = &b[..row_bytes];
            a == b || (tolerance != 0 && a.iter().zip(b).all(|(&x, &y)| x.abs_diff(y) <= tolerance))
        })
}

/// Detects an unchanged viewport so a capture without user movement can be retried safely.
fn same_visible_pixels(upper: &CaptureFrame, lower: &CaptureFrame) -> bool {
    if upper.width != lower.width || upper.height != lower.height {
        return false;
    }
    let row_bytes = upper.width as usize * 4;
    upper
        .pixels
        .chunks_exact(upper.stride)
        .zip(lower.pixels.chunks_exact(lower.stride))
        .all(|(upper_row, lower_row)| upper_row[..row_bytes] == lower_row[..row_bytes])
}

/// Stitches a sequence of manually captured, vertically scrolling frames.
pub fn stitch_vertical(
    frames: &[CaptureFrame],
    options: OverlapOptions,
) -> io::Result<StitchedCapture> {
    let mut overlaps = Vec::new();
    overlaps
        .try_reserve_exact(frames.len().saturating_sub(1))
        .map_err(io::Error::other)?;
    for pair in frames.windows(2) {
        overlaps.push(detect_vertical_overlap(&pair[0], &pair[1], options)?);
    }
    assemble_vertical(frames, overlaps)
}

/// Private: only the detector or the checked session can supply these joins.
/// Check all dimensions and output size before allocating; copy visible rows
/// directly into one output vector instead of allocating a vector per viewport.
fn assemble_vertical(frames: &[CaptureFrame], overlaps: Vec<u32>) -> io::Result<StitchedCapture> {
    let first = frames.first().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "at least one scroll frame is required",
        )
    })?;
    if overlaps.len() != frames.len() - 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "scroll overlap count mismatch",
        ));
    }
    let width = first.width;
    let mut height = 0_u32;
    let mut capture_duration = first.capture_duration;
    let mut cpu_copy_count = 0_u32;
    for (index, frame) in frames.iter().enumerate() {
        frame.validate()?;
        if frame.format != PixelFormat::Bgra8 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "unsupported pixel format",
            ));
        }
        if frame.width != width {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "scroll frames must have the same width",
            ));
        }
        let skip = if index == 0 { 0 } else { overlaps[index - 1] };
        if skip >= frame.height || (index > 0 && (skip == 0 || skip >= frames[index - 1].height)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid checked scroll overlap",
            ));
        }
        height = height.checked_add(frame.height - skip).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "stitched screenshot height overflow",
            )
        })?;
        capture_duration = capture_duration.max(frame.capture_duration);
        cpu_copy_count = cpu_copy_count.saturating_add(frame.cpu_copy_count);
    }
    let right = i32::try_from(width).map_err(io::Error::other)?;
    let bottom = i32::try_from(height).map_err(io::Error::other)?;
    let row_bytes = (width as usize).checked_mul(4).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stitched screenshot row overflow",
        )
    })?;
    let output_bytes = row_bytes.checked_mul(height as usize).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "stitched screenshot byte size overflow",
        )
    })?;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(output_bytes)
        .map_err(io::Error::other)?;
    for (index, frame) in frames.iter().enumerate() {
        let skip = if index == 0 {
            0
        } else {
            overlaps[index - 1] as usize
        };
        for row in frame.pixels.chunks_exact(frame.stride).skip(skip) {
            pixels.extend_from_slice(&row[..row_bytes]);
        }
    }
    let frame = CaptureFrame {
        bounds: PhysicalRect {
            left: 0,
            top: 0,
            right,
            bottom,
        },
        width,
        height,
        stride: row_bytes,
        format: PixelFormat::Bgra8,
        pixels: Arc::from(pixels),
        capture_duration,
        cpu_copy_count: cpu_copy_count.saturating_add(1),
    };
    frame.validate()?;
    Ok(StitchedCapture { frame, overlaps })
}

fn validate_pair(
    upper: &CaptureFrame,
    lower: &CaptureFrame,
    options: OverlapOptions,
) -> io::Result<()> {
    upper.validate()?;
    lower.validate()?;
    if upper.format != PixelFormat::Bgra8 || lower.format != PixelFormat::Bgra8 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "unsupported pixel format",
        ));
    }
    if upper.width != lower.width {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "scroll frames must have the same width",
        ));
    }
    if options.minimum_rows == 0 || options.minimum_rows > upper.height.min(lower.height) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "scroll overlap minimum must fit inside both frames",
        ));
    }
    Ok(())
}

fn invalid_transition(state: ManualScrollState, operation: &'static str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("cannot {operation} while manual scroll capture is {state:?}"),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        ManualScrollCapture, ManualScrollState, OverlapOptions, detect_vertical_overlap,
        stitch_vertical,
    };
    use crate::{
        domain::geometry::PhysicalRect,
        platform::capture::{CaptureFrame, PixelFormat},
    };
    use std::{sync::Arc, time::Duration};

    fn frame(rows: std::ops::Range<u8>) -> CaptureFrame {
        let height = rows.len() as u32;
        let mut pixels = Vec::new();
        for value in rows {
            pixels.extend_from_slice(&[value, value, value, 255]);
        }
        CaptureFrame {
            bounds: PhysicalRect {
                left: 100,
                top: 200,
                right: 101,
                bottom: 200 + height as i32,
            },
            width: 1,
            height,
            stride: 4,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(pixels),
            capture_duration: Duration::from_millis(2),
            cpu_copy_count: 1,
        }
    }

    fn options() -> OverlapOptions {
        OverlapOptions {
            minimum_rows: 3,
            max_mean_abs_difference: 0,
        }
    }

    #[test]
    fn detects_the_unique_vertical_overlap() {
        assert_eq!(
            detect_vertical_overlap(&frame(0..10), &frame(6..16), options()).unwrap(),
            4
        );
    }

    #[test]
    fn stitches_frames_once_without_duplicate_overlap_rows() {
        let stitched = stitch_vertical(&[frame(0..10), frame(6..16)], options()).unwrap();

        assert_eq!(stitched.overlaps, [4]);
        assert_eq!(stitched.frame.height, 16);
        assert_eq!(
            stitched.frame.bounds,
            PhysicalRect {
                left: 0,
                top: 0,
                right: 1,
                bottom: 16
            }
        );
        let values: Vec<_> = stitched
            .frame
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect();
        assert_eq!(values, (0..16).collect::<Vec<_>>());
    }

    #[test]
    fn rejects_frames_without_a_reliable_overlap() {
        let error = detect_vertical_overlap(&frame(0..10), &frame(20..30), options()).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn rejects_an_unchanged_viewport_without_consuming_the_session() {
        let mut capture = ManualScrollCapture::default();
        capture.begin(frame(0..10)).unwrap();

        let error = capture.append(frame(0..10), options()).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(capture.frame_count(), 1);
        assert!(!capture.can_finish());
        assert_eq!(
            capture.failure(),
            Some("scroll frame did not reveal new content")
        );
    }

    #[test]
    fn rejects_mismatched_frame_widths() {
        let mut lower = frame(6..16);
        lower.width = 2;
        lower.stride = 8;
        lower.pixels = Arc::from(vec![0; 80]);
        lower.bounds.right = 102;

        let error = detect_vertical_overlap(&frame(0..10), &lower, options()).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn manual_capture_tracks_append_finish_and_reset_lifecycle() {
        let mut capture = ManualScrollCapture::default();

        capture.begin(frame(0..10)).unwrap();
        assert_eq!(capture.state(), ManualScrollState::Collecting);
        assert!(!capture.can_finish());
        assert_eq!(capture.append(frame(6..16), options()).unwrap(), 4);
        assert!(capture.can_finish());
        let stitched = capture.finish(options()).unwrap();

        assert_eq!(stitched.frame.height, 16);
        assert_eq!(capture.state(), ManualScrollState::Completed);
        assert_eq!(capture.frame_count(), 2);
        capture.reset().unwrap();
        assert_eq!(capture.state(), ManualScrollState::Idle);
        assert_eq!(capture.frame_count(), 0);
    }

    #[test]
    fn background_finish_claim_prevents_reentry_and_preserves_frame_count() {
        let mut capture = ManualScrollCapture::default();
        capture.begin(frame(0..10)).unwrap();
        capture.append(frame(6..16), options()).unwrap();

        let work = capture.begin_finish().unwrap();

        assert_eq!(capture.state(), ManualScrollState::Finishing);
        assert_eq!(capture.finishing_frame_count(), 2);
        assert!(capture.begin_finish().is_err());
        let stitched = work.stitch(options()).unwrap();
        assert_eq!(stitched.frame.height, 16);
        capture.finish_succeeded().unwrap();
        assert_eq!(capture.state(), ManualScrollState::Completed);
    }

    #[test]
    fn cancelling_a_background_finish_invalidates_the_session() {
        let mut capture = ManualScrollCapture::default();
        capture.begin(frame(0..10)).unwrap();
        capture.append(frame(6..16), options()).unwrap();
        let work = capture.begin_finish().unwrap();

        capture.cancel().unwrap();
        assert_eq!(capture.state(), ManualScrollState::Cancelled);
        assert!(capture.finish_succeeded().is_err());
        let stitched = work.stitch(options()).unwrap();
        assert_eq!(stitched.frame.height, 16);
    }

    #[test]
    fn rejected_scroll_frame_keeps_the_session_ready_for_a_retry() {
        let mut capture = ManualScrollCapture::default();
        capture.begin(frame(0..10)).unwrap();

        assert!(capture.append(frame(20..30), options()).is_err());
        assert_eq!(capture.state(), ManualScrollState::Collecting);
        assert!(capture.failure().is_some());
        assert_eq!(capture.frame_count(), 1);

        assert_eq!(capture.append(frame(6..16), options()).unwrap(), 4);
        assert_eq!(capture.failure(), None);
        assert_eq!(capture.frame_count(), 2);
    }

    #[test]
    fn manual_capture_cancellation_discards_collected_frames() {
        let mut capture = ManualScrollCapture::default();
        capture.begin(frame(0..10)).unwrap();

        capture.cancel().unwrap();
        assert_eq!(capture.state(), ManualScrollState::Cancelled);
        assert_eq!(capture.frame_count(), 0);
        assert!(capture.finish(options()).is_err());
    }

    #[test]
    fn long_page_stitching_preserves_pixels_with_bounded_output_memory() {
        const WIDTH: u32 = 128;
        const VIEWPORT_HEIGHT: u32 = 240;
        const OVERLAP: u32 = 120;
        const FRAME_COUNT: u32 = 100;

        let frames: Vec<_> = (0..FRAME_COUNT)
            .map(|index| {
                patterned_frame(WIDTH, VIEWPORT_HEIGHT, index * (VIEWPORT_HEIGHT - OVERLAP))
            })
            .collect();
        let stitched = stitch_vertical(
            &frames,
            OverlapOptions {
                minimum_rows: OVERLAP,
                max_mean_abs_difference: 0,
            },
        )
        .unwrap();

        let expected_height = VIEWPORT_HEIGHT + (FRAME_COUNT - 1) * (VIEWPORT_HEIGHT - OVERLAP);
        assert_eq!(stitched.frame.height, expected_height);
        assert_eq!(stitched.overlaps, vec![OVERLAP; (FRAME_COUNT - 1) as usize]);
        assert_eq!(
            stitched.frame.pixels.len(),
            WIDTH as usize * expected_height as usize * 4,
            "the stitched image owns only the final contiguous pixel buffer"
        );
        for (x, y) in [(0, 0), (47, 239), (127, 5_000), (88, expected_height - 1)] {
            let offset = (y as usize * WIDTH as usize + x as usize) * 4;
            assert_eq!(
                &stitched.frame.pixels[offset..offset + 4],
                &patterned_pixel(x, y),
                "physical pixel ({x}, {y}) changed during long-page stitching"
            );
        }
    }

    fn patterned_frame(width: u32, height: u32, top: u32) -> CaptureFrame {
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for y in top..top + height {
            for x in 0..width {
                pixels.extend_from_slice(&patterned_pixel(x, y));
            }
        }
        CaptureFrame {
            bounds: PhysicalRect {
                left: 0,
                top: top as i32,
                right: width as i32,
                bottom: (top + height) as i32,
            },
            width,
            height,
            stride: width as usize * 4,
            format: PixelFormat::Bgra8,
            pixels: Arc::from(pixels),
            capture_duration: Duration::from_millis(2),
            cpu_copy_count: 1,
        }
    }

    fn patterned_pixel(x: u32, y: u32) -> [u8; 4] {
        let value = x.wrapping_mul(31).wrapping_add(y.wrapping_mul(17));
        [value as u8, (value >> 8) as u8, (value >> 16) as u8, 255]
    }
}

#[cfg(test)]
#[path = "scroll/b4_tests.rs"]
mod b4_tests;

#[cfg(test)]
#[path = "scroll/b11a_tests.rs"]
mod b11a_tests;
