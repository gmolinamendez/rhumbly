#![cfg(unix)]
#![allow(clippy::expect_used)]

use rhumbly_core::RelativePath;
use rhumbly_workspace::{open_lock_file, open_regular_file, stat_regular_file};
use std::{
    fs,
    io::{ErrorKind, Read},
    os::unix::fs::{PermissionsExt, symlink},
    process::Command,
    sync::mpsc,
    thread,
    time::Duration,
};

#[test]
fn opens_a_regular_file_beneath_the_workspace() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let root = workspace
        .path()
        .canonicalize()
        .expect("canonical workspace");
    fs::create_dir_all(root.join("src/nested")).expect("create parent directories");
    fs::write(root.join("src/nested/source"), b"inside").expect("write source file");
    let path = RelativePath::new("src/nested/source").expect("valid path");

    let mut file = open_regular_file(&root, &path)
        .expect("open workspace path")
        .expect("regular file");
    let mut contents = String::new();
    file.read_to_string(&mut contents)
        .expect("read source file");
    assert_eq!(contents, "inside");

    let metadata = stat_regular_file(&root, &path)
        .expect("stat workspace path")
        .expect("regular file metadata");
    assert_eq!(metadata.len(), 6);
}

#[test]
fn refuses_a_parent_replaced_with_a_symlink() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let outside = tempfile::tempdir().expect("create outside directory");
    let root = workspace
        .path()
        .canonicalize()
        .expect("canonical workspace");
    let parent = root.join("src");
    let path = RelativePath::new("src/source").expect("valid path");
    fs::create_dir(&parent).expect("create original parent");
    fs::write(root.join(path.as_str()), b"inside").expect("write original source");
    fs::write(outside.path().join("source"), b"outside").expect("write outside source");
    fs::rename(&parent, root.join("original")).expect("move original parent");
    symlink(outside.path(), parent).expect("replace parent with symlink");

    assert!(
        open_regular_file(&root, &path)
            .expect("check path")
            .is_none()
    );
    assert!(
        stat_regular_file(&root, &path)
            .expect("stat path")
            .is_none()
    );
}

#[test]
fn refuses_a_final_symlink() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let root = workspace
        .path()
        .canonicalize()
        .expect("canonical workspace");
    let path = RelativePath::new("source").expect("valid path");
    fs::write(root.join("target"), b"contents").expect("write target");
    symlink("target", root.join(path.as_str())).expect("link to regular file");

    assert!(
        open_regular_file(&root, &path)
            .expect("check path")
            .is_none()
    );
    assert!(
        stat_regular_file(&root, &path)
            .expect("stat path")
            .is_none()
    );
}

#[test]
fn refuses_a_fifo_without_waiting_for_a_writer() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let path = RelativePath::new("source").expect("valid path");
    let source = workspace.path().join(path.as_str());
    fs::write(&source, b"indexed contents").expect("write original source");
    fs::remove_file(&source).expect("remove indexed source");
    // rustix does not expose FIFO creation on Apple platforms.
    assert!(
        Command::new("mkfifo")
            .arg(source)
            .status()
            .expect("run mkfifo")
            .success()
    );

    let root = workspace
        .path()
        .canonicalize()
        .expect("canonical workspace");
    let (send, receive) = mpsc::channel();
    let worker = thread::spawn(move || {
        send.send((
            open_regular_file(&root, &path),
            stat_regular_file(&root, &path),
        ))
        .expect("send result");
    });
    let (opened, metadata) = receive
        .recv_timeout(Duration::from_secs(5))
        .expect("FIFO checks must not block");
    worker.join().expect("join open thread");
    assert!(opened.expect("open FIFO").is_none());
    assert!(metadata.expect("stat FIFO").is_none());
}

#[test]
fn refuses_a_lock_file_symlink() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let root = workspace.path();
    fs::write(root.join("target"), b"contents").expect("write target");
    let lock = root.join("index.lock");
    symlink("target", &lock).expect("link to regular file");

    assert!(open_lock_file(&lock).is_err());
}

#[test]
fn refuses_roots_that_are_symlinks_or_regular_files() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let root = workspace
        .path()
        .canonicalize()
        .expect("canonical workspace");
    let source = root.join("source");
    let link = root.join("link");
    fs::write(&source, b"contents").expect("write source");
    symlink(&root, &link).expect("link to workspace");
    let path = RelativePath::new("source").expect("valid path");

    let link_with_trailing_separator = link.join("");
    let link_with_trailing_dot = link.join(".");
    for invalid_root in [
        &link,
        &link_with_trailing_separator,
        &link_with_trailing_dot,
        &source,
    ] {
        for error in [
            open_regular_file(invalid_root, &path).expect_err("reject invalid open root"),
            stat_regular_file(invalid_root, &path).expect_err("reject invalid stat root"),
        ] {
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{invalid_root:?}");
            assert_eq!(
                error.to_string(),
                "workspace root must be a canonical directory"
            );
        }
    }
}

#[test]
fn refuses_a_symlinked_index_directory_without_creating_a_lock() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let outside = tempfile::tempdir().expect("create outside directory");
    let index = workspace.path().join("index");
    symlink(outside.path(), &index).expect("link index directory");

    assert!(open_lock_file(&index.join("index.lock")).is_err());
    assert!(!outside.path().join("index.lock").exists());
}

#[test]
fn refuses_a_lock_file_directory() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let lock = workspace.path().join("index.lock");
    fs::create_dir(&lock).expect("create directory at the lock path");

    assert!(open_lock_file(&lock).is_err());
}

#[test]
fn refuses_a_lock_file_fifo_without_waiting_for_a_reader() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let lock = workspace.path().join("index.lock");
    assert!(
        Command::new("mkfifo")
            .arg(&lock)
            .status()
            .expect("run mkfifo")
            .success()
    );

    let (send, receive) = mpsc::channel();
    let worker = thread::spawn(move || send.send(open_lock_file(&lock)));
    let result = receive
        .recv_timeout(Duration::from_secs(5))
        .expect("FIFO lock open must not block");
    worker
        .join()
        .expect("join open thread")
        .expect("send result");
    assert!(result.is_err());
}

#[test]
fn creates_a_lock_file_with_owner_read_and_write_permissions() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let lock = workspace.path().join("index.lock");

    let file = open_lock_file(&lock).expect("create lock file");

    assert_eq!(
        file.metadata().expect("lock metadata").permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn reopening_a_lock_preserves_its_permissions_and_contents() {
    let workspace = tempfile::tempdir().expect("create workspace");
    let lock = workspace.path().join("index.lock");
    fs::write(&lock, b"existing lock").expect("write lock file");
    fs::set_permissions(&lock, fs::Permissions::from_mode(0o640)).expect("set lock permissions");

    let file = open_lock_file(&lock).expect("open lock file");

    assert_eq!(
        file.metadata().expect("lock metadata").permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(fs::read(&lock).expect("read lock file"), b"existing lock");
}
