//! Bounded read-only probe execution. OS pipe primitives are also used by the recording owner.

use std::{
    io::{self, Read},
    process::{Child, Command, Output, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
#[path = "bounded_probe/macos_cleanup.rs"]
mod macos_cleanup;

pub(crate) const CHUNK_BYTES: usize = 16 * 1024;
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(2);
pub(crate) const REAP_TIMEOUT: Duration = Duration::from_secs(2);

// Keep the synthetic child substitution and observations exclusive to the
// explicit dev tool, never normal product startup or ordinary tests.
#[cfg(all(windows, feature = "dev-tools"))]
pub(crate) fn native_probe_quit_phase() -> Option<String> {
    if std::env::var("FLASH_SHOT_DEV_TOOL").as_deref() != Ok("overlay-interaction-acceptance") {
        return None;
    }
    match std::env::var("FLASH_SHOT_B6B2_QUIT_CASE") {
        Ok(phase) if matches!(phase.as_str(), "support" | "audio") => Some(phase),
        _ => None,
    }
}

/// Only the UI-owned source signals cancellation when dropped. Workers
/// hold a read-only token and cannot cancel a different operation.
#[derive(Debug, Default)]
pub(crate) struct ProbeCancellationSource(ProbeCancellation);

impl ProbeCancellationSource {
    pub(crate) fn token(&self) -> ProbeCancellation {
        self.0.clone()
    }
}

impl Drop for ProbeCancellationSource {
    fn drop(&mut self) {
        self.0.signal();
    }
}

#[derive(Debug, Default)]
struct ProbeFlags {
    cancelled: AtomicBool,
    cleanup: Mutex<ProbeCleanupState>,
    #[cfg(all(windows, feature = "dev-tools"))]
    acceptance_child: std::sync::Mutex<Option<(u32, std::os::windows::io::OwnedHandle)>>,
}

// Unknown means there is no complete ownership evidence; it must not be
// cleared by a retry. Only a successfully assigned Windows FFmpeg child
// can carry the original handles needed for a verified retry.
#[derive(Debug, Default)]
enum ProbeCleanupState {
    #[default]
    Confirmed,
    Unknown,
    #[cfg(windows)]
    Retained {
        child: Child,
        group: ProcessGroup,
    },
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ProbeCancellation(Arc<ProbeFlags>);

impl ProbeCancellation {
    // The recording exit gate also owns the right to cancel an admitted
    // probe. UI cancellation remains independent of actual task completion.
    pub(crate) fn signal(&self) {
        self.0.cancelled.store(true, Ordering::Release);
    }

    pub(crate) fn same_request(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn mark_cleanup_unconfirmed(&self) {
        self.signal();
        if let Ok(mut state) = self.0.cleanup.lock() {
            *state = ProbeCleanupState::Unknown;
        }
    }

    pub(crate) fn cleanup_confirmed(&self) -> bool {
        self.0
            .cleanup
            .try_lock()
            .is_ok_and(|state| matches!(*state, ProbeCleanupState::Confirmed))
    }

    #[cfg(windows)]
    fn retain_failed_cleanup(&self, child: Child, group: ProcessGroup) {
        self.signal();
        if let Ok(mut state) = self.0.cleanup.lock()
            && matches!(*state, ProbeCleanupState::Confirmed)
        {
            *state = ProbeCleanupState::Retained { child, group };
        }
        // Poison or an already unconfirmed state remains fail-closed.
    }

    /// Retry only a previously retained owned child and Job Object. The
    /// cancellation flag is deliberately never cleared. A completed request
    /// cannot launch another command even after cleanup becomes verified.
    pub(crate) fn retry_cleanup(&self, timeout: Duration) -> io::Result<()> {
        #[cfg(not(windows))]
        let _ = timeout;
        let mut state = self.0.cleanup.try_lock().map_err(|_| {
            io::Error::other("probe cleanup state unavailable or retry already in progress")
        })?;
        match &mut *state {
            ProbeCleanupState::Confirmed => Ok(()),
            ProbeCleanupState::Unknown => Err(io::Error::other(
                "probe cleanup unconfirmed without retained ownership evidence",
            )),
            #[cfg(windows)]
            ProbeCleanupState::Retained { child, group } => {
                if timeout.is_zero() {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "probe cleanup retry deadline exhausted",
                    ));
                }
                stop_with_timeout(child, group, timeout.min(REAP_TIMEOUT))?;
                *state = ProbeCleanupState::Confirmed;
                Ok(())
            }
        }
    }

    // Only the explicit native acceptance fixture registers an observation
    // handle. The handle refers to the exact owned child, not a reused PID.
    #[cfg(all(windows, feature = "dev-tools"))]
    fn observe_acceptance_child(&self, child: &Child) -> io::Result<()> {
        use std::os::windows::io::AsHandle;
        let handle = child.as_handle().try_clone_to_owned()?;
        *self
            .0
            .acceptance_child
            .lock()
            .map_err(|_| io::Error::other("acceptance child observation lock poisoned"))? =
            Some((child.id(), handle));
        Ok(())
    }

    #[cfg(all(windows, feature = "dev-tools"))]
    pub(crate) fn acceptance_live_child_pid(&self) -> Option<u32> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::WAIT_TIMEOUT, System::Threading::WaitForSingleObject,
        };
        let observation = self.0.acceptance_child.lock().ok()?;
        let (pid, handle) = observation.as_ref()?;
        // SAFETY: the owned duplicate stays valid for this zero-time wait.
        let running = unsafe { WaitForSingleObject(handle.as_raw_handle(), 0) } == WAIT_TIMEOUT;
        running.then_some(*pid)
    }

    pub(crate) fn check(&self) -> io::Result<()> {
        if !self.cleanup_confirmed() {
            return Err(io::Error::other(
                "previous probe resource cleanup unconfirmed",
            ));
        }
        if self.0.cancelled.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "read-only probe cancelled",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) stdout: usize,
    pub(crate) stderr: usize,
}

/// Two fixed diagnostic identities; callers provide their own policy.
#[derive(Clone, Copy)]
pub(crate) enum ProbeKind {
    Ocr,
    Ffmpeg,
}
impl ProbeKind {
    fn label(self) -> &'static str {
        match self {
            Self::Ocr => "local OCR",
            Self::Ffmpeg => "FFmpeg probe",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PipeRead {
    Pending,
    Closed,
    Bytes(usize),
}

#[cfg(windows)]
pub(crate) mod pipes {
    use super::{PipeRead, Read, io};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::{ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED},
        System::Pipes::PeekNamedPipe,
    };

    pub(crate) fn prepare<R: AsRawHandle>(_pipe: &R) -> io::Result<()> {
        Ok(())
    }

    fn closed(error: &io::Error) -> bool {
        error.raw_os_error().is_some_and(|code| {
            matches!(
                code as u32,
                ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED
            )
        }) || error.kind() == io::ErrorKind::BrokenPipe
    }

    pub(crate) fn read<R: Read + AsRawHandle>(
        pipe: &mut R,
        buffer: &mut [u8],
    ) -> io::Result<PipeRead> {
        let mut available = 0_u32;
        // SAFETY: this worker exclusively owns the synchronous read handle.
        // Peek does not consume bytes, and only this worker can subsequently
        // read the reported available bytes. No other reader can drain them.
        let ok = unsafe {
            PeekNamedPipe(
                pipe.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            return if closed(&error) {
                Ok(PipeRead::Closed)
            } else {
                Err(error)
            };
        }
        if available == 0 {
            return Ok(PipeRead::Pending);
        }
        let length = buffer.len().min(available as usize);
        match pipe.read(&mut buffer[..length]) {
            Ok(0) => Ok(PipeRead::Closed),
            Ok(n) => Ok(PipeRead::Bytes(n)),
            Err(error) if closed(&error) => Ok(PipeRead::Closed),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(PipeRead::Pending),
            Err(error) => Err(error),
        }
    }
}

#[cfg(unix)]
pub(crate) mod pipes {
    use super::{PipeRead, Read, io};
    use std::os::fd::AsRawFd;

    pub(crate) fn prepare<R: AsRawFd>(pipe: &R) -> io::Result<()> {
        let fd = pipe.as_raw_fd();
        // SAFETY: fd is the valid, exclusively held child read descriptor.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: preserve the existing flags and add nonblocking mode.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(crate) fn read<R: Read>(pipe: &mut R, buffer: &mut [u8]) -> io::Result<PipeRead> {
        match pipe.read(buffer) {
            Ok(0) => Ok(PipeRead::Closed),
            Ok(n) => Ok(PipeRead::Bytes(n)),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(PipeRead::Pending)
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(windows)]
pub(crate) type ProcessGroup = flash_shot_infra_windows::process_group::ProcessGroup;

#[cfg(unix)]
pub(crate) struct ProcessGroup;

#[cfg(unix)]
impl ProcessGroup {
    pub(crate) fn create() -> io::Result<Self> {
        Ok(Self)
    }
    fn assign(&self, _child: &Child) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn spawn(
    command: &mut Command,
    group: &ProcessGroup,
    kind: ProbeKind,
) -> io::Result<Child> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Err(error) = group.assign(&child) {
        // Fail closed if the Job Object cannot own the child. A very early
        // descendant created before assignment is not claimed to be contained.
        stop(&mut child, group).map_err(|cleanup| cleanup_error(&error, &cleanup, kind))?;
        return Err(error);
    }
    Ok(child)
}

#[derive(Debug)]
struct CleanupUnconfirmed(String);
impl std::fmt::Display for CleanupUnconfirmed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for CleanupUnconfirmed {}

fn cleanup_error(original: &io::Error, cleanup: &io::Error, kind: ProbeKind) -> io::Error {
    io::Error::other(CleanupUnconfirmed(format!(
        "{original}; {} cleanup failed: {cleanup}",
        kind.label()
    )))
}

fn is_cleanup_unconfirmed(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|source| source.is::<CleanupUnconfirmed>())
}

/// Kill before reaping. On Unix the group leader has not been reaped on an
/// error path, so its PID cannot have been reused for another process group.
pub(crate) fn stop(child: &mut Child, group: &ProcessGroup) -> io::Result<()> {
    stop_with_timeout(child, group, REAP_TIMEOUT)
}

fn stop_with_timeout(child: &mut Child, group: &ProcessGroup, timeout: Duration) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    #[cfg(windows)]
    let _ = group.terminate();
    #[cfg(unix)]
    let group_result = {
        let _ = group;
        let pgid = i32::try_from(child.id()).map_err(io::Error::other)?;
        // SAFETY: spawn established a private process group with this PID.
        let rc = unsafe { libc::kill(-pgid, libc::SIGKILL) };
        if rc == 0 {
            Ok(())
        } else {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::ESRCH) {
                Ok(())
            } else {
                Err(error)
            }
        }
    };
    // Always attempt direct termination and bounded reap, even if group
    // termination failed. Report an unverified cleanup instead of hiding it.
    let kill_result = child.kill();
    loop {
        if child.try_wait()?.is_some() {
            // Direct-child reap alone is not proof the Windows Job Object
            // is empty. Confirm the owned descendants within the same budget.
            #[cfg(windows)]
            return group.wait_for_empty(deadline.saturating_duration_since(Instant::now()));
            #[cfg(unix)]
            {
                #[cfg(target_os = "macos")]
                return macos_cleanup::confirm_after_reap(child.id(), group_result);
                #[cfg(not(target_os = "macos"))]
                return group_result;
            }
        }
        if Instant::now() >= deadline {
            return Err(kill_result
                .err()
                .unwrap_or_else(|| io::Error::other("direct child reap deadline exceeded")));
        }
        thread::sleep(POLL_INTERVAL);
    }
}

/// Finish a failed, already-assigned probe using its original owned resources.
/// A failed first cleanup retains exact Windows FFmpeg ownership for the
/// recording gate to retry. Unix PID-group and OCR recovery remain unchanged.
pub(crate) fn cleanup_owned_probe(
    mut child: Child,
    group: ProcessGroup,
    kind: ProbeKind,
    cancellation: &ProbeCancellation,
    original: &io::Error,
    cleanup: impl FnOnce(&mut Child, &ProcessGroup) -> io::Result<()>,
) -> io::Result<()> {
    // The executor may fail before taking every pipe. Never retain I/O handles
    // with a failed cleanup receipt.
    drop(child.stdin.take());
    drop(child.stdout.take());
    drop(child.stderr.take());
    if let Err(error) = cleanup(&mut child, &group) {
        #[cfg(windows)]
        if matches!(kind, ProbeKind::Ffmpeg) {
            cancellation.retain_failed_cleanup(child, group);
        } else {
            cancellation.mark_cleanup_unconfirmed();
        }
        #[cfg(not(windows))]
        cancellation.mark_cleanup_unconfirmed();
        return Err(cleanup_error(original, &error, kind));
    }
    Ok(())
}

/// One bounded chunk per stream per iteration. Even a continuously
/// productive stdout cannot starve stderr, timeout or cancellation checks.
pub(crate) fn drain_turn<R>(
    kind: ProbeKind,
    pipe: &mut Option<R>,
    bytes: &mut Vec<u8>,
    limit: usize,
    name: &str,
    read: impl FnOnce(&mut R, &mut [u8]) -> io::Result<PipeRead>,
) -> io::Result<bool> {
    let Some(reader) = pipe.as_mut() else {
        return Ok(false);
    };
    let mut buffer = [0_u8; CHUNK_BYTES];
    let allowed = buffer
        .len()
        .min(limit.saturating_sub(bytes.len()).saturating_add(1));
    match read(reader, &mut buffer[..allowed])? {
        PipeRead::Pending => Ok(false),
        PipeRead::Closed => {
            *pipe = None;
            Ok(true)
        }
        PipeRead::Bytes(n) => {
            if n == 0 || n > allowed {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid probe pipe read size",
                ));
            }
            if n > limit.saturating_sub(bytes.len()) {
                return Err(io::Error::other(format!(
                    "{} {name} output exceeds {limit} bytes",
                    kind.label()
                )));
            }
            bytes.try_reserve_exact(n).map_err(io::Error::other)?;
            bytes.extend_from_slice(&buffer[..n]);
            Ok(true)
        }
    }
}

pub(crate) fn run_limited(
    kind: ProbeKind,
    command: &mut Command,
    timeout: Duration,
    limits: Limits,
    cancellation: &ProbeCancellation,
) -> io::Result<Output> {
    run_limited_with_read_check(kind, command, timeout, limits, cancellation, |_| Ok(()))
}

// The read-check seam permits deterministic I/O failure tests on an owned,
// running child. Production supplies a no-op; both streams use the real reader.
pub(crate) fn run_limited_with_read_check(
    kind: ProbeKind,
    command: &mut Command,
    timeout: Duration,
    limits: Limits,
    cancellation: &ProbeCancellation,
    mut check_read: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<Output> {
    cancellation.check()?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid probe deadline"))?;
    let group = ProcessGroup::create()?;
    let mut child = spawn(command, &group, kind).inspect_err(|error| {
        if is_cleanup_unconfirmed(error) {
            cancellation.mark_cleanup_unconfirmed();
        }
    })?;
    #[cfg(all(windows, feature = "dev-tools"))]
    let acceptance_phase = match native_probe_quit_phase().as_deref() {
        Some(phase @ ("support" | "audio"))
            if matches!(kind, ProbeKind::Ffmpeg)
                && command
                    .get_args()
                    .any(|arg| arg == "testsrc2=size=16x16:rate=1") =>
        {
            Some(phase.to_owned())
        }
        _ => None,
    };
    let result = (|| {
        #[cfg(all(windows, feature = "dev-tools"))]
        if acceptance_phase.is_some() {
            cancellation.observe_acceptance_child(&child)?;
        }
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("missing probe stdout"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| io::Error::other("missing probe stderr"))?;
        pipes::prepare(&stdout)?;
        pipes::prepare(&stderr)?;
        let mut stdout = Some(stdout);
        let mut stderr = Some(stderr);
        let mut out = Vec::new();
        let mut err = Vec::new();
        loop {
            cancellation.check()?;
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("{} exceeded {} ms", kind.label(), timeout.as_millis()),
                ));
            }
            let progressed_out = drain_turn(
                kind,
                &mut stdout,
                &mut out,
                limits.stdout,
                "stdout",
                |pipe, buffer| {
                    check_read("stdout")?;
                    pipes::read(pipe, buffer)
                },
            )?;
            let progressed_err = drain_turn(
                kind,
                &mut stderr,
                &mut err,
                limits.stderr,
                "stderr",
                |pipe, buffer| {
                    check_read("stderr")?;
                    pipes::read(pipe, buffer)
                },
            )?;
            // EOF must be observed on both pipes before reaping the leader.
            // An inherited writer keeps the drain under the same deadline.
            if stdout.is_none()
                && stderr.is_none()
                && let Some(status) = child.try_wait()?
            {
                return Ok(Output {
                    status,
                    stdout: out,
                    stderr: err,
                });
            }
            if !progressed_out && !progressed_err {
                thread::sleep(POLL_INTERVAL);
            }
        }
    })();
    match result {
        Ok(output) => {
            // Both EOFs and direct-child exit do not rule out a descendant
            // which closed its inherited handles but is still running.
            #[cfg(windows)]
            if let Err(error) = group.wait_for_empty(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(500)),
            ) {
                let error = io::Error::other(format!(
                    "{} exited but its Job Object was not confirmed empty: {error}",
                    kind.label()
                ));
                cleanup_owned_probe(child, group, kind, cancellation, &error, stop)?;
                return Err(error);
            }
            Ok(output)
        }
        Err(error) => {
            // The closure's local read handles are closed before cleanup.
            #[cfg(all(windows, feature = "dev-tools"))]
            let child_id = child.id();
            cleanup_owned_probe(child, group, kind, cancellation, &error, stop)?;
            #[cfg(all(windows, feature = "dev-tools"))]
            if let Some(phase) = acceptance_phase
                && error.kind() == io::ErrorKind::Interrupted
                && cancellation.cleanup_confirmed()
            {
                // stop() has already reaped the direct child and confirmed
                // the owned Windows Job Object has zero active processes.
                println!(
                    "B6B2_PROBE_CANCELLED phase={phase} pid={child_id} cleanup_confirmed=true"
                );
            }
            Err(error)
        }
    }
}
