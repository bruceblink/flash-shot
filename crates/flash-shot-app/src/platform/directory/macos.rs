//! Opens directories in Finder through NSWorkspace.

use objc2_app_kit::NSWorkspace;
use objc2_foundation::NSString;
use std::{fs, io, path::Path};

/// Requests Finder to open an existing directory without selecting a file.
pub fn open(path: &Path) -> io::Result<()> {
    open_with(path, |directory| {
        let directory = NSString::from_str(directory);
        NSWorkspace::sharedWorkspace().selectFile_inFileViewerRootedAtPath(None, &directory)
    })
}

/// Prepares the path before handing it to the file manager.
fn open_with(path: &Path, open_directory: impl FnOnce(&str) -> bool) -> io::Result<()> {
    let directory = prepare_directory(path)?;
    if open_directory(&directory) {
        Ok(())
    } else {
        Err(io::Error::other("could not open directory in Finder"))
    }
}

fn prepare_directory(path: &Path) -> io::Result<String> {
    if path.as_os_str().is_empty() || path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid directory path",
        ));
    }
    let path = std::path::absolute(path)?;
    let text = path.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "directory path is not valid UTF-8",
        )
    })?;
    if !fs::metadata(&path)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            "path is not a directory",
        ));
    }
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::open_with;
    use std::{
        fs, io,
        path::{Path, PathBuf},
        sync::atomic::{AtomicUsize, Ordering},
    };

    static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new() -> Self {
            let id = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("flash-shot-directory-{}-{id}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn passes_absolute_unicode_directory_to_the_open_action() {
        let root = TestDirectory::new();
        let directory = root.0.join("截图 files");
        fs::create_dir(&directory).unwrap();
        let mut received = None;
        open_with(&directory, |path| {
            received = Some(path.to_owned());
            true
        })
        .unwrap();
        assert_eq!(received.as_deref(), directory.to_str());
    }

    #[test]
    fn resolves_relative_directories_without_changing_the_working_directory() {
        let mut received = None;
        open_with(Path::new("."), |path| {
            received = Some(PathBuf::from(path));
            true
        })
        .unwrap();
        let received = received.unwrap();
        assert!(received.is_absolute());
        assert_eq!(
            received.canonicalize().unwrap(),
            std::env::current_dir().unwrap()
        );
    }

    #[test]
    fn rejects_invalid_missing_and_file_paths_before_opening() {
        let root = TestDirectory::new();
        let file = root.0.join("image.png");
        fs::write(&file, b"test").unwrap();
        for (path, kind) in [
            (PathBuf::from(""), io::ErrorKind::InvalidInput),
            (PathBuf::from("bad\0path"), io::ErrorKind::InvalidInput),
            (root.0.join("missing"), io::ErrorKind::NotFound),
            (file, io::ErrorKind::NotADirectory),
        ] {
            let error = open_with(&path, |_| panic!("must not open")).unwrap_err();
            assert_eq!(error.kind(), kind);
        }
    }

    #[test]
    fn rejects_paths_that_cannot_be_represented_in_an_nsstring() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

        let path = Path::new(OsStr::from_bytes(b"invalid-\xff"));
        let error = open_with(path, |_| panic!("must not open")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(!error.to_string().contains("invalid-"));
    }

    #[test]
    fn workspace_rejection_returns_a_non_sensitive_error() {
        let root = TestDirectory::new();
        let error = open_with(&root.0, |_| false).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert!(!error.to_string().contains(root.0.to_str().unwrap()));
    }
}
