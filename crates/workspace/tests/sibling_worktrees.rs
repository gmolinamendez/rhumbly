//! Files of the same repository's other worktrees are copies, not project files.
#![allow(clippy::expect_used)]

use rhumbly_core::RelativePath;
use rhumbly_workspace::in_sibling_worktree;
use std::{fs, path::Path};

fn sibling(root: &Path, path: &str) -> bool {
    in_sibling_worktree(root, &RelativePath::new(path).expect("relative path"))
}

fn marker(folder: &Path, gitdir: &str) {
    fs::create_dir_all(folder).expect("folder");
    fs::write(folder.join(".git"), format!("gitdir: {gitdir}\n")).expect("marker");
}

#[test]
fn only_worktrees_of_the_same_repository_match() {
    let temp = tempfile::tempdir().expect("tempdir");
    let base = temp.path().canonicalize().expect("canonical");
    let root = base.join("main");
    let git = root.join(".git");
    fs::create_dir_all(git.join("worktrees/copy")).expect("git folder");
    fs::create_dir_all(base.join("other/.git/worktrees/x")).expect("other repository");
    marker(
        &root.join(".claude/worktrees/copy"),
        git.join("worktrees/copy").to_str().expect("path"),
    );
    marker(&root.join("relative"), "../.git/worktrees/relative");
    marker(&root.join("module"), "../.git/modules/module");
    marker(
        &root.join("foreign"),
        base.join("other/.git/worktrees/x").to_str().expect("path"),
    );
    fs::create_dir_all(root.join("clone/.git")).expect("clone");

    assert!(sibling(&root, ".claude/worktrees/copy/src/a.ts"));
    assert!(sibling(&root, "relative/a.ts"));
    for path in [
        "a.ts",
        "src/a.ts",
        "module/a.ts",
        "clone/a.ts",
        "foreign/a.ts",
    ] {
        assert!(!sibling(&root, path), "{path}");
    }

    // A linked worktree can itself contain further worktrees of the repository.
    let linked = root.join(".claude/worktrees/copy");
    marker(
        &linked.join("inner"),
        git.join("worktrees/inner").to_str().expect("path"),
    );
    assert!(!sibling(&linked, "src/a.ts"));
    assert!(sibling(&linked, "inner/a.ts"));

    // A plain folder that holds worktrees has no repository of its own to be a copy of.
    assert!(!sibling(&root.join(".claude"), "worktrees/copy/src/a.ts"));
}
