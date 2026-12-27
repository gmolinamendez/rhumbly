#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use rhumbly_eval::{EvalError, check_holdout};
use tempfile::tempdir;

const ALLOWLIST: &[&str] = &[
    "crates/eval/src/holdout.rs",
    "crates/eval/tests/holdout_guard.rs",
    "crates/cli/src/eval.rs",
    "crates/cli/tests/eval.rs",
    "eval/README.md",
    "eval/truth/README.md",
    ".github/workflows/ci.yml",
    ".github/CODEOWNERS",
];

#[test]
fn held_out_queries_are_only_mentioned_by_approved_files() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut references = Vec::new();
    for directory in ["crates", "eval", ".github"] {
        find_references(&root, &root.join(directory), &mut references).expect("scan guard scope");
    }
    let scripts = root.join("scripts");
    if scripts
        .try_exists()
        .expect("check optional scripts directory")
    {
        find_references(&root, &scripts, &mut references).expect("scan scripts");
    }
    references.sort_unstable();
    assert!(
        references.is_empty(),
        "unexpected holdout references: {references:?}"
    );
}

fn find_references(
    root: &Path,
    directory: &Path,
    references: &mut Vec<(PathBuf, usize)>,
) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_symlink() {
            return Err(io::Error::other(format!(
                "symlink in guard scope: {path:?}"
            )));
        }
        if kind.is_dir() {
            find_references(root, &path, references)?;
        } else if kind.is_file() {
            let relative = path.strip_prefix(root).map_err(io::Error::other)?;
            if allowed_file(relative) {
                continue;
            }
            let source = fs::read(&path)?;
            for (index, line) in String::from_utf8_lossy(&source).lines().enumerate() {
                if mentions_held_out_data(line) && !permitted_declaration(relative, line.trim()) {
                    references.push((relative.to_owned(), index + 1));
                }
            }
        }
    }
    Ok(())
}

fn allowed_file(relative: &Path) -> bool {
    ALLOWLIST
        .iter()
        .any(|allowed| relative == Path::new(allowed))
        || (relative.parent() == Some(Path::new("eval/queries"))
            && relative
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("holdout.")))
}

fn permitted_declaration(relative: &Path, line: &str) -> bool {
    relative == Path::new("crates/eval/src/lib.rs")
        && matches!(
            line,
            "mod holdout;" | "pub use holdout::{Suite, check_holdout};"
        )
}

fn mentions_held_out_data(line: &str) -> bool {
    line.split(|character: char| !character.is_alphanumeric() && character != '_')
        .any(|word| word.eq_ignore_ascii_case("holdout"))
}

#[test]
fn reference_guard_matches_the_whole_word_without_case_sensitivity() {
    assert!(mentions_held_out_data("eval/queries/HoldOUT.jsonl"));
    assert!(mentions_held_out_data("holdout-change-approved"));
    assert!(!mentions_held_out_data("check_holdout HoldoutMismatch"));
}

#[test]
fn holdout_check_detects_tampering_with_the_locked_file() {
    let directory = tempdir().expect("create workspace");
    let queries = directory.path().join("eval/queries");
    fs::create_dir_all(&queries).expect("create query directory");
    let holdout = queries.join("holdout.jsonl");
    fs::write(&holdout, []).expect("create empty holdout");
    fs::write(
        queries.join("holdout.lock"),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262\n",
    )
    .expect("write lock");

    check_holdout(directory.path()).expect("validate original holdout");

    fs::write(&holdout, b" ").expect("alter locked bytes");
    assert!(matches!(
        check_holdout(directory.path()),
        Err(EvalError::HoldoutMismatch { .. })
    ));
}

#[test]
fn holdout_lock_rejects_malformed_contents() {
    const HASH: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
    let directory = tempdir().expect("create workspace");
    let queries = directory.path().join("eval/queries");
    fs::create_dir_all(&queries).expect("create query directory");
    fs::write(queries.join("holdout.jsonl"), []).expect("create empty query file");
    let lock = queries.join("holdout.lock");

    for contents in [HASH.to_owned(), format!("{HASH}\n")] {
        fs::write(&lock, contents).expect("write valid lock");
        check_holdout(directory.path()).expect("validate lock");
    }
    for (case, contents) in [
        ("extra newline", format!("{HASH}\n\n")),
        ("leading space", format!(" {HASH}")),
        ("uppercase", HASH.to_ascii_uppercase()),
        ("short", HASH[..63].to_owned()),
        ("oversized", format!("{HASH}\n{}", " ".repeat(128))),
        ("trailing text", format!("{HASH}\nextra")),
    ] {
        fs::write(&lock, contents).expect("write malformed lock");
        assert!(
            matches!(check_holdout(directory.path()), Err(EvalError::Invalid(message)) if message.contains("malformed lock")),
            "{case} should be rejected as a malformed lock"
        );
    }
}
