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
    preparing: bool,
    worker: Option<RecordingWaitHandle>,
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
    pub(crate) fn begin_start(&self) -> io::Result<RecordingStartPermit> {
        let mut state = self.lock()?;
        if state.closing || state.preparing {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "recording preparation or application exit is still in progress",
            ));
        }
        if let Some(worker) = state.worker.as_ref() {
            confirm_cleanup(worker.wait_for_completion(Duration::ZERO)?)?;
        }
        state.worker = None;
        state.preparing = true;
        Ok(RecordingStartPermit { gate: self.clone() })
    }

    /// Seal admission before signalling any worker. Duplicate quit requests
    /// do not start additional waiters.
    pub(crate) fn begin_shutdown(&self) -> io::Result<bool> {
        let mut state = self.lock()?;
        if state.closing {
            return Ok(false);
        }
        state.closing = true;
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
            let (preparing, worker) = {
                let state = self.lock()?;
                if !state.closing {
                    return Err(io::Error::other("recording exit admission is not sealed"));
                }
                (state.preparing, state.worker.clone())
            };
            if !preparing {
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
                    "recording startup cleanup not yet confirmed",
                ));
            }
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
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

/// Kept by the preparation task, not by its UI generation. Dropping a
/// cancelled/stale task releases the slot only after its preparation ends.
pub(crate) struct RecordingStartPermit {
    gate: RecordingExitGate,
}

impl RecordingStartPermit {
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
        cancellation.check()?;
        if state.closing || !state.preparing || state.worker.is_some() {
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
            state.preparing = false;
        }
    }
}

#[cfg(test)]
#[path = "exit_gate_tests.rs"]
mod tests;
