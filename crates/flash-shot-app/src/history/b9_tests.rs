//! B9 retention fault regressions. Every file belongs to a unique temporary fixture.
use super::{HistorySource, ScreenshotHistory};
use std::{
    fs,
    path::{Path, PathBuf},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("flash-shot-b9-{}", uuid::Uuid::now_v7()));
        fs::create_dir(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn indexed_paths(&self) -> Vec<PathBuf> {
        let index: Vec<serde_json::Value> =
            serde_json::from_slice(&fs::read(self.0.join("history.json")).unwrap()).unwrap();
        index
            .iter()
            .map(|entry| PathBuf::from(entry["path"].as_str().unwrap()))
            .collect()
    }

    fn assert_index(&self, history: &ScreenshotHistory, paths: &[&Path]) {
        let actual: Vec<_> = history
            .entries()
            .iter()
            .map(|entry| entry.path.as_path())
            .collect();
        assert_eq!(actual, paths);
        assert_eq!(
            self.indexed_paths()
                .iter()
                .map(PathBuf::as_path)
                .collect::<Vec<_>>(),
            paths
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn history_b9_registration_failure_never_deletes_old_files() {
    let fixture = Fixture::new();
    let old = fixture.file("old.png", b"old");
    let new = fixture.file("new.png", b"new");
    let mut history = ScreenshotHistory::open_with_limit(&fixture.0, 1).unwrap();
    history
        .record_with_source(old.clone(), HistorySource::Pinned)
        .unwrap();
    let original_index = fs::read(fixture.0.join("history.json")).unwrap();
    let blocker = fixture.0.join("history.json.tmp");
    fs::create_dir(&blocker).unwrap();

    let result = history.record_with_source_using(new.clone(), HistorySource::Selection, |_, _| {
        panic!("retention must not run before the complete index commits");
    });
    assert!(result.is_err());
    fixture.assert_index(&history, &[&old]);
    assert_eq!(
        fs::read(fixture.0.join("history.json")).unwrap(),
        original_index
    );
    assert_eq!(fs::read(&old).unwrap(), b"old");
    assert_eq!(fs::read(&new).unwrap(), b"new");

    fs::remove_dir(&blocker).unwrap();
    history
        .record_with_source(new.clone(), HistorySource::Selection)
        .unwrap();
    fixture.assert_index(&history, &[&new]);
    assert!(!old.exists());
    assert_eq!(fs::read(&new).unwrap(), b"new");
    assert_eq!(history.entries()[0].source, HistorySource::Selection);
}

#[test]
fn history_b9_partial_retention_commits_full_index_before_deleting() {
    let fixture = Fixture::new();
    let old = fixture.file("old.png", b"old");
    let middle = fixture.file("middle.png", b"middle");
    let new = fixture.file("new.png", b"new");
    let mut history = ScreenshotHistory::open_with_limit(&fixture.0, 2).unwrap();
    history
        .record_with_source(old.clone(), HistorySource::Pinned)
        .unwrap();
    history
        .record_with_source(middle.clone(), HistorySource::Scrolling)
        .unwrap();

    // A fallback history may already exceed its new configured limit. It must
    // load without pruning until the saved file is registered.
    let mut history = ScreenshotHistory::open_for_recording(&fixture.0, 1).unwrap();
    fixture.assert_index(&history, &[&middle, &old]);
    assert_eq!(fs::read(&old).unwrap(), b"old");
    assert_eq!(fs::read(&middle).unwrap(), b"middle");
    let cleanup = history
        .record_with_source_using(
            new.clone(),
            HistorySource::FullScreen,
            |history, candidates| {
                fixture.assert_index(history, &[&new, &middle, &old]);
                assert_eq!(candidates, [middle.clone(), old.clone()]);
                let mut deleted = history.delete_managed_paths([middle.clone()]);
                deleted
                    .failures
                    .push((old.clone(), "injected sharing violation".to_owned()));
                deleted
            },
        )
        .unwrap();
    assert_eq!(cleanup.failures.len(), 1);
    assert!(cleanup.index_error.is_none());
    assert!(
        cleanup
            .into_result()
            .unwrap_err()
            .to_string()
            .contains("injected sharing violation")
    );
    fixture.assert_index(&history, &[&new, &old]);
    assert_eq!(history.entries()[0].source, HistorySource::FullScreen);
    assert_eq!(history.entries()[1].source, HistorySource::Pinned);
    assert!(!middle.exists());
    assert_eq!(fs::read(&old).unwrap(), b"old");
    assert_eq!(fs::read(&new).unwrap(), b"new");

    let reopened = ScreenshotHistory::open_for_recording(&fixture.0, 1).unwrap();
    fixture.assert_index(&reopened, &[&new, &old]);
    assert_eq!(reopened.entries(), history.entries());
    history
        .record_with_source(new.clone(), HistorySource::FullScreen)
        .unwrap();
    fixture.assert_index(&history, &[&new]);
    assert!(!old.exists());
    let reopened = ScreenshotHistory::open_with_limit(&fixture.0, 1).unwrap();
    fixture.assert_index(&reopened, &[&new]);
    assert_eq!(reopened.entries(), history.entries());
}

#[test]
fn history_b9_cleanup_index_failure_preserves_registration_and_retries() {
    let fixture = Fixture::new();
    let old = fixture.file("old.png", b"old");
    let new = fixture.file("new.png", b"new");
    let mut history = ScreenshotHistory::open_with_limit(&fixture.0, 1).unwrap();
    history
        .record_with_source(old.clone(), HistorySource::Selection)
        .unwrap();
    let blocker = fixture.0.join("history.json.tmp");

    let cleanup = history
        .record_with_source_using(new.clone(), HistorySource::Scrolling, |history, paths| {
            fixture.assert_index(history, &[&new, &old]);
            let deleted = history.delete_managed_paths(paths);
            assert_eq!(deleted.deleted.as_slice(), std::slice::from_ref(&old));
            fs::create_dir(&blocker).unwrap();
            deleted
        })
        .unwrap();
    assert!(cleanup.failures.is_empty());
    assert!(cleanup.index_error.is_some());
    assert!(
        cleanup
            .into_result()
            .unwrap_err()
            .to_string()
            .contains("cleanup index update failed")
    );
    fixture.assert_index(&history, &[&new, &old]);
    assert!(!old.exists());
    assert_eq!(fs::read(&new).unwrap(), b"new");
    assert_eq!(history.entries()[0].source, HistorySource::Scrolling);

    fs::remove_dir(&blocker).unwrap();
    let reopened = ScreenshotHistory::open_with_limit(&fixture.0, 1).unwrap();
    fixture.assert_index(&reopened, &[&new]);
    assert_eq!(reopened.entries()[0].source, HistorySource::Scrolling);
    // The live store also recovers from a stale missing entry without duplicating
    // the new screenshot or treating the already removed file as a failure.
    history
        .record_with_source(new.clone(), HistorySource::Scrolling)
        .unwrap();
    fixture.assert_index(&history, &[&new]);
}

#[cfg(windows)]
fn lock_without_delete(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_SHARE_READ: readers (including reopen verification) are allowed,
    // but any attempt to delete or replace the open file must fail.
    let file = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .unwrap();
    assert!(fs::remove_file(path).is_err());
    file
}

#[cfg(windows)]
#[test]
fn history_b9_windows_locked_retention_preserves_files_and_retries() {
    let fixture = Fixture::new();
    let old = fixture.file("old.png", b"old");
    let middle = fixture.file("middle.png", b"middle");
    let new = fixture.file("new.png", b"new");
    let mut history = ScreenshotHistory::open_with_limit(&fixture.0, 2).unwrap();
    history
        .record_with_source(old.clone(), HistorySource::Pinned)
        .unwrap();
    history
        .record_with_source(middle.clone(), HistorySource::Scrolling)
        .unwrap();
    let locked = lock_without_delete(&old);
    let mut history = ScreenshotHistory::open_for_recording(&fixture.0, 1).unwrap();
    let cleanup = history
        .record_with_source_report(new.clone(), HistorySource::Selection)
        .unwrap();
    assert_eq!(cleanup.failures.len(), 1);
    assert_eq!(cleanup.failures[0].0, old);
    assert!(cleanup.index_error.is_none());
    assert!(cleanup.into_result().is_err());
    fixture.assert_index(&history, &[&new, &old]);
    assert_eq!(fs::read(&old).unwrap(), b"old");
    assert_eq!(fs::read(&new).unwrap(), b"new");
    assert!(!middle.exists());

    // Startup still reports a classified retention failure instead of silently
    // dropping the locked entry. Its persisted full index stays recoverable.
    let error = ScreenshotHistory::open_for_startup(&fixture.0, 1).unwrap_err();
    assert_eq!(error.stage, super::HistoryOpenStage::Retention);
    assert_eq!(error.failed_deletions, 1);
    fixture.assert_index(&history, &[&new, &old]);
    drop(locked);
    history
        .record_with_source(new.clone(), HistorySource::Selection)
        .unwrap();
    fixture.assert_index(&history, &[&new]);
    assert!(!old.exists());
    let reopened = ScreenshotHistory::open_with_limit(&fixture.0, 1).unwrap();
    fixture.assert_index(&reopened, &[&new]);
    assert_eq!(reopened.entries(), history.entries());
}

#[cfg(windows)]
#[test]
fn history_b9_windows_direct_limit_retains_locked_entry_and_previous_limit() {
    let fixture = Fixture::new();
    let old = fixture.file("old.png", b"old");
    let middle = fixture.file("middle.png", b"middle");
    let new = fixture.file("new.png", b"new");
    let mut history = ScreenshotHistory::open_with_limit(&fixture.0, 3).unwrap();
    for path in [&old, &middle, &new] {
        history.record(path.clone()).unwrap();
    }
    let locked = lock_without_delete(&old);
    assert!(history.set_limit(1).is_err());
    assert_eq!(history.limit(), 3);
    fixture.assert_index(&history, &[&new, &old]);
    assert!(!middle.exists());
    assert_eq!(fs::read(&old).unwrap(), b"old");
    drop(locked);
    history.set_limit(1).unwrap();
    assert_eq!(history.limit(), 1);
    fixture.assert_index(&history, &[&new]);
    assert!(!old.exists());
    assert_eq!(fs::read(&new).unwrap(), b"new");
}

#[cfg(windows)]
#[test]
fn history_b9_windows_direct_remove_retains_locked_entry_for_retry() {
    let fixture = Fixture::new();
    let old = fixture.file("old.png", b"old");
    let new = fixture.file("new.png", b"new");
    let mut history = ScreenshotHistory::open_with_limit(&fixture.0, 2).unwrap();
    history.record(old.clone()).unwrap();
    history.record(new.clone()).unwrap();
    let locked = lock_without_delete(&old);
    assert!(history.remove(&old).is_err());
    fixture.assert_index(&history, &[&new, &old]);
    assert_eq!(fs::read(&old).unwrap(), b"old");
    drop(locked);
    assert!(history.remove(&old).unwrap());
    fixture.assert_index(&history, &[&new]);
    assert!(!old.exists());
    assert_eq!(fs::read(&new).unwrap(), b"new");
}

#[test]
fn history_b9_already_missing_file_can_be_forgotten() {
    let fixture = Fixture::new();
    let old = fixture.file("old.png", b"old");
    let new = fixture.file("new.png", b"new");
    let mut history = ScreenshotHistory::open_with_limit(&fixture.0, 2).unwrap();
    history.record(old.clone()).unwrap();
    history.record(new.clone()).unwrap();
    fs::remove_file(&old).unwrap();
    assert!(!history.remove(&old).unwrap());
    fixture.assert_index(&history, &[&new]);
    assert_eq!(fs::read(&new).unwrap(), b"new");
}

#[cfg(windows)]
#[test]
fn history_b9_windows_locked_cleanup_index_preserves_committed_registration() {
    let fixture = Fixture::new();
    let old = fixture.file("old.png", b"old");
    let new = fixture.file("new.png", b"new");
    let mut history = ScreenshotHistory::open_with_limit(&fixture.0, 1).unwrap();
    history.record(old.clone()).unwrap();
    let index = fixture.0.join("history.json");
    let mut lock = None;
    let cleanup = history
        .record_with_source_using(new.clone(), HistorySource::FullScreen, |history, paths| {
            fixture.assert_index(history, &[&new, &old]);
            let deleted = history.delete_managed_paths(paths);
            assert_eq!(deleted.deleted.as_slice(), std::slice::from_ref(&old));
            assert!(deleted.failures.is_empty());
            lock = Some(lock_without_delete(&index));
            deleted
        })
        .unwrap();
    assert!(cleanup.failures.is_empty());
    assert!(cleanup.index_error.is_some());
    assert!(
        cleanup
            .into_result()
            .unwrap_err()
            .to_string()
            .contains("cleanup index update failed")
    );
    assert!(lock.is_some());
    fixture.assert_index(&history, &[&new, &old]);
    assert!(!old.exists());
    assert_eq!(fs::read(&new).unwrap(), b"new");
    drop(lock);
    let reopened = ScreenshotHistory::open_with_limit(&fixture.0, 1).unwrap();
    fixture.assert_index(&reopened, &[&new]);
    assert_eq!(reopened.entries()[0].source, HistorySource::FullScreen);
    history
        .record_with_source(new.clone(), HistorySource::FullScreen)
        .unwrap();
    fixture.assert_index(&history, &[&new]);
}

#[cfg(unix)]
#[test]
fn history_b9_unresolved_index_entry_aborts_before_rewriting_or_pruning() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let old = fixture.file("old.png", b"old");
    let new = fixture.file("new.png", b"new");
    let mut history = ScreenshotHistory::open_with_limit(&fixture.0, 2).unwrap();
    history.record(old.clone()).unwrap();
    history.record(new.clone()).unwrap();
    let original_index = fs::read(fixture.0.join("history.json")).unwrap();
    fs::rename(&old, fixture.0.join("preserved.png")).unwrap();
    // This loop cannot be canonicalized. It is not a confirmed missing file.
    symlink("old.png", &old).unwrap();
    let error = ScreenshotHistory::open_for_startup(&fixture.0, 1).unwrap_err();
    assert_eq!(error.stage, super::HistoryOpenStage::IndexRead);
    assert!(ScreenshotHistory::open_for_recording(&fixture.0, 1).is_err());
    assert_eq!(
        fs::read(fixture.0.join("history.json")).unwrap(),
        original_index
    );
    assert_eq!(fs::read(fixture.0.join("preserved.png")).unwrap(), b"old");
    assert_eq!(fs::read(&new).unwrap(), b"new");
    fs::remove_file(&old).unwrap();
    fs::rename(fixture.0.join("preserved.png"), &old).unwrap();
    let reopened = ScreenshotHistory::open_with_limit(&fixture.0, 2).unwrap();
    fixture.assert_index(&reopened, &[&new, &old]);
    assert_eq!(fs::read(&old).unwrap(), b"old");
}
