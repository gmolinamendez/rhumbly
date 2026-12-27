use super::*;

#[test]
fn blob_object_is_rejected_as_a_base() {
    let repo = repo(&[("change.rs", BEFORE)]);
    let blob = git(repo.path(), &["rev-parse", "HEAD:change.rs"]);
    git(
        repo.path(),
        &["tag", "-am", "blob tag", "blob-tag", blob.trim()],
    );
    for base in [blob.trim(), "HEAD:change.rs", "blob-tag", "blob-tag^{}"] {
        rhumbly(repo.path(), &["impact", "--base", base])
            .assert()
            .code(1)
            .stdout(predicate::str::is_empty())
            .stderr(predicate::str::contains(
                "could not resolve base as a Git commit",
            ));
    }
}

#[test]
fn an_annotated_tag_and_parent_suffix_resolve_to_commits() {
    let repo = repo(&[("change.rs", BEFORE)]);
    let base = git(repo.path(), &["rev-parse", "HEAD"]);
    git(repo.path(), &["commit", "--allow-empty", "-qm", "second"]);
    git(repo.path(), &["tag", "-am", "annotated", "current"]);
    for expression in ["current~1", "current^{}^", "current^{commit}^1"] {
        let impact = report(repo.path(), &["--base", expression]);
        assert_eq!(impact["base_revision"], base.trim());
    }
}

#[test]
fn duplicate_base_entries_mark_the_comparison_incomplete() {
    let repo = repo(&[("change.rs", BEFORE)]);
    let blob = git(repo.path(), &["rev-parse", "HEAD:change.rs"]);
    let listing = format!("100644 blob {}\tchange.rs\0", blob.trim()).repeat(2);
    let base = commit_with_tree(repo.path(), &tree(repo.path(), listing.as_bytes()));
    let impact = report(repo.path(), &["--base", base.trim()]);
    assert_truncation(&impact, "duplicate_tree_entry");
    assert!(entries(&impact, "changed_files").is_empty());
}

#[test]
fn commit_message_search_is_rejected_as_a_base() {
    let repo = repo(&[("change.rs", BEFORE)]);
    for base in [":/base", "HEAD^{/base}"] {
        rhumbly(repo.path(), &["impact", "--base", base])
            .assert()
            .code(1)
            .stdout(predicate::str::is_empty())
            .stderr(predicate::str::contains(
                "could not resolve base as a Git commit",
            ));
    }
}

#[test]
#[cfg(unix)]
fn replacing_a_tracked_file_with_a_nonregular_entry_does_not_report_deletion() {
    use std::os::unix::fs::symlink;

    let repo = repo(&[
        ("directory.rs", BEFORE),
        ("link.rs", BEFORE),
        ("removed.rs", BEFORE),
    ]);
    for path in ["directory.rs", "link.rs", "removed.rs"] {
        fs::remove_file(repo.path().join(path)).expect("remove tracked file");
    }
    fs::create_dir(repo.path().join("directory.rs")).expect("replace file with directory");
    symlink("missing", repo.path().join("link.rs")).expect("replace file with broken symlink");

    let impact = report(repo.path(), &[]);
    let files = entries(&impact, "changed_files");
    let kinds: Vec<_> = files
        .iter()
        .map(|file| {
            (
                file["path"].as_str().expect("path"),
                file["kind"].as_str().expect("change kind"),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        [
            ("directory.rs", "unsupported"),
            ("link.rs", "unsupported"),
            ("removed.rs", "deleted"),
        ],
    );
    for file in &files[..2] {
        assert!(file["before"].is_null());
        assert!(file["after"].is_null());
    }
    assert_truncation(&impact, "unsupported_worktree_file");
}

#[test]
fn non_utf8_base_paths_are_reported_without_lossy_path_evidence() {
    let repo = repo(&[("change.rs", BEFORE)]);
    let blob = git(repo.path(), &["rev-parse", "HEAD:change.rs"]);
    let mut listing = format!("100644 blob {}\tchange.rs\0", blob.trim()).into_bytes();
    listing.extend_from_slice(format!("100644 blob {}\t", blob.trim()).as_bytes());
    listing.extend_from_slice(b"invalid-\xff.rs\0");
    let base = commit_with_tree(repo.path(), &tree(repo.path(), &listing));
    write(repo.path(), "change.rs", "fn change() -> i32 { 2 }\n");

    let impact = report(repo.path(), &["--base", base.trim()]);
    let files = entries(&impact, "changed_files");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["path"], "change.rs");
    assert_truncation(&impact, "unsupported_path");
}

#[test]
fn an_overlong_base_entry_marks_the_comparison_incomplete() {
    let repo = repo(&[("change.rs", BEFORE)]);
    let blob = git(repo.path(), &["rev-parse", "HEAD:change.rs"]);
    let name = "x".repeat(4097);
    let listing = format!("100644 blob {}\t{name}\0", blob.trim());
    let base = commit_with_tree(repo.path(), &tree(repo.path(), listing.as_bytes()));

    let impact = report(repo.path(), &["--base", base.trim()]);
    assert_truncation(&impact, "base_path_length");
    assert!(entries(&impact, "changed_files").is_empty());
}

#[test]
fn an_overlong_base_path_marks_the_comparison_incomplete() {
    let repo = repo(&[("change.rs", BEFORE)]);
    let blob = git(repo.path(), &["rev-parse", "HEAD:change.rs"]);
    let component = "x".repeat(255);
    let listing = format!("100644 blob {}\t{component}\0", blob.trim());
    let mut oid = tree(repo.path(), listing.as_bytes());
    for _ in 0..16 {
        let listing = format!("040000 tree {}\t{component}\0", oid.trim());
        oid = tree(repo.path(), listing.as_bytes());
    }
    let base = commit_with_tree(repo.path(), &oid);

    let impact = report(repo.path(), &["--base", base.trim()]);
    assert_truncation(&impact, "base_path_length");
    assert!(entries(&impact, "changed_files").is_empty());
}

#[test]
fn an_oversized_base_tree_marks_the_comparison_incomplete() {
    use std::fmt::Write as _;

    let repo = repo(&[("change.rs", BEFORE)]);
    let blob = git(repo.path(), &["rev-parse", "HEAD:change.rs"]);
    let mut listing = String::new();
    let prefix = "x".repeat(4092);
    // Each sorted, distinct entry needs 4096 name bytes plus its mode and object ID.
    for index in 0..2048 {
        write!(listing, "100644 blob {}\t{prefix}{index:04}\0", blob.trim())
            .expect("write fixture tree input");
    }
    let base = commit_with_tree(repo.path(), &tree(repo.path(), listing.as_bytes()));

    let impact = report(repo.path(), &["--base", base.trim()]);
    assert_truncation(&impact, "base_tree_size");
    assert!(entries(&impact, "changed_files").is_empty());
}

fn assert_truncation(impact: &Value, detail: &str) {
    assert!(
        entries(impact, "uncertainty")
            .iter()
            .any(|item| item["reason"] == "truncated" && item["detail"] == detail),
        "expected {detail}: {impact}"
    );
}

fn tree(repo: &Path, listing: &[u8]) -> String {
    let result = Command::new("git")
        .current_dir(repo)
        .args(["mktree", "-z"])
        .write_stdin(listing)
        .assert()
        .success();
    String::from_utf8(result.get_output().stdout.clone()).expect("tree object ID")
}

fn commit_with_tree(repo: &Path, oid: &str) -> String {
    git(repo, &["commit-tree", oid.trim(), "-m", "tree fixture"])
}

#[test]
fn source_under_a_base_or_staged_gitlink_is_excluded() {
    for commit_base_link in [false, true] {
        let repo = repo(&[("change.rs", BEFORE)]);
        let head = git(repo.path(), &["rev-parse", "HEAD"]);
        let entry = format!("160000,{},vendor", head.trim());
        git(
            repo.path(),
            &["update-index", "--add", "--cacheinfo", &entry],
        );
        if commit_base_link {
            git(repo.path(), &["commit", "-qm", "base gitlink"]);
            git(repo.path(), &["update-index", "--force-remove", "vendor"]);
        }
        write(repo.path(), "vendor/fixture.rs", "fn nested() {}\n");
        write(repo.path(), "change.rs", "fn change() -> i32 { 2 }\n");

        let impact = report(repo.path(), &[]);
        let files = entries(&impact, "changed_files");
        assert_eq!(files.len(), 1, "base gitlink {commit_base_link}: {impact}");
        assert_eq!(files[0]["path"], "change.rs");
        assert!(has_reason(&impact, "submodules_not_compared"));
    }
}

#[test]
fn an_unreadable_worktree_index_is_reported_instead_of_failing() {
    let repo = repo(&[("change.rs", BEFORE)]);
    write(repo.path(), ".git/index", b"not a git index");
    let impact = report(repo.path(), &[]);
    assert!(has_reason(&impact, "submodules_not_compared"));
}
