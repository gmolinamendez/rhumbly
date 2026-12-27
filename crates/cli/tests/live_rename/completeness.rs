//! When a rename preview says that it may be incomplete.

use super::{OFFSET, edits, rename, rename_at, rename_text, repository, run};
use crate::typescript_server::SOURCE;
use serde_json::{Value, json};
use std::fs;

/// A silent server edits one use, so this file keeps none.
const ONE_USE: &str = "export function parsePage() {}\n";

pub fn loaded_project_without_other_uses_has_no_gaps() {
    let repo = repository(&[("tsconfig.json", "{}"), ("a.ts", SOURCE)]);
    let report = rename(repo.path(), "a.ts", "loads");
    assert_eq!(edits(&report), 3, "{report}");
    assert_eq!(
        report["completeness"]["status"], "no_gaps_found",
        "{report}"
    );
    assert_eq!(report["completeness"]["reasons"], json!([]));
    assert!(report.get("project_loaded").is_none(), "{report}");
    let text = rename_text(repo.path(), "a.ts", "loads");
    assert!(text.starts_with("edit preview\n"), "{text}");
}

pub fn unloaded_project_reports_the_files_left_out() {
    let repo = repository(&[
        ("a.ts", SOURCE),
        ("b.ts", "parsePage();\n"),
        ("c/d.js", "parsePage();\nparsePage();\n"),
    ]);
    let report = rename(repo.path(), "a.ts", "silent");
    assert_eq!(edits(&report), 1, "{report}");
    let completeness = &report["completeness"];
    assert_eq!(completeness["status"], "unconfirmed", "{report}");
    assert_eq!(
        completeness["reasons"],
        json!([
            "project_load_unconfirmed",
            "name_in_other_files",
            "name_in_edited_files"
        ])
    );
    assert_eq!(completeness["other_files"], 2);
    assert_eq!(completeness["examples"], json!(["b.ts", "c/d.js"]));
    let text = rename_text(repo.path(), "a.ts", "silent");
    let first = text.lines().next().expect("first line");
    for part in ["may be incomplete", "2 files have", "b.ts", "c/d.js"] {
        assert!(first.contains(part), "missing {part:?}: {text}");
    }
    assert!(
        text.contains("\n  a.ts\n    1  export function renamed() {}"),
        "{text}"
    );
}

pub fn unloaded_project_without_other_uses_is_unconfirmed() {
    let repo = repository(&[("a.ts", SOURCE)]);
    let report = rename(repo.path(), "a.ts", "silent");
    assert_eq!(edits(&report), 1);
    let completeness = &report["completeness"];
    assert_eq!(completeness["status"], "unconfirmed", "{report}");
    assert_eq!(
        completeness["reasons"],
        json!(["project_load_unconfirmed", "name_in_edited_files"])
    );
    assert_eq!(completeness["other_files"], 0);
}

pub fn loaded_project_reports_files_it_does_not_include() {
    let repo = repository(&[
        ("tsconfig.json", "{}"),
        ("a.ts", SOURCE),
        ("tools/outside.mts", "parsePage();\n"),
        ("View.VUE", "<script>parsePage()</script>\n"),
    ]);
    let report = rename(repo.path(), "a.ts", "loads");
    assert_eq!(edits(&report), 3);
    let completeness = &report["completeness"];
    assert_eq!(completeness["reasons"], json!(["name_in_other_files"]));
    assert_eq!(
        completeness["examples"],
        json!(["View.VUE", "tools/outside.mts"])
    );
}

pub fn only_whole_names_in_editable_files_count() {
    let repo = repository(&[
        ("tsconfig.json", "{}"),
        ("a.ts", SOURCE),
        (
            "b.ts",
            "parsePageTwo(); $parsePage(); parsePage$(); éparsePage();\n",
        ),
        ("README.md", "Call parsePage.\n"),
        ("c.py", "parsePage()\n"),
        (".gitignore", "generated/\n"),
        ("generated/d.ts", "parsePage();\n"),
        // Another worktree of this repository holds a copy of every file.
        (".git/HEAD", "ref: refs/heads/main\n"),
        (".git/config", "[core]\n\trepositoryformatversion = 0\n"),
        (".git/objects/keep", ""),
        (".git/refs/keep", ""),
        ("copies/x/a.ts", SOURCE),
    ]);
    let gitdir = repo.path().join(".git/worktrees/x");
    fs::write(
        repo.path().join("copies/x/.git"),
        format!("gitdir: {}\n", gitdir.display()),
    )
    .expect("worktree marker");
    let report = rename(repo.path(), "a.ts", "loads");
    assert_eq!(
        report["completeness"]["status"], "no_gaps_found",
        "{report}"
    );
}

pub fn other_languages_check_files_but_not_loading() {
    let repo = repository(&[("a.rs", ONE_USE), ("b.rs", "fn other() {}\n")]);
    let report = rename(repo.path(), "a.rs", "silent");
    assert_eq!(
        report["completeness"]["status"], "no_gaps_found",
        "{report}"
    );
    fs::write(repo.path().join("b.rs"), "fn other() { parsePage() }\n").expect("use");
    let report = rename(repo.path(), "a.rs", "silent");
    assert_eq!(
        report["completeness"]["reasons"],
        json!(["name_in_other_files"]),
        "{report}"
    );
}

pub fn a_position_without_a_name_is_unconfirmed() {
    let repo = repository(&[("tsconfig.json", "{}"), ("a.ts", SOURCE)]);
    let after_parentheses = SOURCE.find(" {}").expect("offset").to_string();
    let report = rename_at(repo.path(), "a.ts", "loads", &after_parentheses);
    assert_eq!(
        report["completeness"]["reasons"],
        json!(["name_unknown"]),
        "{report}"
    );
}

pub fn a_cut_preview_is_unconfirmed() {
    let repo = repository(&[("tsconfig.json", "{}"), ("a.ts", SOURCE)]);
    let command = [
        "semantic",
        "rename",
        "a.ts",
        "--offset",
        OFFSET,
        "--new-name",
        "renamed",
        "--limit",
        "1",
    ];
    let text = run(repo.path(), "json", "loads", &command);
    let report: Value = serde_json::from_str(&text).expect("JSON preview");
    assert_eq!(report["preview"]["truncated"], true);
    assert_eq!(
        report["completeness"]["reasons"],
        json!(["name_in_edited_files", "preview_truncated"]),
        "{report}"
    );
}

pub fn php_names_match_in_any_case() {
    let repo = repository(&[("a.php", SOURCE), ("b.php", "<?php\nparsepage();\n")]);
    let report = rename(repo.path(), "a.php", "silent");
    assert_eq!(report["completeness"]["examples"], json!(["b.php"]));
    let repo = repository(&[("a.rs", SOURCE), ("b.rs", "parsepage();\n")]);
    let report = rename(repo.path(), "a.rs", "silent");
    assert_eq!(report["completeness"]["other_files"], 0, "{report}");
}

pub fn a_dropped_file_operation_is_unconfirmed() {
    let repo = repository(&[("a.rs", ONE_USE)]);
    let report = rename(repo.path(), "a.rs", "moves_file");
    assert_eq!(edits(&report), 1);
    assert_eq!(
        report["completeness"]["reasons"],
        json!(["changes_left_out"]),
        "{report}"
    );
}

pub fn unreadable_text_is_not_checked() {
    let repo = repository(&[("a.rs", ONE_USE), ("b.rs", "p\0a\0r\0s\0e\0")]);
    let report = rename(repo.path(), "a.rs", "silent");
    assert_eq!(
        report["completeness"]["reasons"],
        json!(["files_not_checked"])
    );
    assert_eq!(report["completeness"]["unchecked_files"], 1);
}

/// The search skips ignored folders, so it says nothing about the files around `a.rs` there.
pub fn a_file_in_an_ignored_folder_is_not_checked() {
    let repo = repository(&[
        (".gitignore", "ignored/\n"),
        ("ignored/a.rs", ONE_USE),
        ("ignored/b.rs", "parsePage();\n"),
    ]);
    let report = rename(repo.path(), "ignored/a.rs", "silent");
    assert_eq!(edits(&report), 1);
    assert_eq!(
        report["completeness"]["reasons"],
        json!(["files_not_checked"]),
        "{report}"
    );
}

pub fn a_file_of_an_unknown_language_is_not_checked() {
    let repo = repository(&[("a.vue", SOURCE), ("b.ts", "parsePage();\n")]);
    let report = rename(repo.path(), "a.vue", "silent");
    assert_eq!(
        report["completeness"]["reasons"],
        json!(["files_not_checked"]),
        "{report}"
    );
}
