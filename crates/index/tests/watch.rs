#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{
    fs::{self, File, FileTimes},
    io::ErrorKind,
    path::Path,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, UNIX_EPOCH},
};

use rhumbly_core::RelativePath;
use rhumbly_index::{
    IndexError, IndexLimits, PublishedState, ReconcileReason, WalkLimits, WatchOptions, index,
    init, read_published, reconcile_once, status, watch,
};
use tempfile::tempdir;

fn set_modified_time(path: &Path, seconds: u64) {
    File::options()
        .write(true)
        .open(path)
        .expect("open source")
        .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)))
        .expect("set mtime");
}

fn cycle(
    root: &Path,
    hints: &[RelativePath],
    limits: &IndexLimits,
) -> Option<rhumbly_index::WatchEvent> {
    reconcile_once(root, hints, ReconcileReason::Event, limits).expect("reconcile")
}

fn path(value: &str) -> RelativePath {
    RelativePath::new(value).expect("valid path")
}

#[test]
fn reconcile_before_a_generation_fails() {
    let directory = tempdir().expect("create workspace");
    let error = reconcile_once(
        directory.path(),
        &[],
        ReconcileReason::Interval,
        &IndexLimits::default(),
    )
    .expect_err("missing generation");
    assert!(matches!(error, IndexError::NotIndexed));
}

#[test]
fn an_edit_reuses_the_unchanged_file_extraction() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::write(root.join("a.rs"), "fn alpha() {}\n").expect("write a");
    fs::write(root.join("b.rs"), "fn beta() {}\n").expect("write b");
    index(root, &WalkLimits::default()).expect("index");

    fs::write(root.join("a.rs"), "fn alpha() { let _ = 1; }\n").expect("edit a");
    let event = cycle(root, &[], &IndexLimits::default()).expect("publish edit");

    assert_eq!(event.modified, [path("a.rs")]);
    assert_eq!(event.extraction.extracted, 1);
    assert_eq!(event.extraction.extraction_cached, 1);
}

#[test]
fn a_delete_drops_the_path() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::write(root.join("a.rs"), "fn alpha() {}\n").expect("write a");
    index(root, &WalkLimits::default()).expect("index");
    fs::remove_file(root.join("a.rs")).expect("delete a");

    let event = cycle(root, &[], &IndexLimits::default()).expect("publish delete");

    assert_eq!(event.deleted, [path("a.rs")]);
    assert!(matches!(
        read_published(root).expect("read"),
        PublishedState::Available { snapshot, .. } if snapshot.1.is_empty()
    ));
}

#[test]
fn a_same_bytes_rename_is_one_pair_and_a_cache_hit() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let body = "fn kept() {}\n";
    fs::write(root.join("a.rs"), body).expect("write a");
    index(root, &WalkLimits::default()).expect("index");
    fs::remove_file(root.join("a.rs")).expect("delete a");
    fs::write(root.join("b.rs"), body).expect("write b");

    let event = cycle(root, &[], &IndexLimits::default()).expect("publish rename");

    assert!(event.added.is_empty());
    assert!(event.deleted.is_empty());
    assert_eq!(event.renamed.len(), 1);
    assert_eq!(event.renamed[0].from, path("a.rs"));
    assert_eq!(event.renamed[0].to, path("b.rs"));
    assert_eq!(event.extraction.extraction_cached, 1);
}

#[test]
fn an_unhinted_same_metadata_edit_is_not_published() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let source = root.join("note.txt");
    fs::write(&source, "abc").expect("write note");
    set_modified_time(&source, 1_000);
    let indexed = index(root, &WalkLimits::default()).expect("index");

    fs::write(&source, "abd").expect("edit note");
    set_modified_time(&source, 1_000);
    assert!(cycle(root, &[], &IndexLimits::default()).is_none());
    assert_eq!(
        status(root).expect("status").generation,
        Some(indexed.generation)
    );
}

#[test]
fn a_modification_time_change_is_published_once() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let source = root.join("note.txt");
    fs::write(&source, "abc").expect("write note");
    set_modified_time(&source, 1_000);
    index(root, &WalkLimits::default()).expect("index");
    set_modified_time(&source, 2_000);

    let first = cycle(root, &[], &IndexLimits::default()).expect("refresh mtime");
    assert!(first.modified.is_empty());
    assert!(cycle(root, &[], &IndexLimits::default()).is_none());
}

#[test]
fn a_hinted_same_metadata_edit_is_hashed() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let source = root.join("note.txt");
    fs::write(&source, "abc").expect("write note");
    set_modified_time(&source, 1_000);
    index(root, &WalkLimits::default()).expect("index");
    fs::write(&source, "abd").expect("edit note");
    set_modified_time(&source, 1_000);

    let event = cycle(root, &[path("note.txt")], &IndexLimits::default()).expect("publish hint");

    assert_eq!(event.modified, [path("note.txt")]);
}

#[test]
fn a_byte_limit_leaves_the_previous_generation() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::write(root.join("small.txt"), "a").expect("write small");
    let indexed = index(root, &WalkLimits::default()).expect("index");
    fs::write(root.join("large.txt"), "0123456789").expect("write large");
    let limits = IndexLimits {
        walk: WalkLimits {
            max_total_bytes: 1,
            ..WalkLimits::default()
        },
        ..IndexLimits::default()
    };

    let error =
        reconcile_once(root, &[], ReconcileReason::Interval, &limits).expect_err("byte limit");

    assert!(matches!(error, IndexError::TotalBytesExceeded(1)));
    assert_eq!(
        status(root).expect("status").generation,
        Some(indexed.generation)
    );
}

#[test]
fn a_revision_change_publishes_without_path_changes() {
    if !git_available() {
        return;
    }
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    git(root, &["init"]);
    fs::write(root.join("a.txt"), "same").expect("write");
    git(root, &["add", "a.txt"]);
    git(root, &["commit", "-m", "start"]);
    index(root, &WalkLimits::default()).expect("index");
    git(root, &["commit", "--allow-empty", "-m", "move"]);

    let event = cycle(root, &[], &IndexLimits::default()).expect("publish revision");

    assert!(event.revision_changed);
    assert!(event.added.is_empty());
    assert!(event.modified.is_empty());
    assert!(event.deleted.is_empty());
}

#[test]
fn a_second_writer_is_locked_until_watch_stops() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path().to_path_buf();
    init(&root).expect("init");
    index(&root, &WalkLimits::default()).expect("index");
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let watched = root.clone();
    let handle = thread::spawn(move || {
        let options =
            WatchOptions::new(Duration::from_millis(50), Duration::from_secs(2)).expect("options");
        loop {
            if flag.load(Ordering::Relaxed) {
                return Ok(());
            }
            match watch(&watched, &options, &flag, |_| {}, |_| {}) {
                Ok(()) => return Ok(()),
                Err(IndexError::IndexLocked) => thread::sleep(Duration::from_millis(10)),
                Err(error) => return Err(error),
            }
        }
    });

    let mut locked = false;
    for _ in 0..100 {
        match index(&root, &WalkLimits::default()) {
            Err(IndexError::IndexLocked) => {
                locked = true;
                break;
            }
            Ok(_) => thread::sleep(Duration::from_millis(20)),
            Err(error) => {
                let shown = error.to_string();
                assert_eq!(shown, "index should only fail when locked");
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    handle.join().expect("watch thread").expect("watch");

    assert!(locked);
    index(&root, &WalkLimits::default()).expect("index after stop");
}

fn git_available() -> bool {
    match Command::new("git").arg("--version").output() {
        Ok(output) => output.status.success(),
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => {
            let shown = error.to_string();
            assert_eq!(shown, "git --version");
            false
        }
    }
}

fn git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(repo)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", repo.join("absent-git-config"))
        .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
        .args([
            "-c",
            "user.name=Rhumbly Tests",
            "-c",
            "user.email=rhumbly@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
