//! Failure recovery for the two files of an editable project.
//!
//! Both new files are prepared before publication. A failed sidecar replacement
//! restores the old PNG (or removes the newly created PNG). This is not a
//! crash-atomic transaction, nor a lock against other applications writing the
//! same destination.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use super::annotation_sidecar_path;
use crate::domain::{annotation::AnnotationDocument, geometry::PhysicalRect};
use crate::image::{CaptureFrame, replace_file, write_export_file};

static PROJECT_SAVE_LOCK: Mutex<()> = Mutex::new(());
const MAX_STAGE_ATTEMPTS: usize = 32;

pub(super) fn save(
    frame: &CaptureFrame,
    document: &AnnotationDocument,
    image: &Path,
) -> io::Result<()> {
    save_with(
        frame,
        document,
        image,
        |path, json| write_export_file(path, |file| file.write_all(json)),
        replace_file,
    )
}

fn save_with(
    frame: &CaptureFrame,
    document: &AnnotationDocument,
    image: &Path,
    prepare_sidecar: impl FnOnce(&Path, &[u8]) -> io::Result<()>,
    mut publish: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let _guard = PROJECT_SAVE_LOCK
        .lock()
        .map_err(|_| io::Error::other("editable project save lock is poisoned"))?;
    if !image
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "editable project requires a PNG path",
        ));
    }
    let sidecar = annotation_sidecar_path(image);
    let local_bounds = PhysicalRect {
        left: 0,
        top: 0,
        right: i32::try_from(frame.width)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "frame width overflow"))?,
        bottom: i32::try_from(frame.height)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "frame height overflow"))?,
    };
    let local_document = document
        .rebased_to(local_bounds)
        .map_err(io::Error::other)?;
    let json = local_document.to_json().map_err(io::Error::other)?;
    let had_image = regular_file_exists(image)?;
    regular_file_exists(&sidecar)?;
    let parent = image
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let stage = reserve_stage(parent, || {
        format!(".flash-shot-project-{}.tmp", uuid::Uuid::now_v7())
    })?;
    let next_image = stage.join("next.png");
    let next_sidecar = stage.join("next.annotations.json");
    let backup = stage.join("original.png");
    let mut keep_backup = false;

    let result = (|| {
        frame.save_png(&next_image)?;
        prepare_sidecar(&next_sidecar, json.as_bytes())?;
        if had_image {
            // Stream the existing bytes into a separately owned, synchronized backup.
            // Never move the old target out of the user's directory during preparation.
            write_export_file(&backup, |file| {
                io::copy(&mut File::open(image)?, file)?;
                Ok(())
            })?;
        }
        publish(&next_image, image)?;
        if let Err(original) = publish(&next_sidecar, &sidecar) {
            let restored = if had_image {
                publish(&backup, image)
            } else {
                fs::remove_file(image)
            };
            if let Err(recovery) = restored {
                keep_backup = had_image;
                let recovery_location = if had_image { &backup } else { image };
                return Err(io::Error::new(
                    original.kind(),
                    format!(
                        "sidecar publication failed: {original}; PNG recovery failed: {recovery}; recovery file: {}",
                        recovery_location.display()
                    ),
                ));
            }
            return Err(original);
        }
        Ok(())
    })();

    // Remove only names created inside our exclusive stage. Never recursively remove a
    // directory containing an unknown entry or erase a backup needed for recovery.
    let mut cleanup_errors = Vec::new();
    for path in [&next_image, &next_sidecar, &backup] {
        if keep_backup && path == &backup {
            continue;
        }
        if let Err(error) = fs::remove_file(path)
            && error.kind() != io::ErrorKind::NotFound
        {
            cleanup_errors.push(format!("{}: {error}", path.display()));
        }
    }
    if !keep_backup && let Err(error) = fs::remove_dir(&stage) {
        cleanup_errors.push(format!("{}: {error}", stage.display()));
    }
    if cleanup_errors.is_empty() {
        return result;
    }
    let detail = cleanup_errors.join("; ");
    match result {
        Ok(()) => Err(io::Error::other(format!(
            "project saved, but staging cleanup failed: {detail}"
        ))),
        Err(error) => Err(io::Error::new(
            error.kind(),
            format!("{error}; staging cleanup failed: {detail}"),
        )),
    }
}

/// Reject non-regular entries (including symlinks) before changing either member.
fn regular_file_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => Ok(true),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("project member is not a regular file: {}", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn reserve_stage(parent: &Path, mut name: impl FnMut() -> String) -> io::Result<PathBuf> {
    for _ in 0..MAX_STAGE_ATTEMPTS {
        let path = parent.join(name());
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!(
            "could not reserve project staging directory in {}",
            parent.display()
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::PixelFormat;
    use std::{sync::Arc, time::Duration};

    struct Fixture {
        dir: PathBuf,
        image: PathBuf,
        frame: CaptureFrame,
        document: AnnotationDocument,
    }
    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("flash-shot-b3-{}", uuid::Uuid::now_v7()));
            fs::create_dir(&dir).unwrap();
            let image = dir.join("capture.png");
            let bounds = PhysicalRect {
                left: 0,
                top: 0,
                right: 2,
                bottom: 1,
            };
            let frame = CaptureFrame {
                bounds,
                width: 2,
                height: 1,
                stride: 8,
                format: PixelFormat::Bgra8,
                pixels: Arc::from([1, 2, 3, 255, 4, 5, 6, 255]),
                capture_duration: Duration::ZERO,
                cpu_copy_count: 1,
            };
            let document = AnnotationDocument::new(bounds).unwrap();
            Self {
                dir,
                image,
                frame,
                document,
            }
        }
        fn sidecar(&self) -> PathBuf {
            annotation_sidecar_path(&self.image)
        }
        fn old(&self) {
            fs::write(&self.image, b"old png bytes").unwrap();
            fs::write(self.sidecar(), b"old annotation bytes").unwrap();
        }
        fn assert_old(&self, existing: bool) {
            if existing {
                assert_eq!(fs::read(&self.image).unwrap(), b"old png bytes");
                assert_eq!(fs::read(self.sidecar()).unwrap(), b"old annotation bytes");
            } else {
                assert!(!self.image.exists());
                assert!(!self.sidecar().exists());
            }
            assert_eq!(
                fs::read_dir(&self.dir).unwrap().count(),
                if existing { 2 } else { 0 }
            );
        }
        fn retry(&self) {
            save(&self.frame, &self.document, &self.image).unwrap();
            let (_, frame, doc, warning) = super::super::open_image_project(&self.image).unwrap();
            assert_eq!(&*frame.pixels, &*self.frame.pixels);
            assert_eq!(doc, Some(self.document.clone()));
            assert!(warning.is_none());
            assert_eq!(fs::read_dir(&self.dir).unwrap().count(), 2);
        }
        fn with_publish(
            &self,
            publish: impl FnMut(&Path, &Path) -> io::Result<()>,
        ) -> io::Result<()> {
            save_with(
                &self.frame,
                &self.document,
                &self.image,
                |path, json| write_export_file(path, |file| file.write_all(json)),
                publish,
            )
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn editable_project_sidecar_publish_failure_restores_old_or_removes_new_png() {
        for existing in [false, true] {
            let f = Fixture::new();
            if existing {
                f.old();
            }
            let error = f
                .with_publish(|from, to| {
                    if to == f.sidecar() {
                        assert_eq!(fs::read(&f.image).unwrap(), f.frame.encode_png().unwrap());
                        return Err(io::Error::other("injected sidecar publication"));
                    }
                    replace_file(from, to)
                })
                .unwrap_err();
            assert!(error.to_string().contains("injected sidecar publication"));
            f.assert_old(existing);
            f.retry();
        }
    }

    #[test]
    fn editable_project_partial_original_pairs_and_legacy_temps_survive_failure() {
        for (had_image, had_sidecar) in [(true, false), (false, true)] {
            let f = Fixture::new();
            if had_image {
                fs::write(&f.image, b"old png bytes").unwrap();
            }
            if had_sidecar {
                fs::write(f.sidecar(), b"old annotation bytes").unwrap();
            }
            let image_temp = f.image.with_extension("png.tmp");
            let sidecar_temp = f.sidecar().with_extension("json.tmp");
            fs::write(&image_temp, b"unrelated png temporary").unwrap();
            fs::write(&sidecar_temp, b"unrelated sidecar temporary").unwrap();
            let error = f
                .with_publish(|from, to| {
                    if to == f.sidecar() {
                        return Err(io::Error::other("injected sidecar publication"));
                    }
                    replace_file(from, to)
                })
                .unwrap_err();
            assert!(error.to_string().contains("injected sidecar publication"));
            if had_image {
                assert_eq!(fs::read(&f.image).unwrap(), b"old png bytes");
            } else {
                assert!(!f.image.exists());
            }
            if had_sidecar {
                assert_eq!(fs::read(f.sidecar()).unwrap(), b"old annotation bytes");
            } else {
                assert!(!f.sidecar().exists());
            }
            assert_eq!(fs::read(&image_temp).unwrap(), b"unrelated png temporary");
            assert_eq!(
                fs::read(&sidecar_temp).unwrap(),
                b"unrelated sidecar temporary"
            );
            assert_eq!(fs::read_dir(&f.dir).unwrap().count(), 3);
            fs::remove_file(image_temp).unwrap();
            fs::remove_file(sidecar_temp).unwrap();
            f.retry();
        }
    }

    #[test]
    fn editable_project_invalid_frame_keeps_existing_members() {
        let mut f = Fixture::new();
        f.old();
        let stride = f.frame.stride;
        f.frame.stride = 4;
        assert!(save(&f.frame, &f.document, &f.image).is_err());
        f.assert_old(true);
        f.frame.stride = stride;
        f.retry();
    }

    #[test]
    fn editable_project_partial_write_or_sync_failure_keeps_both_targets() {
        for existing in [false, true] {
            for fault in ["write", "sync"] {
                let f = Fixture::new();
                if existing {
                    f.old();
                }
                let error = save_with(
                    &f.frame,
                    &f.document,
                    &f.image,
                    |path, json| {
                        // Actual file writes followed by deterministic failure at the requested boundary.
                        // The production B10 writer also cleans up its own temporary on these failures.
                        write_export_file(path, |file| {
                            if fault == "write" {
                                file.write_all(&json[..json.len() / 2])?;
                            } else {
                                file.write_all(json)?;
                                file.sync_all()?;
                            }
                            Err(io::Error::other(format!("injected {fault} failure")))
                        })
                    },
                    |_, _| panic!("must not publish before both members are prepared"),
                )
                .unwrap_err();
                assert!(error.to_string().contains(fault));
                f.assert_old(existing);
                f.retry();
            }
        }
    }

    #[test]
    fn editable_project_image_publish_failure_preserves_both_targets() {
        for existing in [false, true] {
            let f = Fixture::new();
            if existing {
                f.old();
            }
            let error = f
                .with_publish(|_, to| {
                    assert_eq!(to, f.image);
                    Err(io::Error::other("injected image publication"))
                })
                .unwrap_err();
            assert!(error.to_string().contains("injected image publication"));
            f.assert_old(existing);
            f.retry();
        }
    }

    #[test]
    fn editable_project_failed_recovery_retains_and_reports_original_png() {
        let f = Fixture::new();
        f.old();
        let mut attempts = 0;
        let mut recovery_path = None;
        let error = f
            .with_publish(|from, to| {
                attempts += 1;
                if attempts == 1 {
                    return replace_file(from, to);
                }
                if attempts == 3 {
                    recovery_path = Some(from.to_owned());
                }
                Err(io::Error::other(if attempts == 2 {
                    "sidecar failure"
                } else {
                    "restore failure"
                }))
            })
            .unwrap_err();
        let recovery_path = recovery_path.unwrap();
        assert_eq!(attempts, 3);
        assert_eq!(fs::read(&recovery_path).unwrap(), b"old png bytes");
        assert_eq!(fs::read(f.sidecar()).unwrap(), b"old annotation bytes");
        let message = error.to_string();
        assert!(message.contains("sidecar failure"));
        assert!(message.contains("restore failure"));
        assert!(message.contains(&recovery_path.display().to_string()));
        assert_eq!(
            fs::read_dir(recovery_path.parent().unwrap())
                .unwrap()
                .count(),
            1
        );
        replace_file(&recovery_path, &f.image).unwrap();
        fs::remove_dir(recovery_path.parent().unwrap()).unwrap();
        f.assert_old(true);
        f.retry();
    }

    #[test]
    fn editable_project_stage_collision_preserves_unrelated_directory() {
        let f = Fixture::new();
        let collision = f.dir.join("existing.tmp");
        fs::create_dir(&collision).unwrap();
        fs::write(collision.join("original.png"), b"unrelated").unwrap();
        let mut names = ["existing.tmp", "owned.tmp"].into_iter();
        let stage = reserve_stage(&f.dir, || names.next().unwrap().into()).unwrap();
        assert_eq!(stage, f.dir.join("owned.tmp"));
        fs::remove_dir(stage).unwrap();
        let error = reserve_stage(&f.dir, || "existing.tmp".into()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            fs::read(collision.join("original.png")).unwrap(),
            b"unrelated"
        );
        fs::remove_dir_all(collision).unwrap();
        f.retry();
    }

    #[test]
    fn editable_project_invalid_member_does_not_modify_other_member() {
        let f = Fixture::new();
        fs::write(&f.image, b"old png bytes").unwrap();
        fs::create_dir(f.sidecar()).unwrap();
        fs::write(f.sidecar().join("preserve"), b"unrelated").unwrap();
        assert!(save(&f.frame, &f.document, &f.image).is_err());
        assert_eq!(fs::read(&f.image).unwrap(), b"old png bytes");
        assert_eq!(
            fs::read(f.sidecar().join("preserve")).unwrap(),
            b"unrelated"
        );
        assert_eq!(fs::read_dir(&f.dir).unwrap().count(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn editable_project_windows_locked_sidecar_restores_png_and_retries() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
        for had_image in [false, true] {
            let f = Fixture::new();
            if had_image {
                fs::write(&f.image, b"old png bytes").unwrap();
            }
            fs::write(f.sidecar(), b"old annotation bytes").unwrap();
            let locked = fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .open(f.sidecar())
                .unwrap();
            assert!(save(&f.frame, &f.document, &f.image).is_err());
            if had_image {
                assert_eq!(fs::read(&f.image).unwrap(), b"old png bytes");
            } else {
                assert!(!f.image.exists());
            }
            assert_eq!(fs::read(f.sidecar()).unwrap(), b"old annotation bytes");
            assert_eq!(
                fs::read_dir(&f.dir).unwrap().count(),
                if had_image { 2 } else { 1 }
            );
            drop(locked);
            f.retry();
        }
    }
}
