use super::{git, pinned_checkout, read_json, rhumbly, write_manifest};
use predicates::prelude::*;
use serde_json::{Value, json};
use std::{env, fs, os::unix::fs::PermissionsExt, path::Path};
use tempfile::tempdir;

#[test]
fn truth_build_requires_tool_trust_and_a_bounded_sample_size() {
    let root = tempdir().expect("create evaluation root");
    write_manifest(root.path(), "0123456789012345678901234567890123456789");
    rhumbly(root.path(), &["truth", "build", "--allow-network"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--trust-tool"));
    for per_repo in ["0", "201"] {
        rhumbly(
            root.path(),
            &[
                "truth",
                "build",
                "--allow-network",
                "--trust-tool",
                "--per-repo",
                per_repo,
            ],
        )
        .assert()
        .failure()
        .stderr(predicate::str::contains("--per-repo"));
    }
}

#[test]
fn truth_build_runs_the_indexer_in_a_disposable_pinned_worktree() {
    let root = tempdir().expect("create evaluation root");
    let (cache, checkout, sha) = pinned_checkout(root.path());
    fs::create_dir_all(root.path().join("eval/queries")).expect("create evaluation data directory");
    let bin = root.path().join("bin");
    fs::create_dir(&bin).expect("create isolated tool directory");
    write_fake_indexer(&bin.join("rust-analyzer"));
    let parent_path = env::var_os("PATH").expect("PATH used to discover git");
    let path = env::join_paths(std::iter::once(bin).chain(env::split_paths(&parent_path)))
        .expect("construct test PATH");

    let assert = rhumbly(
        root.path(),
        &[
            "--format",
            "json",
            "truth",
            "build",
            "--trust-tool",
            "--allow-network",
        ],
    )
    .env("PATH", path)
    .arg("--cache")
    .arg(&cache)
    .assert()
    .success();
    let document: Value =
        serde_json::from_slice(&assert.get_output().stdout).expect("stdout is one JSON document");
    assert_eq!(document["schema"], "rhumbly.eval.truth_build.v1");
    assert_eq!(document["records"][0]["id"], "tiny");
    assert_eq!(document["records"][0]["status"], "built");

    let generated = root.path().join("eval/queries/dev-generated");
    let queries: Vec<Value> = fs::read_to_string(generated.join("tiny.jsonl"))
        .expect("read generated queries")
        .lines()
        .map(|line| serde_json::from_str(line).expect("parse generated query"))
        .collect();
    let calls = queries
        .iter()
        .find(|query| query["id"] == "tiny-calls-001")
        .expect("call-site query");
    assert_eq!(calls["kind"], "call_sites");
    assert_eq!(calls["target"], "Tiny.run");
    assert_eq!(
        calls["relevant"],
        json!([{"path": "lib.rs", "start_byte": 17, "end_byte": 18, "grade": 2}])
    );
    let query = queries
        .iter()
        .find(|query| query["target"] == "sample")
        .expect("definition query");
    assert_eq!(
        query["relevant"],
        json!([{"path": "lib.rs", "start_byte": 7, "end_byte": 13, "grade": 2}])
    );
    assert_eq!(query["truth"]["source"], "static:rust-analyzer");
    let metadata = read_json(&generated.join("tiny.meta.json"));
    assert_eq!(metadata["sha"], sha);
    assert_eq!(metadata["tool_version"], "fixture 1.0");
    assert_eq!(metadata["call_sampled"], 1);
    assert_eq!(
        fs::read_to_string(cache.join("logs/tiny-truth.log")).expect("read indexer log"),
        "fixture diagnostic\n"
    );
    assert_eq!(
        fs::read_to_string(checkout.join("lib.rs")).expect("read pinned source"),
        "pub fn sample() {}\n"
    );
    assert!(!cache.join("work/tiny").exists());
    let worktrees = git(&checkout, &["worktree", "list", "--porcelain"]);
    assert_eq!(
        worktrees
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count(),
        1
    );
}

fn write_fake_indexer(path: &Path) {
    fn message(tag: u8, bytes: &[u8]) -> Vec<u8> {
        let length = u8::try_from(bytes.len()).expect("fixture length fits in two varint bytes");
        let mut encoded = vec![tag];
        if length < 128 {
            encoded.push(length);
        } else {
            encoded.extend([length & 0x7f | 0x80, 1]);
        }
        encoded.extend(bytes);
        encoded
    }

    let occurrence = |range: [u8; 3], symbol: &[u8], roles: u8| {
        let mut bytes = vec![10, 3, range[0], range[1], range[2]];
        bytes.extend(message(18, symbol));
        bytes.extend([24, roles]);
        message(18, &bytes)
    };
    let mut document = message(10, b"lib.rs");
    document.extend(occurrence(
        [0, 7, 13],
        b"rust-analyzer cargo tiny 1.0 sample.",
        1,
    ));
    // The method is defined on `pub` and referenced at the closing brace: arbitrary but valid ranges.
    document.extend(occurrence(
        [0, 0, 3],
        b"rust-analyzer cargo tiny 1.0 Tiny#run().",
        1,
    ));
    document.extend(occurrence(
        [0, 17, 18],
        b"rust-analyzer cargo tiny 1.0 Tiny#run().",
        0,
    ));
    document.extend([48, 1]);
    let index = message(18, &document);
    let escaped: String = index.iter().map(|byte| format!(r"\0{byte:03o}")).collect();

    let script = format!(
        r#"#!/bin/sh
set -eu
if [ "$1" = --version ]; then
    printf '%s\n' 'rust-analyzer fixture 1.0'
    exit 0
fi
[ "$#" -eq 4 ]
[ "$1" = scip ]
[ -f "$2/lib.rs" ]
[ "$3" = --output ]
case "$2" in */work/tiny) ;; *) exit 2 ;; esac
case "$CARGO_TARGET_DIR" in */target/tiny) ;; *) exit 2 ;; esac
: > "$2/lib.rs"
printf '%s\n' 'fixture diagnostic' >&2
printf '%b' '{escaped}' > "$4"
"#
    );
    fs::write(path, script).expect("write fake rust-analyzer");
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .expect("mark fake indexer executable");
}
