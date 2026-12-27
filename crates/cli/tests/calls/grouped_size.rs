use super::{rhumbly, tempdir};
use serde_json::Value;
use std::{fmt::Write as _, fs, path::Path};

fn write(repo: &Path, rel: &str, text: &str) {
    let path = repo.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, text).expect("write fixture");
}

fn run_bytes(repo: &Path, args: &[&str]) -> Vec<u8> {
    rhumbly(repo, args)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone()
}

/// Generates a repo with `total_calls` calls spread across `files` files of 60-character paths.
pub(super) fn sized_repo(total_calls: usize, files: usize) -> tempfile::TempDir {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "src/domain/inventory/services/warehouse_stock_ledger_core.rs",
        "pub struct Stock;\nimpl Stock { pub fn post(&self) {} }\n",
    );
    let base_calls = total_calls / files;
    let extra = total_calls % files;
    for index in 0..files {
        let rel = format!("src/domain/inventory/handlers/warehouse_stock_handler_{index:02}.rs");
        assert!(
            (58..=66).contains(&rel.len()),
            "realistic ~60-char path, got {} ({rel})",
            rel.len()
        );
        let calls_here = base_calls + usize::from(index < extra);
        let mut src = String::from(
            "pub struct Handler;\nimpl Handler {\n    pub fn handle(&self, stock: &Stock) {\n",
        );
        for _ in 0..calls_here {
            writeln!(src, "        stock.post();").expect("write call");
        }
        src.push_str("    }\n}\n");
        write(repo.path(), &rel, &src);
    }
    rhumbly(repo.path(), &["index"]).assert().success();
    repo
}

#[test]
fn fifty_calls_in_twenty_four_files_fit_within_5_8_kb() {
    let repo = sized_repo(50, 24);
    let out = run_bytes(repo.path(), &["callers", "Stock.post", "--limit", "60"]);
    assert!(
        out.len() <= 5_939,
        "50 calls in 24 files took {} bytes (> 5.8 KB = 5939):\n{}",
        out.len(),
        String::from_utf8_lossy(&out)
    );
    let text = String::from_utf8(out).expect("utf-8");
    assert!(text.contains("50 calls in 24 files"), "{text}");
}

#[test]
fn thirteen_calls_in_nine_files_fit_within_1_5_kb() {
    let repo = sized_repo(13, 9);
    let out = run_bytes(repo.path(), &["callers", "Stock.post"]);
    assert!(
        out.len() <= 1_536,
        "13 calls in 9 files took {} bytes (> 1.5 KB = 1536):\n{}",
        out.len(),
        String::from_utf8_lossy(&out)
    );
    let text = String::from_utf8(out).expect("utf-8");
    assert!(text.contains("13 calls in 9 files"), "{text}");
}

#[test]
fn json_and_jsonl_keep_callers_and_refs_schema_and_candidate_groups() {
    let repo = super::grouped::php_repo();
    for format in ["json", "jsonl"] {
        let callers: Value = serde_json::from_slice(&run_bytes(
            repo.path(),
            &[
                "callers",
                "Stock.post",
                "--budget",
                "65536",
                "--format",
                format,
            ],
        ))
        .expect("callers json");
        assert_eq!(callers["schema"], "rhumbly.callers.v1");
        assert_eq!(callers["targets"].as_array().expect("targets").len(), 1);
        let groups = callers["results"].as_array().expect("results");
        let link_count: usize = groups
            .iter()
            .map(|g| g["links"].as_array().expect("links").len())
            .sum();
        let candidate_groups: usize = groups
            .iter()
            .filter_map(|g| g.get("candidate_groups").and_then(Value::as_array))
            .map(Vec::len)
            .sum();
        assert_eq!(link_count, 8, "{format}");
        assert_eq!(candidate_groups, 3, "{format}");

        let refs: Value = serde_json::from_slice(&run_bytes(
            repo.path(),
            &["refs", "post", "--format", format],
        ))
        .expect("refs json");
        assert_eq!(refs["schema"], "rhumbly.refs.v1");
        assert_eq!(refs["results"].as_array().expect("refs").len(), 11);
        assert!(refs["results"][0]["snippet"].is_string());
    }
}
