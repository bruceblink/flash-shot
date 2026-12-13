//! Final destination and overwrite authorization for the three explicit Save actions.
//!
//! A native file chooser confirms its selected pathname, not a different path
//! produced by extension normalization or a second project member. Keep the
//! normalized paths and the observed members together until the actual writer
//! runs. This is a pre-write recheck, not an atomic cross-process file lock.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use super::{annotation_document_path, annotation_sidecar_path, export_path, png_path};
use crate::i18n::{Locale, UiText};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app::workflow) enum ExplicitSaveKind {
    Image,
    Annotations,
    Project,
}

#[derive(Debug, Eq, PartialEq)]
struct FileStamp {
    len: u64,
    modified: SystemTime,
}

fn regular_member(path: &Path) -> io::Result<Option<FileStamp>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => Ok(Some(FileStamp {
            len: meta.len(),
            modified: meta.modified()?,
        })),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("save destination is not a regular file: {}", path.display()),
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[derive(Debug)]
pub(in crate::app::workflow) struct ExplicitSaveTarget {
    primary: PathBuf,
    primary_stamp: Option<FileStamp>,
    sidecar: Option<(PathBuf, Option<FileStamp>)>,
    confirmation_required: bool,
}

#[derive(Debug)]
pub(in crate::app::workflow) struct AuthorizedSaveTarget(ExplicitSaveTarget);

impl ExplicitSaveTarget {
    pub(in crate::app::workflow) fn resolve(
        selected: PathBuf,
        kind: ExplicitSaveKind,
    ) -> io::Result<Self> {
        if selected.file_name().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "save destination must have a file name",
            ));
        }
        let primary = match kind {
            ExplicitSaveKind::Image => export_path(selected),
            ExplicitSaveKind::Annotations => annotation_document_path(selected),
            ExplicitSaveKind::Project => png_path(selected),
        };
        let primary_stamp = regular_member(&primary)?;
        let sidecar = if kind == ExplicitSaveKind::Project {
            let path = annotation_sidecar_path(&primary);
            let stamp = regular_member(&path)?;
            Some((path, stamp))
        } else {
            None
        };
        // The chooser does not report whether it displayed an overwrite prompt.
        // Confirm every existing final member, even if the filename did not change:
        // a file may have appeared since the chooser checked the original path.
        // For a project, this includes a sidecar without a corresponding PNG.
        let confirmation_required =
            primary_stamp.is_some() || sidecar.as_ref().is_some_and(|(_, stamp)| stamp.is_some());
        Ok(Self {
            primary,
            primary_stamp,
            sidecar,
            confirmation_required,
        })
    }

    pub(in crate::app::workflow) const fn requires_confirmation(&self) -> bool {
        self.confirmation_required
    }

    pub(in crate::app::workflow) fn confirmation_detail(&self, locale: Locale) -> String {
        let describe = |path: &Path, exists: bool| {
            let action = locale.text(if exists {
                UiText::FinalSaveReplaceMember
            } else {
                UiText::FinalSaveCreateMember
            });
            format!("{action}: {}", path.display())
        };
        let primary = describe(&self.primary, self.primary_stamp.is_some());
        if let Some((path, stamp)) = &self.sidecar {
            format!("{primary}\n{}", describe(path, stamp.is_some()))
        } else {
            primary
        }
    }

    /// A rejected or dismissed confirmation never yields a writable target.
    pub(in crate::app::workflow) fn authorize(
        self,
        confirmed: bool,
    ) -> Option<AuthorizedSaveTarget> {
        (!self.confirmation_required || confirmed).then_some(AuthorizedSaveTarget(self))
    }
}

impl AuthorizedSaveTarget {
    /// Recheck the same final members immediately before the existing writer.
    /// Do not silently authorize a member that appeared or changed while the
    /// dialog was open. A concurrent external write after this check remains
    /// outside the existing B3/B10 non-transactional concurrency boundary.
    pub(in crate::app::workflow) fn verified_path(self) -> io::Result<PathBuf> {
        let target = self.0;
        if regular_member(&target.primary)? != target.primary_stamp {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "save destination changed; choose the path again: {}",
                    target.primary.display()
                ),
            ));
        }
        if let Some((path, stamp)) = &target.sidecar
            && regular_member(path)? != *stamp
        {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!(
                    "project sidecar changed; choose the path again: {}",
                    path.display()
                ),
            ));
        }
        Ok(target.primary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir()
                .join(format!("flash-shot-final-save-{}", uuid::Uuid::now_v7()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn final_save_renamed_image_requires_consent_and_refusal_preserves_bytes() {
        let fixture = Fixture::new();
        let actual = fixture.path("capture.png");
        fs::write(&actual, b"old PNG").unwrap();
        for name in ["capture", "capture.txt"] {
            let input = fixture.path(name);
            assert!(!input.exists());
            let target =
                ExplicitSaveTarget::resolve(input.clone(), ExplicitSaveKind::Image).unwrap();
            assert!(target.requires_confirmation());
            assert!(
                target
                    .confirmation_detail(Locale::English)
                    .contains(&actual.display().to_string())
            );
            assert!(target.authorize(false).is_none());
            assert_eq!(fs::read(&actual).unwrap(), b"old PNG");
            let approved = ExplicitSaveTarget::resolve(input, ExplicitSaveKind::Image)
                .unwrap()
                .authorize(true)
                .unwrap();
            assert_eq!(approved.verified_path().unwrap(), actual);
        }
    }

    #[test]
    fn final_save_new_image_needs_no_consent_but_existing_standard_path_does() {
        let fixture = Fixture::new();
        let target =
            ExplicitSaveTarget::resolve(fixture.path("capture"), ExplicitSaveKind::Image).unwrap();
        assert!(!target.requires_confirmation());
        assert_eq!(
            target.authorize(false).unwrap().verified_path().unwrap(),
            fixture.path("capture.png")
        );
        for name in ["capture.PNG", "capture.jpg", "capture.jpeg", "capture.webp"] {
            let path = fixture.path(name);
            fs::write(&path, b"existing").unwrap();
            let target =
                ExplicitSaveTarget::resolve(path.clone(), ExplicitSaveKind::Image).unwrap();
            assert!(target.requires_confirmation());
            assert!(target.authorize(false).is_none());
            assert_eq!(fs::read(&path).unwrap(), b"existing");
            let target =
                ExplicitSaveTarget::resolve(path.clone(), ExplicitSaveKind::Image).unwrap();
            assert_eq!(
                target.authorize(true).unwrap().verified_path().unwrap(),
                path
            );
        }
    }

    #[test]
    fn final_save_annotations_normalization_requires_final_path_consent() {
        let fixture = Fixture::new();
        let actual = fixture.path("capture.annotations.json");
        fs::write(&actual, b"old annotations").unwrap();
        for name in ["capture", "capture.txt"] {
            let target =
                ExplicitSaveTarget::resolve(fixture.path(name), ExplicitSaveKind::Annotations)
                    .unwrap();
            assert!(target.requires_confirmation());
            assert!(target.authorize(false).is_none());
            assert_eq!(fs::read(&actual).unwrap(), b"old annotations");
        }
        let target =
            ExplicitSaveTarget::resolve(actual.clone(), ExplicitSaveKind::Annotations).unwrap();
        assert!(target.requires_confirmation());
        assert!(target.authorize(false).is_none());
        assert_eq!(fs::read(&actual).unwrap(), b"old annotations");
        let target =
            ExplicitSaveTarget::resolve(actual.clone(), ExplicitSaveKind::Annotations).unwrap();
        assert_eq!(
            target.authorize(true).unwrap().verified_path().unwrap(),
            actual
        );
    }

    #[test]
    fn final_save_project_requires_group_consent_for_pair_and_orphan_sidecar() {
        let fixture = Fixture::new();
        let png = fixture.path("capture.png");
        let json = fixture.path("capture.annotations.json");
        fs::write(&json, b"unrelated existing annotations").unwrap();
        for existing_png in [false, true] {
            if existing_png {
                fs::write(&png, b"old PNG").unwrap();
            }
            for name in ["capture.png", "capture", "capture.txt"] {
                let input = fixture.path(name);
                let target =
                    ExplicitSaveTarget::resolve(input.clone(), ExplicitSaveKind::Project).unwrap();
                assert!(target.requires_confirmation());
                let detail = target.confirmation_detail(Locale::English);
                assert!(detail.contains(&png.display().to_string()));
                assert!(detail.contains(&json.display().to_string()));
                assert!(target.authorize(false).is_none());
                assert_eq!(png.exists(), existing_png);
                assert_eq!(fs::read(&json).unwrap(), b"unrelated existing annotations");
                let approved = ExplicitSaveTarget::resolve(input, ExplicitSaveKind::Project)
                    .unwrap()
                    .authorize(true)
                    .unwrap();
                assert_eq!(approved.verified_path().unwrap(), png);
            }
        }
    }

    #[test]
    fn final_save_project_checks_primary_only_and_new_pair() {
        let fixture = Fixture::new();
        let png = fixture.path("capture.png");
        let json = fixture.path("capture.annotations.json");
        let selected = fixture.path("capture.txt");
        let target =
            ExplicitSaveTarget::resolve(selected.clone(), ExplicitSaveKind::Project).unwrap();
        assert!(!target.requires_confirmation());
        assert_eq!(
            target.authorize(false).unwrap().verified_path().unwrap(),
            png
        );
        fs::write(&png, b"existing PNG").unwrap();
        let target = ExplicitSaveTarget::resolve(selected, ExplicitSaveKind::Project).unwrap();
        assert!(target.requires_confirmation());
        let detail = target.confirmation_detail(Locale::English);
        assert!(detail.contains(&format!("Replace existing file: {}", png.display())));
        assert!(detail.contains(&format!("Create new file: {}", json.display())));
        assert!(target.authorize(false).is_none());
        assert_eq!(fs::read(&png).unwrap(), b"existing PNG");
        assert!(!json.exists());
    }

    #[test]
    fn final_save_rechecks_members_after_authorization() {
        let fixture = Fixture::new();
        let png = fixture.path("capture.png");
        let json = fixture.path("capture.annotations.json");
        let absent =
            ExplicitSaveTarget::resolve(fixture.path("capture"), ExplicitSaveKind::Project)
                .unwrap()
                .authorize(false)
                .unwrap();
        fs::write(&json, b"arrived during dialog").unwrap();
        assert_eq!(
            absent.verified_path().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(!png.exists());
        let approved = ExplicitSaveTarget::resolve(png.clone(), ExplicitSaveKind::Project)
            .unwrap()
            .authorize(true)
            .unwrap();
        fs::write(&json, b"changed to a different length").unwrap();
        assert_eq!(
            approved.verified_path().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(!png.exists());
        let approved = ExplicitSaveTarget::resolve(png.clone(), ExplicitSaveKind::Project)
            .unwrap()
            .authorize(true)
            .unwrap();
        fs::write(&png, b"late primary").unwrap();
        assert_eq!(
            approved.verified_path().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(png).unwrap(), b"late primary");
    }

    #[test]
    fn final_save_rejects_non_regular_project_members() {
        let fixture = Fixture::new();
        let png = fixture.path("capture.png");
        fs::create_dir(fixture.path("capture.annotations.json")).unwrap();
        assert_eq!(
            ExplicitSaveTarget::resolve(png.clone(), ExplicitSaveKind::Project)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(!png.exists());
        fs::create_dir(&png).unwrap();
        assert_eq!(
            ExplicitSaveTarget::resolve(png, ExplicitSaveKind::Image)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }
}
