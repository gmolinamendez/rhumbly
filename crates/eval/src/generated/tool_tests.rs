#![allow(clippy::expect_used)]

#[cfg(unix)]
use super::create_private_file;
use super::inherited_environment;
use std::ffi::OsString;

#[test]
fn only_allowlisted_variables_are_inherited() {
    let parent = [
        ("HOME", "/home/user"),
        ("CARGO_HOME", "/cargo"),
        ("AWS_SECRET_ACCESS_KEY", "secret"),
        ("GIT_DIR", "/elsewhere"),
        ("COMPOSER_AUTH", "{}"),
    ];
    let lookup = |name: &str| {
        parent
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| OsString::from(value))
    };
    let inherited = inherited_environment("rust-analyzer", lookup);
    assert_eq!(
        inherited,
        [
            ("HOME", OsString::from("/home/user")),
            ("CARGO_HOME", OsString::from("/cargo"))
        ]
    );
    assert!(inherited_environment("scip-go", lookup).is_empty());
}

#[cfg(unix)]
#[test]
fn truth_logs_are_readable_only_by_the_current_user() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().expect("create scratch directory");
    let path = directory.path().join("truth.log");
    let log = create_private_file(&path).expect("create log");
    let mode = log.metadata().expect("stat log").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}
