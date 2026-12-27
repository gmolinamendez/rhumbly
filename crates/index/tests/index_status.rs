#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{
    fs::{self, File, FileTimes, OpenOptions},
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

use rhumbly_core::{Freshness, RelativePath};
use rhumbly_index::{IndexError, StatusReason, index, init, status};
use rhumbly_store::{FileRecord, FileState, Store};
use rhumbly_workspace::{WalkLimits, stamps};
use tempfile::tempdir;

fn set_modified_time(path: &Path, seconds: u64) {
    File::options()
        .write(true)
        .open(path)
        .expect("open source")
        .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)))
        .expect("set mtime");
}

fn publish_unstable_file(root: &Path, path: RelativePath, size: u64, mtime_ns: i64) {
    let initialized = init(root).expect("init index");
    Store::open(&initialized.index_db)
        .expect("open index store")
        .publish_generation(
            None,
            [FileRecord {
                path,
                size,
                mtime_ns,
                content_hash: None,
                file_state: FileState::Unstable,
            }],
        )
        .expect("publish unstable file");
}

#[test]
fn repeated_init_preserves_the_published_generation() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::write(root.join("source.txt"), "source").expect("write source");
    let first = init(root).expect("init empty index");
    assert_eq!(
        status(root).expect("read empty status").freshness,
        Freshness::Unavailable
    );
    index(root, &WalkLimits::default()).expect("publish index");
    let published = status(root).expect("read published status");

    let second = init(root).expect("init existing index");

    assert_eq!(first.index_db, second.index_db);
    assert_eq!(
        status(root).expect("read status after init").generation,
        published.generation
    );
}

#[test]
fn status_detects_additions_deletions_and_content_edits() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let modified = root.join("modified.txt");
    fs::write(&modified, "before").expect("write source");
    set_modified_time(&modified, 1_000);
    fs::write(root.join("deleted.txt"), "before").expect("write source");
    index(root, &WalkLimits::default()).expect("index without prior init");
    assert_eq!(
        status(root).expect("read status").freshness,
        Freshness::Fresh
    );

    fs::write(root.join("added.txt"), "new").expect("add file");
    fs::write(&modified, "edited").expect("edit file without changing its size");
    set_modified_time(&modified, 2_000);
    fs::remove_file(root.join("deleted.txt")).expect("delete file");

    let report = status(root).expect("read updated status");

    assert_eq!(report.freshness, Freshness::Stale);
    assert_eq!((report.added, report.modified, report.deleted), (1, 1, 1));
    assert_eq!(
        report.added_paths,
        [RelativePath::new("added.txt").expect("valid path")]
    );
    assert_eq!(
        report.modified_paths,
        [RelativePath::new("modified.txt").expect("valid path")]
    );
    assert_eq!(
        report.deleted_paths,
        [RelativePath::new("deleted.txt").expect("valid path")]
    );
}

#[test]
fn status_limits_change_examples_to_the_first_twenty_sorted_paths() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    index(root, &WalkLimits::default()).expect("index empty workspace");
    for number in (0..21).rev() {
        fs::write(root.join(format!("file-{number:02}.txt")), "").expect("add file");
    }

    let report = status(root).expect("read status");
    let expected: Vec<_> = (0..20)
        .map(|number| RelativePath::new(format!("file-{number:02}.txt")).expect("valid path"))
        .collect();

    assert_eq!(report.added, 21);
    assert_eq!(report.added_paths, expected);
}

#[test]
fn mtime_only_change_keeps_the_index_fresh() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let source = root.join("source.txt");
    fs::write(&source, "unchanged content").expect("write source");
    set_modified_time(&source, 1_000);
    index(root, &WalkLimits::default()).expect("publish index");

    set_modified_time(&source, 2_000);

    assert_eq!(
        status(root).expect("read status").freshness,
        Freshness::Fresh
    );
}

#[test]
fn an_unstable_file_remains_stale_until_it_is_reindexed() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let source = root.join("source.txt");
    fs::write(&source, "stable content now").expect("write source");
    set_modified_time(&source, 1_000);
    let (size, mtime_ns) =
        stamps(&fs::metadata(&source).expect("read source metadata")).expect("read source stamps");
    let path = RelativePath::new("source.txt").expect("valid path");
    publish_unstable_file(root, path.clone(), size, mtime_ns);

    let report = status(root).expect("read status after unstable indexing");
    assert_eq!(report.freshness, Freshness::Stale);
    assert_eq!(report.unstable, 1);
    assert_eq!(report.modified_paths, [path]);

    index(root, &WalkLimits::default()).expect("reindex stable source");
    let reindexed = status(root).expect("read reindexed status");
    assert_eq!(
        (reindexed.freshness, reindexed.unstable),
        (Freshness::Fresh, 0)
    );
}

#[test]
fn a_missing_unstable_file_counts_as_deleted() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let path = RelativePath::new("vanished.txt").expect("valid path");
    publish_unstable_file(root, path.clone(), 3, 0);

    let report = status(root).expect("read status");

    assert_eq!(report.freshness, Freshness::Stale);
    assert_eq!(
        (report.unstable, report.modified, report.deleted),
        (0, 0, 1)
    );
    assert_eq!(report.deleted_paths, [path]);
}

#[test]
fn a_moved_workspace_cannot_reuse_its_original_index() {
    let directory = tempdir().expect("create fixture directory");
    let original = directory.path().join("original");
    let relocated = directory.path().join("relocated");
    fs::create_dir(&original).expect("create workspace");
    fs::write(original.join("source.txt"), "source").expect("write source");
    index(&original, &WalkLimits::default()).expect("publish original index");
    fs::rename(original, &relocated).expect("move workspace with its index");

    let report = status(&relocated).expect("read relocated status");

    assert_eq!(report.freshness, Freshness::Unavailable);
    assert_eq!(report.reason, Some(StatusReason::RootMismatch));
    assert!(matches!(
        index(&relocated, &WalkLimits::default()),
        Err(IndexError::RootMismatch { .. })
    ));
}

#[test]
fn index_refuses_a_second_writer_while_the_lock_is_held() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    init(root).expect("init index");
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(".rhumbly/index.lock"))
        .expect("open index lock");
    lock.try_lock().expect("hold writer lock");

    let result = index(root, &WalkLimits::default());

    assert!(matches!(result, Err(IndexError::IndexLocked)));
}

#[test]
fn oversized_files_become_stale_when_their_size_changes() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let source = root.join("large.txt");
    fs::write(&source, "123").expect("write oversized file");
    set_modified_time(&source, 1_000);
    let limits = WalkLimits {
        max_file_bytes: 2,
        ..WalkLimits::default()
    };
    let indexed = index(root, &limits).expect("index oversized file");
    assert_eq!(indexed.oversized, 1);

    set_modified_time(&source, 2_000);
    assert_eq!(
        status(root).expect("read status after touch").freshness,
        Freshness::Fresh
    );

    fs::write(&source, "1234").expect("change file size");
    let report = status(root).expect("read status after changing size");
    assert_eq!(report.freshness, Freshness::Stale);
    assert_eq!(
        report.modified_paths,
        [RelativePath::new("large.txt").expect("valid path")]
    );
}

#[test]
fn status_marks_still_oversized_files_modified_when_mtime_changes() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let source = root.join("large.txt");
    let limits = WalkLimits::default();
    File::create(&source)
        .expect("create source")
        .set_len(limits.max_file_bytes + 1)
        .expect("set oversized length");
    set_modified_time(&source, 1_000);
    let indexed = index(root, &limits).expect("publish index");
    assert_eq!(indexed.oversized, 1);
    set_modified_time(&source, 2_000);

    let report = status(root).expect("read status");

    assert_eq!((report.freshness, report.modified), (Freshness::Stale, 1));
}
