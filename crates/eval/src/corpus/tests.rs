#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use tempfile::tempdir;

use super::{
    Cache, Repository,
    fetch::{FetchStatus, fetch_one},
    git::{Git, LOCAL_TIMEOUT},
};

#[test]
fn fetches_a_local_pin_and_reuses_its_clean_checkout() {
    let root = tempdir().expect("create corpus scratch directory");
    let git = Git::file_for_tests().expect("discover Git");
    let source = root.path().join("source");
    let bare = root.path().join("bare.git");
    let checkout = root.path().join("checkout");
    fs::create_dir(&source).expect("create source repository");
    init_source(&git, &source);
    let head = git
        .run(
            Some(&source),
            ["rev-parse", "HEAD"],
            "read source HEAD",
            LOCAL_TIMEOUT,
        )
        .expect("source branch has a commit");
    let sha = std::str::from_utf8(&head).expect("HEAD is hex").trim_end();
    git.run(
        Some(root.path()),
        ["clone", "--bare", "--quiet", "source", "bare.git"],
        "create local bare repository",
        LOCAL_TIMEOUT,
    )
    .expect("make local bare origin");
    let repo = repository(&bare, sha);

    assert!(matches!(
        fetch_one(&git, &repo, &checkout),
        Ok(FetchStatus::Fetched)
    ));
    git.verify_checkout(&checkout, sha)
        .expect("checkout matches pin");
    assert!(matches!(
        fetch_one(&git, &repo, &checkout),
        Ok(FetchStatus::Cached)
    ));
    assert!(
        git.verify_checkout(&checkout, "0123456789012345678901234567890123456789")
            .is_err()
    );

    fs::write(checkout.join("untracked.rs"), "fn local_edit() {}").expect("leave untracked edit");
    let error = fetch_one(&git, &repo, &checkout)
        .err()
        .expect("dirty checkout refused");
    assert!(error.to_string().contains("dirty"));
    assert_eq!(
        fs::read_to_string(checkout.join("untracked.rs")).expect("untracked edit remains"),
        "fn local_edit() {}"
    );
}

#[test]
fn fetch_refuses_to_initialize_an_existing_non_checkout() {
    let root = tempdir().expect("create existing directory");
    let git = Git::file_for_tests().expect("discover Git");
    let repo = repository(
        &root.path().join("missing.git"),
        "0123456789012345678901234567890123456789",
    );
    let marker = root.path().join("preserve.txt");
    fs::write(&marker, "preserve this file").expect("write marker");

    assert!(fetch_one(&git, &repo, root.path()).is_err());
    assert!(!root.path().join(".git").exists());
    assert_eq!(
        fs::read_to_string(marker).expect("read preserved marker"),
        "preserve this file"
    );
}

#[test]
fn cache_directories_are_private_to_the_current_user() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempdir().expect("create scratch directory");
    let cache = Cache::open(Some(&root.path().join("cache"))).expect("open cache");
    cache
        .file("logs", "tiny.log")
        .expect("create logs directory");
    for directory in [root.path().join("cache"), root.path().join("cache/logs")] {
        let mode = fs::metadata(&directory)
            .expect("stat directory")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "{directory:?}");
    }
}

#[test]
fn manifest_pins_must_be_lowercase_hexadecimal() {
    let mut repo = repository(
        Path::new("/origin.git"),
        "0123456789abcdef0123456789abcdef01234567",
    );
    repo.url = "https://example.com/project/tiny".into();
    assert!(repo.valid());
    repo.sha = repo.sha.to_uppercase();
    assert!(!repo.valid());
}

fn repository(origin: &Path, sha: &str) -> Repository {
    Repository {
        id: "tiny".into(),
        url: format!("file://{}", origin.display()),
        sha: sha.to_owned(),
        language: "rust".into(),
        loc_band: "10k".into(),
        license: "MIT".into(),
    }
}

fn init_source(git: &Git, source: &Path) {
    fs::write(source.join("lib.rs"), "pub fn sample() {}").expect("write tracked source");
    for arguments in [
        ["init", "--quiet", "--object-format=sha1"].as_slice(),
        &["add", "lib.rs"],
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--quiet",
            "-m",
            "Fixture",
        ],
    ] {
        git.run(
            Some(source),
            arguments,
            "create source commit",
            LOCAL_TIMEOUT,
        )
        .expect("local Git fixture succeeds");
    }
}
