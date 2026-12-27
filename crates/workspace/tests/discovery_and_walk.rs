#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, io::ErrorKind, path::Path, process::Command};

use rhumbly_workspace::{WalkLimits, WorkspaceError, WorkspaceKind, discover, walk};
use tempfile::tempdir;

#[allow(clippy::panic)]
fn git_available() -> bool {
    match Command::new("git").arg("--version").output() {
        Ok(output) => {
            assert!(output.status.success(), "git --version failed");
            true
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            eprintln!("skipping Git fixture because git is unavailable");
            false
        }
        Err(error) => panic!("could not check Git availability: {error}"),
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

#[test]
fn plain_directory_uses_a_local_index_and_sorted_relative_paths() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path().canonicalize().expect("canonical root");
    fs::create_dir(root.join("src")).expect("create source directory");
    for path in ["z.txt", "src/main.rs", ".editorconfig"] {
        fs::write(root.join(path), "").expect("write source");
    }

    let workspace = discover(&root).expect("discover workspace");
    let outcome = walk(&workspace, &WalkLimits::default()).expect("walk files");
    let paths: Vec<_> = outcome
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();

    assert!(matches!(workspace.kind, WorkspaceKind::Plain));
    assert_eq!(workspace.root, root);
    assert_eq!(workspace.index_dir(), root.join(".rhumbly"));
    assert_eq!(paths, [".editorconfig", "src/main.rs", "z.txt"]);
}

#[test]
fn walk_excludes_secret_files_even_when_rhumblyignore_reincludes_them() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::create_dir(root.join("nested")).expect("create subdirectory");
    fs::write(root.join(".rhumblyignore"), "hidden.txt\n!nested/.env\n")
        .expect("write Rhumbly rules");
    for file in [
        "hidden.txt",
        "nested/.env",
        "nested/signing.key",
        "public.txt",
    ] {
        fs::write(root.join(file), "fixture").expect("write file");
    }
    let workspace = discover(root).expect("discover workspace");

    let outcome = walk(&workspace, &WalkLimits::default()).expect("walk files");
    let paths: Vec<_> = outcome
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();

    assert_eq!(paths, [".rhumblyignore", "public.txt"]);
}

#[test]
#[cfg(unix)]
fn walk_counts_symlinks_without_following_them_outside_workspace() {
    let directory = tempdir().expect("create workspace");
    let outside = tempdir().expect("create outside directory");
    fs::write(outside.path().join("outside.txt"), "fixture").expect("write outside file");
    std::os::unix::fs::symlink(outside.path(), directory.path().join("linked"))
        .expect("link outside directory");
    let workspace = discover(directory.path()).expect("discover workspace");

    let outcome = walk(&workspace, &WalkLimits::default()).expect("walk files");

    assert!(outcome.files.is_empty());
    assert_eq!(outcome.skipped.symlinks, 1);
}

#[test]
fn git_walk_excludes_git_ignore_rules_and_metadata() {
    if !git_available() {
        return;
    }
    let directory = tempdir().expect("create Git workspace");
    let root = directory.path();
    git(root, &["init", "--quiet"]);
    fs::write(root.join(".gitignore"), "ignored.txt\n").expect("write Git rules");
    fs::create_dir_all(root.join(".git/info")).expect("create Git info directory");
    fs::write(root.join(".git/info/exclude"), "local.txt\n").expect("write local Git rules");
    fs::write(root.join("ignored.txt"), "fixture").expect("write ignored file");
    fs::write(root.join("local.txt"), "fixture").expect("write locally ignored file");
    fs::write(root.join("source.txt"), "fixture").expect("write source file");

    let workspace = discover(root).expect("discover Git workspace");
    let outcome = walk(&workspace, &WalkLimits::default()).expect("walk files");
    let paths: Vec<_> = outcome
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();

    assert_eq!(paths, [".gitignore", "source.txt"]);
    assert!(workspace.revision.is_none());
}

#[test]
fn discovery_rejects_an_explicit_worktree_override() {
    if !git_available() {
        return;
    }
    let directory = tempdir().expect("create repository");
    let root = directory.path();
    git(root, &["init", "--quiet"]);
    git(root, &["config", "core.worktree", "."]);

    let result = discover(root);

    assert!(
        matches!(result, Err(WorkspaceError::UntrustedRepositoryLayout(_))),
        "{result:?}"
    );
}

#[test]
fn discovery_reports_a_missing_head_commit_as_a_git_error() {
    if !git_available() {
        return;
    }
    let directory = tempdir().expect("create repository");
    let root = directory.path();
    git(root, &["init", "--quiet", "--object-format=sha1"]);
    fs::write(
        root.join(".git/HEAD"),
        "1111111111111111111111111111111111111111\n",
    )
    .expect("write detached HEAD with missing object");

    let result = discover(root);

    assert!(
        matches!(result, Err(WorkspaceError::Git { .. })),
        "{result:?}"
    );
}

#[test]
fn walk_marks_only_files_strictly_over_the_size_limit_as_oversized() {
    let directory = tempdir().expect("create workspace");
    let root = directory.path();
    fs::write(root.join("at-limit"), "12").expect("write file at limit");
    fs::write(root.join("over-limit"), "123").expect("write file over limit");
    let workspace = discover(root).expect("discover workspace");
    let limits = WalkLimits {
        max_file_bytes: 2,
        ..WalkLimits::default()
    };

    let outcome = walk(&workspace, &limits).expect("walk files");
    let files: Vec<_> = outcome
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.size, file.oversized))
        .collect();

    assert_eq!(files, [("at-limit", 2, false), ("over-limit", 3, true)]);
}

#[test]
fn linked_git_worktree_uses_its_own_index_directory() {
    if !git_available() {
        return;
    }
    let fixture = tempdir().expect("create worktree fixture");
    let main = fixture.path().join("main");
    let linked = fixture.path().join("linked");
    fs::create_dir(&main).expect("create main worktree");
    git(&main, &["init", "--quiet"]);
    git(
        &main,
        &["commit", "--quiet", "--allow-empty", "-m", "Initial"],
    );
    git(
        &main,
        &["worktree", "add", "--quiet", "--detach", "../linked"],
    );
    let nested = linked.join("nested");
    fs::create_dir(&nested).expect("create linked worktree subdirectory");

    let main_workspace = discover(&main).expect("discover main worktree");
    let linked_workspace = discover(&nested).expect("discover linked worktree");

    assert_eq!(
        linked_workspace.kind,
        WorkspaceKind::Git {
            is_linked_worktree: true
        }
    );
    assert_eq!(
        linked_workspace.root,
        linked.canonicalize().expect("canonical worktree")
    );
    assert!(linked_workspace.revision.is_some());
    assert_eq!(linked_workspace.revision, main_workspace.revision);
    assert_eq!(
        linked_workspace.index_dir(),
        main_workspace
            .index_dir()
            .parent()
            .expect("main git directory")
            .join("worktrees/linked/rhumbly")
    );
}

#[test]
fn sha256_git_repository_reports_a_64_character_revision() {
    if !git_available() {
        return;
    }
    let directory = tempdir().expect("create repository");
    let root = directory.path();
    git(root, &["init", "--quiet", "--object-format=sha256"]);
    git(
        root,
        &["commit", "--quiet", "--allow-empty", "-m", "Initial"],
    );

    let workspace = discover(root).expect("discover SHA-256 repository");

    let revision = workspace.revision.expect("HEAD revision");
    assert_eq!(revision.as_str().len(), 64);
}

#[test]
fn walk_rejects_a_workspace_over_its_file_limit() {
    let directory = tempdir().expect("create workspace");
    for file in ["a", "b"] {
        fs::write(directory.path().join(file), "").expect("write source file");
    }
    let workspace = discover(directory.path()).expect("discover workspace");
    let limits = WalkLimits {
        max_files: 1,
        ..WalkLimits::default()
    };

    let result = walk(&workspace, &limits);

    assert!(matches!(result, Err(WorkspaceError::TooManyFiles(1))));
}

#[path = "discovery_and_walk/deleted_scope.rs"]
mod deleted_scope;
