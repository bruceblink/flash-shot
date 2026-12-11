//! Temporary-file ownership for user-selected screenshot and annotation exports.

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::replace_file;

const MAX_TEMPORARY_ATTEMPTS: usize = 32;
static NEXT_EXPORT: AtomicU64 = AtomicU64::new(0);

fn next_temporary_name() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT_EXPORT.fetch_add(1, Ordering::Relaxed);
    format!(
        ".flash-shot-export-{}-{timestamp:x}-{sequence:x}.tmp",
        std::process::id()
    )
}

/// Claims a new sibling file without truncating or following an existing entry.
/// A collision is never owned by this save, even when it resembles our temporary name.
fn create_export_temporary(
    destination: &Path,
    mut next_name: impl FnMut() -> String,
) -> io::Result<(PathBuf, File)> {
    let destination_name = destination.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "export path must have a file name",
        )
    })?;
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    for _ in 0..MAX_TEMPORARY_ATTEMPTS {
        let candidate = parent.join(next_name());
        // Also exclude a case-only match on Windows if a caller supplies a temporary-looking
        // destination rather than a normal image or annotation extension.
        if candidate
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case(destination_name))
        {
            continue;
        }
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!(
            "could not reserve an export temporary file in {}",
            parent.display()
        ),
    ))
}

/// Writes a single export into an exclusively created sibling file, synchronizes its contents,
/// and replaces the destination only after the handle has closed.
///
/// The writer must flush any buffering before returning success. On an ordinary I/O error,
/// only the temporary file created by this invocation is removed. This is not a two-file
/// transaction or an overwrite-authorization policy.
pub fn write_export_file(
    destination: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let (temporary, file) = create_export_temporary(destination, next_temporary_name)?;
    finish_export_file(
        destination,
        temporary,
        file,
        write,
        File::sync_all,
        replace_file,
        |path| fs::remove_file(path),
    )
}

/// Keeps the write, sync, publication and cleanup boundaries separately testable.
fn finish_export_file(
    destination: &Path,
    temporary: PathBuf,
    mut file: File,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    sync: impl FnOnce(&File) -> io::Result<()>,
    publish: impl FnOnce(&Path, &Path) -> io::Result<()>,
    cleanup: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let prepared = write(&mut file).and_then(|()| sync(&file));
    // Windows requires the write handle to be released before replacement or removal.
    drop(file);
    let result = prepared.and_then(|()| publish(&temporary, destination));
    match result {
        Ok(()) => Ok(()),
        Err(original) => match cleanup(&temporary) {
            Ok(()) => Err(original),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(original),
            Err(error) => Err(io::Error::new(
                original.kind(),
                format!(
                    "{original}; could not remove export temporary file {}: {error}",
                    temporary.display()
                ),
            )),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, thread};

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("flash-shot-test-{}", next_temporary_name()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn collisions_are_not_owned_and_destination_is_never_used_as_a_temporary() {
        let directory = TestDirectory::new();
        let destination = directory.0.join("output.tmp");
        let collision = directory.0.join("reserved.tmp");
        fs::write(&collision, b"unrelated").unwrap();
        let mut candidates = ["reserved.tmp", "OUTPUT.TMP", "owned.tmp"].into_iter();
        let (temporary, mut file) =
            create_export_temporary(&destination, || candidates.next().unwrap().to_owned())
                .unwrap();
        assert_eq!(temporary, directory.0.join("owned.tmp"));
        file.write_all(b"new").unwrap();
        drop(file);
        assert_eq!(fs::read(&collision).unwrap(), b"unrelated");
        assert!(!destination.exists());
        assert_eq!(fs::read(&temporary).unwrap(), b"new");
    }

    #[test]
    fn repeated_collisions_are_bounded_and_preserve_existing_bytes() {
        let directory = TestDirectory::new();
        let collision = directory.0.join("reserved.tmp");
        fs::write(&collision, b"unrelated").unwrap();
        let mut attempts = 0;
        let error = create_export_temporary(&directory.0.join("capture.png"), || {
            attempts += 1;
            "reserved.tmp".to_owned()
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(attempts, MAX_TEMPORARY_ATTEMPTS);
        assert_eq!(fs::read(&collision).unwrap(), b"unrelated");
        assert_eq!(directory.names(), ["reserved.tmp"]);
    }

    #[test]
    fn concurrent_exports_use_distinct_temporary_files() {
        let directory = TestDirectory::new();
        let destination = directory.0.join("capture.png");
        let legacy = directory.0.join("capture.png.tmp");
        fs::write(&legacy, b"unrelated").unwrap();

        // Both workers retain their exclusively created files until both reservations complete.
        // No barrier or assumption that simultaneous Windows replacements both succeed.
        let ((first_path, first_file), (second_path, second_file)) = thread::scope(|scope| {
            let prepare = |contents: &[u8]| {
                let (path, mut file) =
                    create_export_temporary(&destination, next_temporary_name).unwrap();
                file.write_all(contents).unwrap();
                (path, file)
            };
            let first = scope.spawn(move || prepare(b"first"));
            let second = scope.spawn(move || prepare(b"second"));
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(first_path, second_path);
        assert_eq!(directory.names().len(), 3);
        assert!(!destination.exists());

        for (path, file, contents) in [
            (first_path, first_file, b"first".as_slice()),
            (second_path, second_file, b"second".as_slice()),
        ] {
            finish_export_file(
                &destination,
                path,
                file,
                |_| Ok(()),
                File::sync_all,
                replace_file,
                |path| fs::remove_file(path),
            )
            .unwrap();
            assert_eq!(fs::read(&destination).unwrap(), contents);
        }
        assert_eq!(fs::read(&legacy).unwrap(), b"unrelated");
        assert_eq!(directory.names(), ["capture.png", "capture.png.tmp"]);
    }

    #[cfg(unix)]
    #[test]
    fn temporary_candidate_symlink_is_not_followed_or_removed() {
        use std::os::unix::fs::symlink;

        let directory = TestDirectory::new();
        let destination = directory.0.join("capture.png");
        let unrelated = directory.0.join("unrelated");
        let collision = directory.0.join("reserved.tmp");
        fs::write(&unrelated, b"preserve").unwrap();
        symlink(&unrelated, &collision).unwrap();
        let mut candidates = ["reserved.tmp", "owned.tmp"].into_iter();

        let (temporary, file) =
            create_export_temporary(&destination, || candidates.next().unwrap().to_owned())
                .unwrap();
        assert_eq!(temporary, directory.0.join("owned.tmp"));
        finish_export_file(
            &destination,
            temporary,
            file,
            |file| file.write_all(b"new"),
            File::sync_all,
            replace_file,
            |path| fs::remove_file(path),
        )
        .unwrap();

        assert!(fs::symlink_metadata(&collision).unwrap().is_symlink());
        assert_eq!(fs::read_link(&collision).unwrap(), unrelated);
        assert_eq!(fs::read(&unrelated).unwrap(), b"preserve");
        assert_eq!(fs::read(&destination).unwrap(), b"new");
        assert_eq!(
            directory.names(),
            ["capture.png", "reserved.tmp", "unrelated"]
        );
    }

    #[test]
    fn write_sync_and_publish_errors_preserve_destination_and_clean_only_owned_file() {
        for failure in ["write", "sync", "publish"] {
            for existing in [false, true] {
                let directory = TestDirectory::new();
                let destination = directory.0.join("capture.png");
                let legacy = directory.0.join("capture.png.tmp");
                fs::write(&legacy, b"unrelated").unwrap();
                if existing {
                    fs::write(&destination, b"old").unwrap();
                }
                let (temporary, file) =
                    create_export_temporary(&destination, next_temporary_name).unwrap();
                let error = finish_export_file(
                    &destination,
                    temporary.clone(),
                    file,
                    |file| {
                        file.write_all(b"partial")?;
                        if failure == "write" {
                            return Err(io::Error::other("injected write"));
                        }
                        file.write_all(b" complete")
                    },
                    |file| {
                        if failure == "sync" {
                            Err(io::Error::other("injected sync"))
                        } else {
                            file.sync_all()
                        }
                    },
                    |from, to| {
                        assert_eq!(failure, "publish");
                        assert_eq!(from, temporary);
                        assert_eq!(to, destination);
                        Err(io::Error::other("injected publish"))
                    },
                    |path| fs::remove_file(path),
                )
                .unwrap_err();
                assert_eq!(error.to_string(), format!("injected {failure}"));
                assert!(!temporary.exists());
                assert_eq!(fs::read(&legacy).unwrap(), b"unrelated");
                if existing {
                    assert_eq!(fs::read(&destination).unwrap(), b"old");
                    assert_eq!(directory.names(), ["capture.png", "capture.png.tmp"]);
                } else {
                    assert!(!destination.exists());
                    assert_eq!(directory.names(), ["capture.png.tmp"]);
                }
                write_export_file(&destination, |file| file.write_all(b"retry")).unwrap();
                assert_eq!(fs::read(&destination).unwrap(), b"retry");
                assert_eq!(directory.names(), ["capture.png", "capture.png.tmp"]);
            }
        }
    }

    #[test]
    fn real_replacement_failure_removes_owned_temporary() {
        let directory = TestDirectory::new();
        let destination = directory.0.join("capture.png");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("preserve"), b"old").unwrap();
        let legacy = directory.0.join("capture.png.tmp");
        fs::write(&legacy, b"unrelated").unwrap();

        assert!(write_export_file(&destination, |file| file.write_all(b"new")).is_err());

        assert_eq!(fs::read(destination.join("preserve")).unwrap(), b"old");
        assert_eq!(fs::read(&legacy).unwrap(), b"unrelated");
        assert_eq!(directory.names(), ["capture.png", "capture.png.tmp"]);
    }

    #[test]
    fn cleanup_error_reports_owned_path_and_original_error_kind() {
        let directory = TestDirectory::new();
        let destination = directory.0.join("capture.png");
        fs::write(&destination, b"old").unwrap();
        let (temporary, file) = create_export_temporary(&destination, next_temporary_name).unwrap();
        let error = finish_export_file(
            &destination,
            temporary.clone(),
            file,
            |file| {
                file.write_all(b"partial")?;
                Err(io::Error::new(io::ErrorKind::WriteZero, "original write"))
            },
            |_| panic!("sync must not run after a write error"),
            |_, _| panic!("publish must not run after a write error"),
            |path| {
                assert_eq!(path, temporary);
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected cleanup",
                ))
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        let message = error.to_string();
        assert!(message.contains("original write"));
        assert!(message.contains("injected cleanup"));
        assert!(message.contains(&temporary.display().to_string()));
        assert_eq!(fs::read(&destination).unwrap(), b"old");
        assert_eq!(fs::read(&temporary).unwrap(), b"partial");
    }

    #[cfg(windows)]
    #[test]
    fn windows_destination_without_delete_sharing_is_preserved_and_retryable() {
        use std::os::windows::fs::OpenOptionsExt;

        let directory = TestDirectory::new();
        let destination = directory.0.join("capture.png");
        let legacy = directory.0.join("capture.png.tmp");
        fs::write(&destination, b"old").unwrap();
        fs::write(&legacy, b"unrelated").unwrap();
        // FILE_SHARE_READ | FILE_SHARE_WRITE, deliberately excluding FILE_SHARE_DELETE.
        let locked = OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2)
            .open(&destination)
            .unwrap();
        assert!(write_export_file(&destination, |file| file.write_all(b"new")).is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"old");
        assert_eq!(fs::read(&legacy).unwrap(), b"unrelated");
        assert_eq!(directory.names(), ["capture.png", "capture.png.tmp"]);
        drop(locked);
        write_export_file(&destination, |file| file.write_all(b"retry")).unwrap();
        assert_eq!(fs::read(&destination).unwrap(), b"retry");
        assert_eq!(directory.names(), ["capture.png", "capture.png.tmp"]);
    }
}
