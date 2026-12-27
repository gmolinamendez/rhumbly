#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, fs::File};

use rhumbly_core::Freshness;
use rhumbly_index::status;
use tempfile::tempdir;

#[test]
fn status_leaves_an_uninitialized_database_untouched() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let index_directory = root.join(".rhumbly");
    fs::create_dir(&index_directory).expect("create index directory");
    let database = index_directory.join("index.sqlite");
    File::create(&database).expect("create empty database");

    let report = status(root).expect("read status");

    assert_eq!(report.freshness, Freshness::Unavailable);
    assert_eq!(
        fs::metadata(database)
            .expect("read database metadata")
            .len(),
        0
    );
}

#[cfg(unix)]
#[test]
fn init_creates_a_private_index_directory() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempdir().expect("create workspace");
    let report = rhumbly_index::init(directory.path()).expect("init workspace");
    let index_directory = report.index_db.parent().expect("index directory");
    let mode = fs::metadata(index_directory)
        .expect("read index directory metadata")
        .permissions()
        .mode();

    assert_eq!(mode & 0o777, 0o700);
}

#[cfg(unix)]
#[test]
fn status_reports_a_file_modified_when_its_content_cannot_be_read() {
    use std::{io::ErrorKind, os::unix::fs::PermissionsExt};

    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let source = root.join("source.txt");
    fs::write(&source, "before").expect("write source");
    rhumbly_index::index(root, &rhumbly_workspace::WalkLimits::default()).expect("publish index");
    fs::write(&source, "after with a different size").expect("change source");
    let permissions = fs::metadata(&source)
        .expect("read source metadata")
        .permissions();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o000)).expect("deny source access");

    let access = File::open(&source);
    let report = if access
        .as_ref()
        .is_err_and(|error| error.kind() == ErrorKind::PermissionDenied)
    {
        Some(status(root))
    } else {
        None
    };
    fs::set_permissions(&source, permissions).expect("restore source permissions");
    if access.is_ok() {
        eprintln!("skipping permission fixture because the process can read mode-000 files");
        return;
    }
    let report = report.expect("source access denied").expect("read status");

    assert_eq!((report.freshness, report.modified), (Freshness::Stale, 1));
}
