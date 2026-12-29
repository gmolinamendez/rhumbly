//! Git's line-ending conversion is not a change; real edits in a CRLF checkout are.

use super::{entries, git, repo, report, rhumbly, write};
use serde_json::{Value, json};
use std::{fs, path::Path};

const SOURCE: &str = "fn first() -> i32 {\n    1\n}\n\nfn second() -> i32 {\n    2\n}\n\nfn third() -> i32 {\n    3\n}\n";

fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

/// A repository committed with LF and checked out with CRLF, as `core.autocrlf=true` does.
fn crlf_checkout(files: &[(&str, &str)]) -> tempfile::TempDir {
    let repo = repo(files);
    git(repo.path(), &["config", "core.autocrlf", "true"]);
    for (path, content) in files {
        write(repo.path(), path, crlf(content));
    }
    repo
}

fn changed_paths(report: &Value) -> Vec<&str> {
    entries(report, "changed_files")
        .iter()
        .map(|file| file["path"].as_str().expect("path"))
        .collect()
}

fn status(repo: &Path) -> Value {
    let mut command = rhumbly(repo, &["status", "--git", "--format", "json"]);
    let result = command.assert().success();
    serde_json::from_slice(&result.get_output().stdout).expect("parse status")
}

#[test]
fn a_clean_crlf_checkout_has_no_changes() {
    let repo = crlf_checkout(&[("main.rs", SOURCE), ("notes.txt", "one\ntwo\n")]);

    assert_eq!(changed_paths(&report(repo.path(), &[])), Vec::<&str>::new());
    assert_eq!(status(repo.path())["unstaged"], json!([]));
    let mut affected = rhumbly(repo.path(), &["tests", "--affected", "--format", "json"]);
    let output = affected.assert().success();
    let affected: Value = serde_json::from_slice(&output.get_output().stdout).expect("parse tests");
    assert_eq!(
        affected["test_recommendation"]["reasons"],
        json!(["no_changes"])
    );
}

#[test]
fn an_edit_in_a_crlf_checkout_reports_only_the_edited_line() {
    let repo = crlf_checkout(&[("main.rs", SOURCE)]);
    let edited = crlf(SOURCE).replace("    2\r\n", "    20\r\n");
    write(repo.path(), "main.rs", &edited);

    let impact = report(repo.path(), &[]);

    let file = &entries(&impact, "changed_files")[0];
    let hunks = entries(file, "hunks");
    assert_eq!(hunks.len(), 1, "{impact}");
    let after = &hunks[0]["after"];
    let range = after["start"].as_u64().expect("start") as usize
        ..after["end"].as_u64().expect("end") as usize;
    assert_eq!(&edited[range], "    20\r\n");
    assert_eq!(
        file["after"]["file_hash"],
        blake3::hash(edited.as_bytes()).to_string()
    );
    let symbols = entries(&impact, "changed_symbols");
    assert_eq!(symbols.len(), 1, "{impact}");
    assert_eq!(symbols[0]["name"], "second");
    assert_eq!(symbols[0]["contract_change"], "body_only");
}

#[test]
fn attributes_decide_the_conversion_for_each_path() {
    let attributes = "forced.rs text eol=crlf\nexact.rs -text\n";
    let repo = repo(&[
        (".gitattributes", attributes),
        ("forced.rs", SOURCE),
        ("exact.rs", SOURCE),
        ("plain.rs", SOURCE),
    ]);
    git(repo.path(), &["config", "core.autocrlf", "false"]);
    for path in ["forced.rs", "exact.rs", "plain.rs"] {
        write(repo.path(), path, crlf(SOURCE));
    }

    let impact = report(repo.path(), &[]);
    assert_eq!(changed_paths(&impact), ["exact.rs", "plain.rs"]);
    assert_eq!(
        status(repo.path())["unstaged"],
        json!(["exact.rs", "plain.rs"])
    );

    git(repo.path(), &["config", "core.autocrlf", "true"]);
    assert_eq!(changed_paths(&report(repo.path(), &[])), ["exact.rs"]);
}

#[test]
fn a_file_committed_with_crlf_keeps_the_exact_comparison() {
    let stored = crlf(SOURCE);
    let repo = repo(&[("main.rs", &stored)]);
    git(repo.path(), &["config", "core.autocrlf", "true"]);
    write(
        repo.path(),
        "main.rs",
        stored.replace("    2\r\n", "    20\r\n"),
    );

    let impact = report(repo.path(), &[]);

    let file = &entries(&impact, "changed_files")[0];
    assert_eq!(entries(file, "hunks").len(), 1, "{impact}");
}

#[test]
fn external_clean_filters_never_run() {
    let repo = crlf_checkout(&[("main.rs", SOURCE), (".gitattributes", "*.rs filter=spy\n")]);
    write(repo.path(), ".gitattributes", "*.rs filter=spy\n");
    let marker = repo.path().join("filter-ran");
    let command = format!("touch '{}'", marker.to_string_lossy().replace('\\', "/"));
    git(repo.path(), &["config", "filter.spy.clean", &command]);
    write(repo.path(), "main.rs", crlf(&SOURCE.replace('2', "20")));

    report(repo.path(), &[]);
    status(repo.path());

    assert!(!fs::exists(marker).expect("probe marker"));
}

#[test]
fn a_commit_that_changed_line_endings_is_still_reported() {
    let repo = repo(&[("main.rs", SOURCE)]);
    write(repo.path(), "main.rs", crlf(SOURCE));
    git(repo.path(), &["commit", "-qam", "store CRLF"]);
    git(repo.path(), &["config", "core.autocrlf", "true"]);

    let since_lf = report(repo.path(), &["--base", "HEAD~1"]);
    assert_eq!(changed_paths(&since_lf), ["main.rs"]);
    assert_eq!(changed_paths(&report(repo.path(), &[])), Vec::<&str>::new());
}

#[test]
fn a_multiline_signature_string_keeps_its_contract_in_a_crlf_checkout() {
    let source = "<?php\nfunction greet(string $text = 'one\ntwo'): int {\n    return 1;\n}\n";
    let repo = crlf_checkout(&[("greet.php", source)]);
    let edited = crlf(source).replace("return 1", "return 2");
    write(repo.path(), "greet.php", edited);

    let impact = report(repo.path(), &[]);

    let symbols = entries(&impact, "changed_symbols");
    assert_eq!(symbols.len(), 1, "{impact}");
    assert_eq!(symbols[0]["contract_change"], "body_only");
}
