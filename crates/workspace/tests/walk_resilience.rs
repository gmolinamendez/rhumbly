#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::fs;

use rhumbly_workspace::{WalkLimits, discover, walk};
use tempfile::tempdir;

#[test]
fn walk_excludes_secret_patterns_in_any_ascii_case() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::create_dir(root.join(".Aws")).expect("create AWS directory");
    fs::create_dir(root.join(".Docker")).expect("create Docker directory");
    for name in [
        ".ENV",
        "Id_RSA",
        "server.PEM",
        ".EnVrC",
        ".Git-Credentials",
        "token.P8",
        "key.PPK",
        "vault.KDBX",
        "key.GPG",
        ".HtPasswd",
        "prod.TFVARS",
        "Terraform.TFSTATE.backup",
        ".DockerCfg",
        ".Docker/Config.JSON",
        ".Aws/Credentials",
        "Service-Account-test.JSON",
        "Secrets.yaml",
        "server.KeyStore.backup",
        "public.txt",
    ] {
        fs::write(root.join(name), "fixture").expect("write file");
    }
    let workspace = discover(root).expect("discover workspace");

    let outcome = walk(&workspace, &WalkLimits::default()).expect("walk files");
    let paths: Vec<_> = outcome
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();

    assert_eq!(paths, ["public.txt"]);
}

#[test]
fn walk_keeps_valid_ignore_rules_after_a_malformed_line() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::write(
        root.join(".rhumblyignore"),
        "before.txt\n{malformed,rule\nafter.txt\n",
    )
    .expect("write partial ignore rules");
    fs::write(root.join("before.txt"), "").expect("write ignored source");
    fs::write(root.join("after.txt"), "").expect("write ignored source");
    fs::write(root.join("visible.txt"), "").expect("write visible source");
    let workspace = discover(root).expect("discover workspace");

    let outcome = walk(&workspace, &WalkLimits::default()).expect("walk files");
    let paths: Vec<_> = outcome
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();

    assert_eq!(paths, [".rhumblyignore", "visible.txt"]);
    assert_eq!(outcome.skipped.ignore_errors, 1);
}

#[cfg(unix)]
#[test]
fn walk_continues_after_an_unreadable_directory() {
    use std::{io::ErrorKind, os::unix::fs::PermissionsExt};

    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    let blocked = root.join("blocked");
    fs::create_dir(&blocked).expect("create blocked directory");
    fs::write(blocked.join("hidden.txt"), "").expect("write blocked source");
    fs::write(root.join("visible.txt"), "").expect("write visible source");
    let workspace = discover(root).expect("discover workspace");

    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000))
        .expect("deny directory access");
    let access = fs::read_dir(&blocked);
    let walked = if access
        .as_ref()
        .is_err_and(|error| error.kind() == ErrorKind::PermissionDenied)
    {
        Some(walk(&workspace, &WalkLimits::default()))
    } else {
        None
    };
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o700))
        .expect("restore directory access");
    if access.is_ok() {
        eprintln!("skipping permission fixture because the process can read mode-000 directories");
        return;
    }
    let outcome = walked
        .expect("directory access denied")
        .expect("walk files");
    let paths: Vec<_> = outcome
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();

    assert_eq!(paths, ["visible.txt"]);
    assert_eq!(outcome.skipped.unreadable, 1);
}
