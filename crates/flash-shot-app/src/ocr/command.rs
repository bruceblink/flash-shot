//! OCR-specific policy for the bounded read-only probe executor.
use crate::bounded_probe::{self, Limits, ProbeKind};
use std::{
    io,
    process::{Command, Output},
    time::Duration,
};

pub(crate) use crate::bounded_probe::{
    ProbeCancellation as OcrCancellation, ProbeCancellationSource as OcrCancellationSource,
};

const STDOUT_LIMIT: usize = 8 * 1024 * 1024;
const STDERR_LIMIT: usize = 1024 * 1024;

pub(super) fn run(
    command: &mut Command,
    timeout: Duration,
    cancellation: &OcrCancellation,
) -> io::Result<Output> {
    bounded_probe::run_limited(
        ProbeKind::Ocr,
        command,
        timeout,
        Limits {
            stdout: STDOUT_LIMIT,
            stderr: STDERR_LIMIT,
        },
        cancellation,
    )
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
