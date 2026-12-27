#![allow(clippy::expect_used)]

use super::*;
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

#[test]
fn executable_overrides_validate_the_path_and_support_node_bin_symlinks() {
    let work = tempfile::tempdir().expect("create workspace");
    let executable = work.path().join("tool");
    fs::write(&executable, "").expect("create file");
    let lookup = |value: &Path| {
        indexer("typescript", OsStr::new(""), &[], |key| {
            assert_eq!(key, "RHUMBLY_EVAL_SCIP_TYPESCRIPT");
            Some(OsString::from(value))
        })
    };
    for invalid in [
        Path::new("tool"),
        work.path(),
        &executable,
        &work.path().join("missing"),
    ] {
        assert!(matches!(lookup(invalid), Err(Unavailable::BadOverride(_))));
    }
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).expect("chmod mock");
    let symlink = work.path().join("scip-typescript");
    std::os::unix::fs::symlink(&executable, &symlink).expect("create symlink");
    assert_eq!(
        lookup(&symlink)
            .expect("resolve executable")
            .1
            .canonicalize()
            .expect("canonical target"),
        executable.canonicalize().expect("canonical fixture")
    );
    for (language, key) in [
        ("javascript", "RHUMBLY_EVAL_SCIP_TYPESCRIPT"),
        ("python", "RHUMBLY_EVAL_SCIP_PYTHON"),
        ("go", "RHUMBLY_EVAL_SCIP_GO"),
    ] {
        let (_, resolved) = indexer(language, OsStr::new(""), &[], |name| {
            (name == key).then(|| executable.clone().into_os_string())
        })
        .expect("resolve override");
        assert_eq!(
            resolved.canonicalize().expect("canonical resolution"),
            executable.canonicalize().expect("canonical fixture")
        );
    }
}

#[test]
fn executable_overrides_refuse_group_or_world_writable_targets() {
    let work = tempfile::tempdir().expect("create workspace");
    let executable = work.path().join("tool");
    fs::write(&executable, "").expect("create file");

    for mode in [0o720, 0o702] {
        fs::set_permissions(&executable, fs::Permissions::from_mode(mode)).expect("chmod mock");
        let actual = indexer("go", OsStr::new(""), &[], |_| {
            Some(executable.clone().into_os_string())
        });
        assert!(
            matches!(actual, Err(Unavailable::BadOverride(_))),
            "{mode:o}"
        );
    }
}

#[test]
fn executable_overrides_refuse_targets_in_cache_or_worktree_after_symlink_resolution() {
    let work = tempfile::tempdir().expect("create workspace");
    let cache = work.path().join("cache");
    let checkout = work.path().join("checkout");
    fs::create_dir(&cache).expect("create cache directory");
    fs::create_dir(&checkout).expect("create checkout directory");
    for directory in [&cache, &checkout] {
        let executable = directory.join("tool");
        fs::write(&executable, "").expect("create file");
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).expect("chmod mock");
        let symlink = work
            .path()
            .join(directory.file_name().expect("directory name"))
            .with_extension("link");
        std::os::unix::fs::symlink(&executable, &symlink).expect("create symlink");

        for candidate in [executable, symlink] {
            let actual = indexer("go", OsStr::new(""), &[&cache, &checkout], |_| {
                Some(candidate.clone().into_os_string())
            });
            assert!(
                matches!(actual, Err(Unavailable::BadOverride(_))),
                "{candidate:?}"
            );
        }
    }
}

#[test]
fn executable_overrides_refuse_symlinks_stored_in_a_forbidden_directory() {
    let work = tempfile::tempdir().expect("create workspace");
    let checkout = work.path().join("checkout");
    fs::create_dir(&checkout).expect("create checkout");
    let executable = work.path().join("tool");
    fs::write(&executable, "").expect("create file");
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).expect("chmod mock");
    let symlink = checkout.join("tool");
    std::os::unix::fs::symlink(&executable, &symlink).expect("create symlink");

    let actual = indexer("go", OsStr::new(""), &[&checkout], |_| {
        Some(symlink.clone().into_os_string())
    });
    assert!(matches!(actual, Err(Unavailable::BadOverride(_))));
}
