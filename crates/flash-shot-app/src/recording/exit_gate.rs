//! Serialize recording preparation, worker registration and application quit.
//!
//! One permit may be outstanding even if the UI has cancelled its operation.
//! Closing admission and launching/registering a worker use the same lock.
//! The exit waiter never relies on the UI event queue or a late GPUI callback.

use super::{
    FfmpegCapabilities, ProbeCancellation, RecordingCompletion, RecordingControl, RecordingRequest,
    RecordingWaitHandle, start_recording,
};
use std::{
    io,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

/// Ten seconds for normal FFmpeg finalization plus a bounded observation
/// allowance. An unconfirmed result must defer ordinary application quit.
pub(crate) const RECORDING_QUIT_WAIT: Duration = Duration::from_secs(15);

#[derive(Default)]
struct State {
    closing: bool,
    preparing: Option<ProbeCancellation>,
    probes: Vec<ProbeEntry>,
    // Admission bounds this list to the already outstanding permits.
    // Preserve each failed request, not just the first diagnostic.
    probe_failures: Vec<ProbeFailure>,
    worker: Option<RecordingWaitHandle>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RecordingProbeKind {
    Support,
    Audio,
}

struct ProbeEntry {
    kind: RecordingProbeKind,
    token: ProbeCancellation,
}

#[derive(Clone)]
struct ProbeFailure {
    message: String,
    // An unwind has no verified ownership/return boundary and is permanent.
    // A normal executor error may still own the original Windows resources.
    recovery: Option<ProbeCancellation>,
}

impl State {
    fn check_probe_failure(&self) -> io::Result<()> {
        if let Some(failure) = self.probe_failures.first() {
            return Err(io::Error::other(failure.message.clone()));
        }
        Ok(())
    }

    fn retain_probe_failure(&mut self, message: String, recovery: Option<ProbeCancellation>) {
        self.probe_failures.push(ProbeFailure { message, recovery });
    }
}

#[derive(Clone, Default)]
pub(crate) struct RecordingExitGate(Arc<Mutex<State>>);

impl RecordingExitGate {
    fn lock(&self) -> io::Result<std::sync::MutexGuard<'_, State>> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("recording exit gate lock poisoned"))
    }

    /// Admit at most one recording preparation/worker. The preceding UI
    /// operation may have been cancelled, but its resources still count.
    pub(crate) fn begin_start(
        &self,
        token: &ProbeCancellation,
    ) -> io::Result<RecordingStartPermit> {
        let mut state = self.lock()?;
        state.check_probe_failure()?;
        token.check()?;
        if state.closing || state.preparing.is_some() || !state.probes.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "recording preparation or application exit is still in progress",
            ));
        }
        if let Some(worker) = state.worker.as_ref() {
            confirm_cleanup(worker.wait_for_completion(Duration::ZERO)?)?;
        }
        state.worker = None;
        state.preparing = Some(token.clone());
        Ok(RecordingStartPermit {
            gate: self.clone(),
            token: token.clone(),
            probing: false,
        })
    }

    /// A cancelled UI operation is still admitted until its background task
    /// actually returns a cleanup receipt (or is dropped before starting).
    pub(crate) fn begin_probe(
        &self,
        kind: RecordingProbeKind,
        token: &ProbeCancellation,
    ) -> io::Result<RecordingProbePermit> {
        let mut state = self.lock()?;
        state.check_probe_failure()?;
        token.check()?;
        if state.closing
            || state.preparing.is_some()
            || state
                .probes
                .iter()
                .any(|entry| entry.kind == kind || entry.token.same_request(token))
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "recording probe or application exit is still in progress",
            ));
        }
        if let Some(worker) = state.worker.as_ref() {
            confirm_cleanup(worker.wait_for_completion(Duration::ZERO)?)?;
        }
        state.probes.push(ProbeEntry {
            kind,
            token: token.clone(),
        });
        Ok(RecordingProbePermit {
            gate: self.clone(),
            kind,
            token: token.clone(),
            running: false,
        })
    }

    /// Seal admission before signalling any worker. Duplicate quit requests
    /// do not start additional waiters.
    pub(crate) fn begin_shutdown(&self) -> io::Result<bool> {
        let mut state = self.lock()?;
        if state.closing {
            return Ok(false);
        }
        state.closing = true;
        if let Some(token) = &state.preparing {
            token.signal();
        }
        for probe in &state.probes {
            probe.token.signal();
        }
        if let Some(worker) = state.worker.as_ref() {
            worker.request_stop();
        }
        Ok(true)
    }

    /// Reopen only after the current shutdown waiter has returned. A pending
    /// old permit/worker remains tracked and prevents another start.
    pub(crate) fn reopen(&self) -> io::Result<()> {
        self.lock()?.closing = false;
        Ok(())
    }

    /// Wait for startup to relinquish its permit and any registered worker
    /// to report verified cleanup/publication and exit. A timeout is not
    /// a success receipt. No lock is held during a potentially long wait.
    pub(crate) fn wait_for_shutdown(
        &self,
        timeout: Duration,
    ) -> io::Result<Option<RecordingCompletion>> {
        let deadline = Instant::now().checked_add(timeout).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid recording exit deadline",
            )
        })?;
        loop {
            let (pending, worker, failures) = {
                let state = self.lock()?;
                if !state.closing {
                    return Err(io::Error::other("recording exit admission is not sealed"));
                }
                (
                    state.preparing.is_some() || !state.probes.is_empty(),
                    state.worker.clone(),
                    state.probe_failures.clone(),
                )
            };
            if !pending {
                // All permits have returned. Recovery never races an active
                // executor, and the gate mutex is not held during OS waits.
                self.retry_probe_failures(failures, deadline)?;
                return worker
                    .map(|worker| {
                        worker.request_stop();
                        let completion = worker.wait_for_completion(
                            deadline.saturating_duration_since(Instant::now()),
                        )?;
                        confirm_cleanup(completion)
                    })
                    .transpose();
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "recording startup or probe cleanup not yet confirmed",
                ));
            }
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
    }

    fn retry_probe_failures(
        &self,
        failures: Vec<ProbeFailure>,
        deadline: Instant,
    ) -> io::Result<()> {
        let mut first_error = None;
        for failure in failures {
            let Some(token) = failure.recovery else {
                first_error.get_or_insert_with(|| io::Error::other(failure.message));
                continue;
            };
            match token.retry_cleanup(deadline.saturating_duration_since(Instant::now())) {
                Ok(()) => {
                    let mut state = self.lock()?;
                    if !state.closing {
                        return Err(io::Error::other("recording exit admission is not sealed"));
                    }
                    // Clear only this exact recovered request. An unrelated
                    // permanent or still-unconfirmed fault must remain.
                    state.probe_failures.retain(|entry| {
                        !entry
                            .recovery
                            .as_ref()
                            .is_some_and(|other| other.same_request(&token))
                    });
                }
                Err(error) => {
                    first_error.get_or_insert_with(|| {
                        io::Error::other(format!("{}: {error}", failure.message))
                    });
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        let state = self.lock()?;
        if !state.closing {
            return Err(io::Error::other("recording exit admission is not sealed"));
        }
        state.check_probe_failure()
    }
}

fn confirm_cleanup(mut completion: RecordingCompletion) -> io::Result<RecordingCompletion> {
    if let RecordingCompletion::Abandoned {
        message,
        staging,
        staging_removed,
        resources_released,
    } = &mut completion
    {
        // Do not automatically delete a path after a failed first removal:
        // it might have been replaced. A user may remove the exact staging
        // file after resources are confirmed, then retry ordinary quit.
        if *resources_released
            && !*staging_removed
            && let Err(error) = std::fs::symlink_metadata(&*staging)
            && error.kind() == io::ErrorKind::NotFound
        {
            *staging_removed = true;
        }
        if !*resources_released || !*staging_removed {
            return Err(io::Error::other(format!(
                "recording cleanup unconfirmed: {message}; resources_released={resources_released}; staging={}",
                staging.display()
            )));
        }
    }
    Ok(completion)
}

/// The background task, not the UI completion callback, owns this permit.
/// A panic during a running probe or a sticky resource failure must never
/// become an ordinary successful shutdown receipt.
pub(crate) struct RecordingProbePermit {
    gate: RecordingExitGate,
    kind: RecordingProbeKind,
    token: ProbeCancellation,
    running: bool,
}

impl RecordingProbePermit {
    pub(crate) fn run<T>(
        mut self,
        probe: impl FnOnce(&ProbeCancellation) -> io::Result<T>,
    ) -> io::Result<T> {
        self.token.check()?;
        self.running = true;
        let result = probe(&self.token);
        self.running = false;
        result
    }
}

impl Drop for RecordingProbePermit {
    fn drop(&mut self) {
        if let Ok(mut state) = self.gate.lock() {
            if self.running || !self.token.cleanup_confirmed() {
                state.retain_probe_failure(
                    format!("{:?} probe resource cleanup unconfirmed", self.kind),
                    (!self.running).then(|| self.token.clone()),
                );
            }
            state
                .probes
                .retain(|entry| !entry.token.same_request(&self.token));
        }
    }
}

/// Kept by the preparation task, not by its UI generation. Dropping a
/// cancelled/stale task releases the slot only after its preparation ends.
pub(crate) struct RecordingStartPermit {
    gate: RecordingExitGate,
    token: ProbeCancellation,
    probing: bool,
}

impl RecordingStartPermit {
    pub(crate) fn run_probe<T>(
        &mut self,
        probe: impl FnOnce(&ProbeCancellation) -> io::Result<T>,
    ) -> io::Result<T> {
        self.token.check()?;
        self.probing = true;
        let result = probe(&self.token);
        self.probing = false;
        result
    }

    pub(crate) fn start(
        self,
        capabilities: FfmpegCapabilities,
        request: RecordingRequest,
        cancellation: &ProbeCancellation,
    ) -> io::Result<RecordingControl> {
        self.register(cancellation, || start_recording(capabilities, request))
    }

    fn register(
        &self,
        cancellation: &ProbeCancellation,
        launch: impl FnOnce() -> io::Result<RecordingControl>,
    ) -> io::Result<RecordingControl> {
        let mut state = self.gate.lock()?;
        self.token.check()?;
        cancellation.check()?;
        if state.closing
            || !state
                .preparing
                .as_ref()
                .is_some_and(|token| token.same_request(&self.token))
            || state.worker.is_some()
        {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "recording startup admission revoked",
            ));
        }
        // Only the Rust worker thread is created here, not a blocking FFmpeg
        // probe or device open. Register before releasing the same lock that
        // seals admission on Quit. A late UI result cannot escape tracking.
        let control = launch()?;
        state.worker = Some(control.wait_handle());
        Ok(control)
    }
}

impl Drop for RecordingStartPermit {
    fn drop(&mut self) {
        if let Ok(mut state) = self.gate.lock() {
            if self.probing || !self.token.cleanup_confirmed() {
                state.retain_probe_failure(
                    "recording startup probe resource cleanup unconfirmed".to_owned(),
                    (!self.probing).then(|| self.token.clone()),
                );
            }
            if state
                .preparing
                .as_ref()
                .is_some_and(|token| token.same_request(&self.token))
            {
                state.preparing = None;
            }
        }
    }
}

#[cfg(test)]
#[path = "exit_gate_tests.rs"]
mod tests;
