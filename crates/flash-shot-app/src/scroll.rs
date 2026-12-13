//! Pure physical-pixel overlap detection and vertical screenshot stitching.

use std::{
    fmt, io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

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

/// Logical resource limits for one scrolling session. These bound accepted
/// input storage, output bytes, geometry and conservative row-scan charges;
/// they are not a process RSS or GPU-memory limit.
#[derive(Clone, Copy, Debug)]
struct ScrollBudget {
    frame_bytes: usize,
    input_bytes: usize,
    output_bytes: usize,
    frames: usize,
    dimension: u32,
    scan_bytes: u64,
    rescan_bytes: u64,
}

impl Default for ScrollBudget {
    fn default() -> Self {
        const MIB: usize = 1024 * 1024;
        Self {
            frame_bytes: 64 * MIB,
            input_bytes: 256 * MIB,
            output_bytes: 128 * MIB,
            frames: 128,
            dimension: 16_384,
            // Calibrated against the 4K sparse fixture: approximately
            // 5.83 and 6.43 GiB of conservative row charges per pair.
            scan_bytes: 8 * 1024 * 1024 * 1024,
            rescan_bytes: 16 * 1024 * 1024 * 1024,
        }
    }
}

#[derive(Debug)]
struct ScrollLimit(&'static str);

impl fmt::Display for ScrollLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for ScrollLimit {}

fn limit(message: &'static str) -> io::Error {
    io::Error::other(ScrollLimit(message))
}

pub(crate) fn is_scroll_limit(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|source| source.is::<ScrollLimit>())
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ScrollCancellation(Arc<AtomicBool>);

impl ScrollCancellation {
    fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub(crate) fn check(&self) -> io::Result<()> {
        if self.0.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "scroll operation cancelled",
            ));
        }
        Ok(())
    }
}

/// Every row comparison charges its full visible byte length, even when it
/// exits early. A tolerant comparison charges twice (equality + byte scan).
/// Exhaustion never returns a partially evaluated candidate.
struct ScanWork<'a> {
    cancellation: &'a ScrollCancellation,
    remaining: u64,
}

impl ScanWork<'_> {
    fn charge(&mut self, bytes: usize, passes: u64) -> io::Result<()> {
        self.cancellation.check()?;
        let units = u64::try_from(bytes)
            .ok()
            .and_then(|n| n.checked_mul(passes))
            .ok_or_else(|| limit("scroll scan budget overflow"))?;
        self.remaining = self
            .remaining
            .checked_sub(units)
            .ok_or_else(|| limit("scroll comparison budget exceeded"))?;
        Ok(())
    }
}

fn packed_bytes(width: u32, height: u32) -> io::Result<usize> {
    (width as usize)
        .checked_mul(4)
        .and_then(|row| row.checked_mul(height as usize))
        .ok_or_else(|| limit("scroll pixel byte count overflow"))
}

impl ScrollBudget {
    fn viewport(&self, width: u32, height: u32, bytes: usize) -> io::Result<()> {
        if width == 0 || height == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid scroll viewport",
            ));
        }
        if width > self.dimension || height > self.dimension {
            return Err(limit("scroll viewport dimensions exceed limit"));
        }
        if bytes > self.frame_bytes {
            return Err(limit("scroll viewport byte limit exceeded"));
        }
        Ok(())
    }

    fn frame(&self, frame: &CaptureFrame) -> io::Result<()> {
        frame.validate()?;
        self.viewport(frame.width, frame.height, frame.pixels.len())
    }

    fn input(&self, count: usize, bytes: usize) -> io::Result<()> {
        if count > self.frames {
            return Err(limit("scroll frame count limit exceeded"));
        }
        if bytes > self.input_bytes {
            return Err(limit("scroll retained input byte limit exceeded"));
        }
        Ok(())
    }

    fn output(&self, width: u32, height: u32) -> io::Result<usize> {
        if width > self.dimension || height > self.dimension {
            return Err(limit("scroll output dimensions exceed limit"));
        }
        let bytes = packed_bytes(width, height)?;
        if bytes > self.output_bytes {
            return Err(limit("scroll output byte limit exceeded"));
        }
        Ok(bytes)
    }
}

/// Reject an oversized selected viewport before the application crops it.
pub(crate) fn validate_scroll_viewport(width: u32, height: u32) -> io::Result<()> {
    let budget = ScrollBudget::default();
    let bytes = packed_bytes(width, height)?;
    budget.viewport(width, height, bytes)?;
    budget.input(1, bytes)?;
    budget.output(width, height)?;
    Ok(())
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
    cancellation: ScrollCancellation,
    budget: ScrollBudget,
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
        let mut work = ScanWork {
            cancellation: &self.cancellation,
            remaining: self.budget.scan_bytes,
        };
        let result =
            detect_vertical_overlap_checked(&self.previous, &self.next, self.options, &mut work)
                .map(|rows| {
                    (
                        self.next,
                        VerifiedOverlap {
                            rows,
                            options: self.options,
                        },
                    )
                });
        let result = self.cancellation.check().and(result);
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
    cancellation: ScrollCancellation,
    budget: ScrollBudget,
}

impl ManualScrollFinish {
    /// Share the session token with the preview preparation stage.
    pub(crate) fn cancellation(&self) -> ScrollCancellation {
        self.cancellation.clone()
    }

    /// Reuse only joins checked with these exact options. A caller changing
    /// options must revalidate the sequence, never reuse weaker evidence.
    pub fn stitch(self, options: OverlapOptions) -> io::Result<StitchedCapture> {
        self.cancellation.check()?;
        if self.joins.iter().any(|join| join.options != options) {
            return stitch_vertical_checked(&self.frames, options, self.budget, &self.cancellation);
        }
        let mut overlaps = Vec::new();
        overlaps
            .try_reserve_exact(self.joins.len())
            .map_err(io::Error::other)?;
        overlaps.extend(self.joins.iter().map(|join| join.rows));
        assemble_vertical_checked(&self.frames, overlaps, self.budget, &self.cancellation)
    }
}

/// Collects compatible viewport frames until the user finishes a manual scroll session.
#[derive(Debug)]
pub struct ManualScrollCapture {
    state: ManualScrollState,
    frames: Vec<CaptureFrame>,
    joins: Vec<VerifiedOverlap>,
    pending_append: Option<Arc<()>>,
    failure: Option<String>,
    budget: ScrollBudget,
    retained_bytes: usize,
    output_height: u32,
    cancellation: ScrollCancellation,
}

impl Default for ManualScrollCapture {
    fn default() -> Self {
        Self::with_budget(ScrollBudget::default())
    }
}

impl Drop for ManualScrollCapture {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

impl ManualScrollCapture {
    fn with_budget(budget: ScrollBudget) -> Self {
        Self {
            state: ManualScrollState::Idle,
            frames: Vec::new(),
            joins: Vec::new(),
            pending_append: None,
            failure: None,
            budget,
            retained_bytes: 0,
            output_height: 0,
            cancellation: ScrollCancellation::default(),
        }
    }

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
        self.budget.frame(&first)?;
        self.budget.input(1, first.pixels.len())?;
        self.budget.output(first.width, first.height)?;
        self.frames.try_reserve_exact(1).map_err(io::Error::other)?;
        self.retained_bytes = first.pixels.len();
        self.output_height = first.height;
        self.frames.push(first);
        self.failure = None;
        self.state = ManualScrollState::Collecting;
        Ok(())
    }

    fn next_input_bytes(&self, bytes: usize) -> io::Result<usize> {
        let total = self
            .retained_bytes
            .checked_add(bytes)
            .ok_or_else(|| limit("scroll input byte count overflow"))?;
        let count = self
            .frames
            .len()
            .checked_add(1)
            .ok_or_else(|| limit("scroll frame count overflow"))?;
        self.budget.input(count, total)?;
        Ok(total)
    }

    /// Check the tightly packed next viewport before invoking the OS capture.
    /// The actual allocation/stride is checked again before background matching.
    pub(crate) fn check_next_viewport(&mut self, width: u32, height: u32) -> io::Result<()> {
        self.require(ManualScrollState::Collecting, "capture next viewport")?;
        let outcome = packed_bytes(width, height).and_then(|bytes| {
            self.budget.viewport(width, height, bytes)?;
            self.next_input_bytes(bytes)?;
            // A valid positive displacement adds at least one output row.
            let height = self
                .output_height
                .checked_add(1)
                .ok_or_else(|| limit("scroll output height overflow"))?;
            self.budget.output(width, height)?;
            Ok(())
        });
        if let Err(error) = &outcome {
            self.failure = Some(error.to_string());
        }
        outcome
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
        let admission = self
            .budget
            .frame(&frame)
            .and_then(|()| self.next_input_bytes(frame.pixels.len()));
        if let Err(error) = admission {
            self.failure = Some(error.to_string());
            return Err(error);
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
            cancellation: self.cancellation.clone(),
            budget: self.budget,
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
            self.cancellation.check()?;
            let retained_bytes = self.next_input_bytes(frame.pixels.len())?;
            let added = frame
                .height
                .checked_sub(join.rows)
                .ok_or_else(|| limit("scroll overlap height overflow"))?;
            let height = self
                .output_height
                .checked_add(added)
                .ok_or_else(|| limit("scroll output height overflow"))?;
            self.budget.output(frame.width, height)?;
            self.frames.try_reserve(1).map_err(io::Error::other)?;
            self.joins.try_reserve(1).map_err(io::Error::other)?;
            self.frames.push(frame);
            self.joins.push(join);
            self.retained_bytes = retained_bytes;
            self.output_height = height;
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
        Ok(ManualScrollFinish {
            frames,
            joins,
            cancellation: self.cancellation.clone(),
            budget: self.budget,
        })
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

    /// Assembly/preview failure before editor installation is recoverable.
    /// Keep the immutable accepted frames and allow Finish or Cancel again.
    pub(crate) fn retry_finish(&mut self, error: &io::Error) -> io::Result<()> {
        self.require(ManualScrollState::Finishing, "retry finish")?;
        self.state = ManualScrollState::Collecting;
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
                self.retry_finish(&error)?;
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
        self.cancellation.cancel();
        self.frames.clear();
        self.joins.clear();
        self.retained_bytes = 0;
        self.output_height = 0;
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
        *self = Self::with_budget(self.budget);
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
    let budget = ScrollBudget::default();
    budget.frame(upper)?;
    budget.frame(lower)?;
    let cancellation = ScrollCancellation::default();
    let mut work = ScanWork {
        cancellation: &cancellation,
        remaining: budget.scan_bytes,
    };
    detect_vertical_overlap_checked(upper, lower, options, &mut work)
}

fn detect_vertical_overlap_checked(
    upper: &CaptureFrame,
    lower: &CaptureFrame,
    options: OverlapOptions,
    work: &mut ScanWork<'_>,
) -> io::Result<u32> {
    work.cancellation.check()?;
    validate_pair(upper, lower, options)?;
    let tolerance = options.max_mean_abs_difference;
    if same_visible_pixels(upper, lower, work)? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "scroll frame did not reveal new content",
        ));
    }
    // A nearly unchanged viewport is not evidence of positive movement.
    // Unlike the exact unchanged case, do not claim the end of the page.
    if upper.height == lower.height && overlap_matches(upper, lower, upper.height, tolerance, work)?
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "scroll displacement is indistinguishable from zero",
        ));
    }
    let Some(upper_signal) = minimum_informative_rows(upper, true, tolerance, work)? else {
        return Err(no_reliable_overlap());
    };
    let Some(lower_signal) = minimum_informative_rows(lower, false, tolerance, work)? else {
        return Err(no_reliable_overlap());
    };
    let minimum = options.minimum_rows.max(upper_signal).max(lower_signal);
    // Require positive movement and at least one new row.
    let maximum = upper.height.min(lower.height) - 1;
    let mut matched = None;
    for rows in minimum..=maximum {
        if !overlap_matches(upper, lower, rows, tolerance, work)? {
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
    work.cancellation.check()?;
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
fn minimum_informative_rows(
    frame: &CaptureFrame,
    suffix: bool,
    tolerance: u8,
    work: &mut ScanWork<'_>,
) -> io::Result<Option<u32>> {
    let row_bytes = frame.width as usize * 4;
    let row_at = |index: u32| {
        let start = index as usize * frame.stride;
        &frame.pixels[start..start + row_bytes]
    };
    let boundary = row_at(if suffix { frame.height - 1 } else { 0 });
    let signal_floor = u16::from(tolerance) * 2;
    for distance in 1..frame.height {
        work.charge(row_bytes, 1)?;
        let index = if suffix {
            frame.height - 1 - distance
        } else {
            distance
        };
        if row_at(index)
            .iter()
            .zip(boundary)
            .any(|(&a, &b)| u16::from(a.abs_diff(b)) > signal_floor)
        {
            return Ok(Some(distance + 1));
        }
    }
    Ok(None)
}

/// Match every visible byte; charge each inspected row and check cancellation.
fn overlap_matches(
    upper: &CaptureFrame,
    lower: &CaptureFrame,
    rows: u32,
    tolerance: u8,
    work: &mut ScanWork<'_>,
) -> io::Result<bool> {
    let row_bytes = upper.width as usize * 4;
    let upper_start = (upper.height - rows) as usize * upper.stride;
    for (a, b) in upper.pixels[upper_start..]
        .chunks_exact(upper.stride)
        .zip(lower.pixels.chunks_exact(lower.stride))
    {
        work.charge(row_bytes, if tolerance == 0 { 1 } else { 2 })?;
        let a = &a[..row_bytes];
        let b = &b[..row_bytes];
        if a != b && (tolerance == 0 || !a.iter().zip(b).all(|(&x, &y)| x.abs_diff(y) <= tolerance))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn same_visible_pixels(
    upper: &CaptureFrame,
    lower: &CaptureFrame,
    work: &mut ScanWork<'_>,
) -> io::Result<bool> {
    if upper.width != lower.width || upper.height != lower.height {
        return Ok(false);
    }
    overlap_matches(upper, lower, upper.height, 0, work)
}

/// Stitches a sequence of manually captured, vertically scrolling frames.
pub fn stitch_vertical(
    frames: &[CaptureFrame],
    options: OverlapOptions,
) -> io::Result<StitchedCapture> {
    stitch_vertical_checked(
        frames,
        options,
        ScrollBudget::default(),
        &ScrollCancellation::default(),
    )
}

fn stitch_vertical_checked(
    frames: &[CaptureFrame],
    options: OverlapOptions,
    budget: ScrollBudget,
    cancellation: &ScrollCancellation,
) -> io::Result<StitchedCapture> {
    let mut input = 0_usize;
    for frame in frames {
        cancellation.check()?;
        budget.frame(frame)?;
        input = input
            .checked_add(frame.pixels.len())
            .ok_or_else(|| limit("scroll input byte count overflow"))?;
        budget.input(frames.len(), input)?;
    }
    // Apply both per-pair and whole-operation limits when callers request
    // a full rescan. A failure discards the entire tentative overlap list.
    let mut remaining = budget.rescan_bytes;
    let mut overlaps = Vec::new();
    overlaps
        .try_reserve_exact(frames.len().saturating_sub(1))
        .map_err(io::Error::other)?;
    for pair in frames.windows(2) {
        let allowed = remaining.min(budget.scan_bytes);
        let mut work = ScanWork {
            cancellation,
            remaining: allowed,
        };
        overlaps.push(detect_vertical_overlap_checked(
            &pair[0], &pair[1], options, &mut work,
        )?);
        remaining -= allowed - work.remaining;
    }
    assemble_vertical_checked(frames, overlaps, budget, cancellation)
}

/// Private: only the detector or the checked session can supply these joins.
/// Check all dimensions and output size before allocating; copy visible rows
/// directly into one output vector instead of allocating a vector per viewport.
#[cfg(test)]
fn assemble_vertical(frames: &[CaptureFrame], overlaps: Vec<u32>) -> io::Result<StitchedCapture> {
    assemble_vertical_checked(
        frames,
        overlaps,
        ScrollBudget::default(),
        &ScrollCancellation::default(),
    )
}

fn assemble_vertical_checked(
    frames: &[CaptureFrame],
    overlaps: Vec<u32>,
    budget: ScrollBudget,
    cancellation: &ScrollCancellation,
) -> io::Result<StitchedCapture> {
    cancellation.check()?;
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
    let mut input = 0_usize;
    for (index, frame) in frames.iter().enumerate() {
        cancellation.check()?;
        budget.frame(frame)?;
        input = input
            .checked_add(frame.pixels.len())
            .ok_or_else(|| limit("scroll input byte count overflow"))?;
        budget.input(frames.len(), input)?;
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
    let output_bytes = budget.output(width, height)?;
    cancellation.check()?;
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
            cancellation.check()?;
            pixels.extend_from_slice(&row[..row_bytes]);
        }
    }
    cancellation.check()?;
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
    cancellation.check()?;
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
        assert_eq!(
            work.stitch(options()).unwrap_err().kind(),
            std::io::ErrorKind::Interrupted
        );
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

#[cfg(test)]
#[path = "scroll/b11b_tests.rs"]
mod b11b_tests;
