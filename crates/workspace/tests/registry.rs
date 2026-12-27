#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_workspace::{
    MAX_REGISTERED_REPOS, MAX_REGISTRY_FILE_BYTES, REGISTRY_SCHEMA_VERSION, RegistryError, RepoId,
    RepoKind, RepoRegistry,
};
use std::{fs, path::Path};
use tempfile::tempdir;

fn init_git_repo(root: &Path) -> bool {
    let output = std::process::Command::new("git")
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("absent-git-config"))
        .args(["init", "--quiet"])
        .output();
    if output
        .as_ref()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        return false;
    }
    output.expect("run git init").status.success()
}

#[test]
fn registers_git_and_plain_dirs_deterministically_and_persists_owner_only() {
    let dir = tempdir().expect("tempdir");
    let git_dir = dir.path().join("alpha-git");
    let plain_dir = dir.path().join("beta-plain");
    fs::create_dir(&git_dir).expect("create git dir");
    fs::create_dir(&plain_dir).expect("create plain dir");
    if !init_git_repo(&git_dir) {
        return;
    }

    let registry_path = dir.path().join("registry.json");
    let mut registry = RepoRegistry::new();

    let z_id = RepoId::new("z-plain").expect("z-plain");
    let a_id = RepoId::new("a-git").expect("a-git");
    registry
        .register(z_id.clone(), &plain_dir, Some("plain service".into()))
        .expect("register plain");
    registry
        .register(a_id.clone(), &git_dir, None)
        .expect("register git");

    let listed = registry.list();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, a_id);
    assert_eq!(listed[0].kind, RepoKind::Git);
    assert_eq!(
        listed[0].root,
        fs::canonicalize(&git_dir).expect("canon git")
    );
    assert_eq!(listed[1].id, z_id);
    assert_eq!(listed[1].kind, RepoKind::Directory);
    assert_eq!(listed[1].label.as_deref(), Some("plain service"));
    assert_eq!(
        listed[1].root,
        fs::canonicalize(&plain_dir).expect("canon plain")
    );

    registry.save(&registry_path).expect("save registry");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&registry_path)
            .expect("stat registry")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    let loaded = RepoRegistry::load(&registry_path).expect("load registry");
    assert_eq!(loaded, registry);
    assert_eq!(
        loaded.resolve(&a_id).expect("resolve a").kind,
        RepoKind::Git
    );
    assert_eq!(
        loaded.resolve(&z_id).expect("resolve z").kind,
        RepoKind::Directory
    );

    let mut modified = loaded;
    let removed = modified.unregister(&a_id).expect("unregister a");
    assert_eq!(removed.id, a_id);
    assert!(modified.resolve(&a_id).is_none());
    assert_eq!(modified.list().len(), 1);
    assert!(matches!(
        modified.unregister(&a_id),
        Err(RegistryError::RepoNotFound(_))
    ));
}

#[test]
fn rejects_invalid_repo_ids_and_missing_or_non_directory_roots() {
    let dir = tempdir().expect("tempdir");
    let file_path = dir.path().join("not-a-dir.txt");
    fs::write(&file_path, b"hello").expect("write file");
    let missing_path = dir.path().join("missing");

    for invalid in ["", ".", "..", "foo..bar", "a/b", "a\\b", &"x".repeat(129)] {
        assert!(RepoId::new(invalid).is_err(), "{invalid:?}");
    }

    let mut registry = RepoRegistry::new();
    let id = RepoId::new("valid-repo").expect("valid id");
    assert!(matches!(
        registry.register(id.clone(), &file_path, None),
        Err(RegistryError::NotDirectory(_))
    ));
    assert!(matches!(
        registry.register(id, &missing_path, None),
        Err(RegistryError::Io { .. })
    ));
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_repo_roots_and_symlinked_registry_files() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().expect("tempdir");
    let real_repo = dir.path().join("real-repo");
    fs::create_dir(&real_repo).expect("create repo");
    let link_repo = dir.path().join("link-repo");
    symlink(&real_repo, &link_repo).expect("symlink repo");

    let mut registry = RepoRegistry::new();
    let id = RepoId::new("linked").expect("id");
    assert!(matches!(
        registry.register(id.clone(), &link_repo, None),
        Err(RegistryError::SymlinkNotAllowed(_))
    ));
    assert!(matches!(
        registry.register(id, &link_repo.join("."), None),
        Err(RegistryError::SymlinkNotAllowed(_))
    ));

    let real_registry = dir.path().join("real-registry.json");
    registry.save(&real_registry).expect("save real registry");
    let link_registry = dir.path().join("link-registry.json");
    symlink(&real_registry, &link_registry).expect("symlink registry");

    assert!(matches!(
        RepoRegistry::load(&link_registry),
        Err(RegistryError::SymlinkNotAllowed(_))
    ));
    assert!(matches!(
        RepoRegistry::load_or_new(&link_registry),
        Err(RegistryError::SymlinkNotAllowed(_))
    ));
    assert!(matches!(
        registry.save(&link_registry),
        Err(RegistryError::SymlinkNotAllowed(_))
    ));
}

#[test]
fn rejects_unknown_fields_bad_schema_version_and_oversized_registry() {
    let dir = tempdir().expect("tempdir");
    let registry_path = dir.path().join("registry.json");

    fs::write(
        &registry_path,
        format!(
            r#"{{"schema_version": {}, "repos": [], "extra": true}}"#,
            REGISTRY_SCHEMA_VERSION
        ),
    )
    .expect("write unknown field");
    assert!(matches!(
        RepoRegistry::load(&registry_path),
        Err(RegistryError::InvalidJson { .. })
    ));

    fs::write(
        &registry_path,
        format!(
            r#"{{"schema_version": {}, "repos": []}}"#,
            REGISTRY_SCHEMA_VERSION + 1
        ),
    )
    .expect("write unsupported schema");
    assert!(matches!(
        RepoRegistry::load(&registry_path),
        Err(RegistryError::UnsupportedSchemaVersion(2))
    ));

    let oversized = " ".repeat(usize::try_from(MAX_REGISTRY_FILE_BYTES).expect("usize") + 1);
    fs::write(&registry_path, oversized).expect("write oversized");
    assert!(matches!(
        RepoRegistry::load(&registry_path),
        Err(RegistryError::FileTooLarge { .. })
    ));
}

#[test]
fn enforces_maximum_registered_repos_bound() {
    let dir = tempdir().expect("tempdir");
    let target = dir.path().join("repo");
    fs::create_dir(&target).expect("create repo");
    let mut registry = RepoRegistry::new();

    for index in 0..MAX_REGISTERED_REPOS {
        let id = RepoId::new(format!("repo-{index:03}")).expect("id");
        registry.register(id, &target, None).expect("register");
    }

    let overflow = RepoId::new("repo-overflow").expect("overflow id");
    assert!(matches!(
        registry.register(overflow, &target, None),
        Err(RegistryError::TooManyRepos {
            max: MAX_REGISTERED_REPOS
        })
    ));
}
