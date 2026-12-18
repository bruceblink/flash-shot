//! Process-level single-instance ownership.

use std::io;

#[cfg(windows)]
mod platform {
    use super::io;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
        System::Threading::CreateMutexW,
    };

    const MUTEX_NAME: &str = "Local\\BruceBlink.FlashShot.SingleInstance";

    pub struct SingleInstance {
        handle: HANDLE,
    }

    impl SingleInstance {
        pub fn acquire() -> io::Result<Option<Self>> {
            let name: Vec<u16> = MUTEX_NAME.encode_utf16().chain(Some(0)).collect();
            // SAFETY: the name is NUL terminated and the returned handle is owned here.
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
            if handle.is_null() {
                return Err(io::Error::last_os_error());
            }

            // SAFETY: GetLastError is read immediately after CreateMutexW.
            if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                // SAFETY: CreateMutexW returned this valid handle to us.
                unsafe { CloseHandle(handle) };
                return Ok(None);
            }
            Ok(Some(Self { handle }))
        }
    }

    impl Drop for SingleInstance {
        fn drop(&mut self) {
            // SAFETY: this handle is owned by the guard and closed exactly once.
            unsafe { CloseHandle(self.handle) };
        }
    }
}

#[cfg(unix)]
mod platform {
    use super::io;
    use directories::ProjectDirs;
    use std::{
        fs::{self, File, OpenOptions},
        os::fd::AsRawFd,
        path::{Path, PathBuf},
    };

    const PROFILE_DIR_ENV: &str = "FLASH_SHOT_PROFILE_DIR";
    const LOCK_FILE_NAME: &str = "flash-shot.lock";

    /// Unix 进程锁持有一个打开的文件，文件描述符关闭后由操作系统释放锁。
    pub struct SingleInstance {
        lock_file: File,
    }

    impl SingleInstance {
        pub fn acquire() -> io::Result<Option<Self>> {
            acquire_at(&lock_path()?)
        }
    }

    /// 使用测试 profile 时将锁放入同一隔离数据目录，否则使用系统应用数据目录。
    fn lock_path() -> io::Result<PathBuf> {
        if let Some(root) = std::env::var_os(PROFILE_DIR_ENV).filter(|root| !root.is_empty()) {
            return Ok(PathBuf::from(root).join("data").join(LOCK_FILE_NAME));
        }
        let project = ProjectDirs::from("com", "BruceBlink", "Flash Shot").ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "application directories unavailable for single-instance lock",
            )
        })?;
        Ok(project.data_dir().join(LOCK_FILE_NAME))
    }

    /// 以非阻塞独占方式领取锁；已有进程持有锁时返回 `None`，避免重复启动。
    pub(super) fn acquire_at(path: &Path) -> io::Result<Option<SingleInstance>> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let lock_file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(path)?;
        // SAFETY: 文件描述符由 lock_file 持有，调用期间仍然有效；LOCK_NB 避免阻塞启动线程。
        if unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Some(SingleInstance { lock_file }));
        }
        let error = io::Error::last_os_error();
        if is_lock_busy(&error) {
            return Ok(None);
        }
        Err(error)
    }

    fn is_lock_busy(error: &io::Error) -> bool {
        matches!(
            error.raw_os_error(),
            Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK
        )
    }

    impl Drop for SingleInstance {
        fn drop(&mut self) {
            // SAFETY: 文件描述符仍由 self 持有；关闭文件时内核也会释放锁。
            let _ = unsafe { libc::flock(self.lock_file.as_raw_fd(), libc::LOCK_UN) };
        }
    }
}

#[cfg(all(not(windows), not(unix)))]
mod platform {
    use super::io;

    pub struct SingleInstance;

    impl SingleInstance {
        pub fn acquire() -> io::Result<Option<Self>> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "single-instance locking is not implemented on this platform",
            ))
        }
    }
}

pub use platform::SingleInstance;

#[cfg(all(test, unix))]
mod tests {
    use super::platform::acquire_at;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn test_lock_path(name: &str) -> (PathBuf, PathBuf) {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock must be after the Unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("flash-shot-single-instance-{name}-{suffix}"));
        (root.clone(), root.join("nested").join("flash-shot.lock"))
    }

    // 使用同一路径的两个文件描述符验证第二个启动者不会取得锁。
    #[test]
    fn unix_lock_rejects_a_second_owner_and_releases_after_drop() {
        let (root, path) = test_lock_path("contention");
        let first = acquire_at(&path).expect("first owner should open the lock");
        assert!(first.is_some());
        assert!(
            acquire_at(&path)
                .expect("a busy lock should be reported without an I/O failure")
                .is_none()
        );

        drop(first);
        assert!(
            acquire_at(&path)
                .expect("the lock should be reusable after the owner exits")
                .is_some()
        );
        fs::remove_dir_all(root).expect("test lock directory should be removable");
    }

    // 父路径不是目录时必须返回文件系统错误，不能静默降级为无锁启动。
    #[test]
    fn unix_lock_preserves_parent_creation_errors() {
        let (root, path) = test_lock_path("invalid-parent");
        fs::write(&root, b"not a directory").expect("test blocker should be writable");

        let result = acquire_at(&path);
        let error: std::io::Error = match result {
            Err(error) => error,
            Ok(_) => panic!("a file parent must reject lock creation"),
        };
        assert_eq!(error.kind(), std::io::ErrorKind::NotADirectory);
        fs::remove_file(root).expect("test blocker should be removable");
    }
}
