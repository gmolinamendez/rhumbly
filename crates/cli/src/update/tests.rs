#![allow(clippy::expect_used)]

use super::{CARGO_ARGUMENTS, install};
use std::{fs, io, path::PathBuf};
use tempfile::{TempDir, tempdir};

fn installed_binary() -> (TempDir, PathBuf) {
    let directory = tempdir().expect("create bin directory");
    let executable = directory.path().join("rhumbly.exe");
    fs::write(&executable, "old").expect("write old binary");
    (directory, executable)
}

fn file_count(directory: &TempDir) -> usize {
    fs::read_dir(directory.path())
        .expect("list bin directory")
        .count()
}

#[test]
fn success_keeps_the_new_binary_and_the_old_one_aside() {
    let (directory, executable) = installed_binary();

    install(&executable, true, |cargo| {
        assert_eq!(cargo.get_program(), "cargo");
        assert!(cargo.get_args().eq(CARGO_ARGUMENTS));
        assert_eq!(cargo.get_current_dir(), Some(directory.path()));
        fs::write(&executable, "new").map(|()| true)
    })
    .expect("update succeeds");

    assert_eq!(fs::read_to_string(&executable).expect("read"), "new");
    assert_eq!(file_count(&directory), 2);
}

#[test]
fn cleanup_removes_only_files_an_update_moved_aside() {
    let (directory, executable) = installed_binary();
    let leftover = directory.path().join("rhumbly.exe.old-1");
    let unrelated = directory.path().join("rhumbly.exe.old-backup");
    fs::write(&leftover, "leftover").expect("write leftover");
    fs::write(&unrelated, "user file").expect("write unrelated file");

    install(&executable, false, |_| Ok(true)).expect("update without moving");
    assert!(leftover.exists());

    install(&executable, true, |_| Ok(true)).expect("update");
    assert!(!leftover.exists());
    assert!(unrelated.exists());
}

#[test]
fn a_binary_stays_in_place_while_cargo_runs() {
    let (_directory, executable) = installed_binary();

    install(&executable, true, |_| {
        assert_eq!(fs::read_to_string(&executable)?, "old");
        Ok(true)
    })
    .expect("update succeeds");
}

#[test]
fn a_failed_build_restores_the_old_binary() {
    let (directory, executable) = installed_binary();

    let error = install(&executable, true, |_| {
        fs::remove_file(&executable).map(|()| false)
    })
    .expect_err("build fails");

    assert!(error.to_string().contains("cargo install failed"));
    assert_eq!(fs::read_to_string(&executable).expect("read"), "old");
    assert_eq!(file_count(&directory), 1);
}

#[test]
fn missing_cargo_is_reported_and_leaves_the_old_binary() {
    let (directory, executable) = installed_binary();

    let error = install(&executable, true, |_| {
        Err(io::Error::from(io::ErrorKind::NotFound))
    })
    .expect_err("cargo is missing");

    assert!(error.to_string().contains("cargo was not found"));
    assert_eq!(fs::read_to_string(&executable).expect("read"), "old");
    assert_eq!(file_count(&directory), 1);
}
