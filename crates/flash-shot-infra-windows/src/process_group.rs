//! Owns a recording process tree for deterministic cleanup on Windows.

use std::{io, process::Child, time::Duration};

#[cfg(windows)]
mod platform {
    use super::{Child, Duration, io};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
            QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
        },
    };

    pub struct ProcessGroup {
        handle: HANDLE,
    }

    impl ProcessGroup {
        pub fn create() -> io::Result<Self> {
            // SAFETY: no name is supplied and the returned handle is owned by this value.
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: limits has the exact type and remains valid for the duration of the call.
            let configured = unsafe {
                SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    &limits as *const _ as *const _,
                    std::mem::size_of_val(&limits) as u32,
                )
            };
            if configured == 0 {
                // SAFETY: this handle was returned by CreateJobObjectW and is not yet closed.
                unsafe { CloseHandle(handle) };
                return Err(io::Error::last_os_error());
            }
            Ok(Self { handle })
        }

        pub fn assign(&self, child: &Child) -> io::Result<()> {
            // SAFETY: the job handle and child process handle are valid for this call.
            if unsafe { AssignProcessToJobObject(self.handle, child.as_raw_handle()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        /// Observe the kernel's active-process count for this owned Job Object.
        /// A successful TerminateJobObject call alone is not a completion receipt.
        pub fn wait_for_empty(&self, timeout: Duration) -> io::Result<()> {
            let deadline = std::time::Instant::now()
                .checked_add(timeout)
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid Job Object deadline")
                })?;
            loop {
                let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
                // SAFETY: accounting is an initialized buffer of the exact required size.
                let ok = unsafe {
                    QueryInformationJobObject(
                        self.handle,
                        JobObjectBasicAccountingInformation,
                        (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                        std::mem::size_of_val(&accounting) as u32,
                        std::ptr::null_mut(),
                    )
                };
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                if accounting.ActiveProcesses == 0 {
                    return Ok(());
                }
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "recording Job Object still has active processes",
                    ));
                }
                std::thread::sleep(remaining.min(Duration::from_millis(10)));
            }
        }

        pub fn terminate(&self) -> io::Result<()> {
            // SAFETY: this valid job handle is owned by this value.
            if unsafe { TerminateJobObject(self.handle, 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }

    impl Drop for ProcessGroup {
        fn drop(&mut self) {
            // SAFETY: close is called once for this owned Job Object handle. The configured limit
            // tears down any remaining child processes in the group.
            unsafe { CloseHandle(self.handle) };
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::{Child, Duration, io};

    pub struct ProcessGroup;

    impl ProcessGroup {
        pub fn create() -> io::Result<Self> {
            Ok(Self)
        }

        pub fn assign(&self, _child: &Child) -> io::Result<()> {
            Ok(())
        }

        // Non-Windows recording tests have no Job Object. Only the direct
        // child is tracked; this is not Unix descendant containment.
        pub fn wait_for_empty(&self, _timeout: Duration) -> io::Result<()> {
            Ok(())
        }

        pub fn terminate(&self) -> io::Result<()> {
            Ok(())
        }
    }
}

pub use platform::ProcessGroup;
