#![cfg(unix)]
#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

use assert_cmd::Command;
use serde_json::Value;

pub fn rhumbly(root: &Path, arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command.current_dir(root).arg("eval").args(arguments);
    command.timeout(Duration::from_secs(30));
    command
}

pub fn git(directory: &Path, arguments: &[&str]) -> String {
    let mut command = Command::new("git");
    for key in std::env::vars_os().map(|(key, _)| key) {
        if key.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(key);
        }
    }
    let output = command
        .current_dir(directory)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(arguments)
        .timeout(Duration::from_secs(10))
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    String::from_utf8(output)
        .expect("git output is UTF-8")
        .trim()
        .to_owned()
}

pub fn write_manifest(root: &Path, sha: &str) {
    let directory = root.join("eval/corpus");
    fs::create_dir_all(&directory).expect("create corpus directory");
    fs::write(
        directory.join("repos.toml"),
        format!(
            r#"
schema = "rhumbly.eval.corpus.v1"

[[repos]]
id = "tiny"
url = "https://example.com/project/tiny"
sha = "{sha}"
language = "rust"
loc_band = "<10k"
license = "MIT"
"#
        ),
    )
    .expect("write manifest");
}

pub fn pinned_checkout(root: &Path) -> (PathBuf, PathBuf, String) {
    let cache = root.join("cache");
    let checkout = cache.join("repos/tiny");
    fs::create_dir_all(&checkout).expect("create checkout directory");
    git(&checkout, &["init", "--quiet", "--object-format=sha1"]);
    fs::write(checkout.join("lib.rs"), "pub fn sample() {}\n").expect("write source");
    git(&checkout, &["add", "lib.rs"]);
    git(
        &checkout,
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
    );
    let sha = git(&checkout, &["rev-parse", "HEAD"]);
    write_manifest(root, &sha);
    (cache, checkout, sha)
}

pub fn read_json(path: &Path) -> Value {
    let bytes = fs::read(path).expect("read evaluation output");
    serde_json::from_slice(&bytes).expect("parse evaluation output")
}

#[path = "eval_corpus/run.rs"]
mod run;
#[path = "eval_corpus/truth.rs"]
mod truth;
