//! Compact diagnostics leave likely false findings out; JSON and MCP keep them (FR-03).

use super::{assert_parity, rhumbly, server};
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

const FOOTER: &str = "2 likely false findings left out (--all shows them)";
const REAL: &str = "lib.php:4:8 [error] (P1013): Undefined method";
const HELPERS: &str = "vendor/laravel/framework/src/Illuminate/Foundation";
const FILE: &[&str] = &["--path", "lib.php"];
const SWEEP: &[&str] = &["--workspace", "--language", "php", "--budget", "65536"];

fn diagnostics(repo: &Path, mode: &str, format: &str, flags: &[&str]) -> String {
    let result = rhumbly(repo)
        .args(["--format", format, "diagnostics", "--trust-lsp"])
        .args(flags)
        .args(["--server", &server(), "--server-arg=--rhumbly-mock-lsp"])
        .args(["--server-arg", mode])
        .assert()
        .success();
    String::from_utf8(result.get_output().stdout.clone()).expect("UTF-8 output")
}

fn json_report(repo: &Path, mode: &str, flags: &[&str]) -> Value {
    serde_json::from_str(&diagnostics(repo, mode, "json", flags)).expect("JSON report")
}

pub fn run() {
    let workspace = tempdir().expect("create workspace");
    let repo = workspace.path();
    fs::create_dir_all(repo.join(HELPERS)).expect("framework directory");
    fs::write(repo.join(HELPERS).join("helpers.php"), "<?php\n").expect("helpers");
    fs::write(repo.join(".gitignore"), "vendor/\n").expect("ignore file");
    fs::write(
        repo.join("lib.php"),
        "<?php\nauth()->user();\nauth()->id();\n$sale->missing();\n",
    )
    .expect("write fixture");
    compact_counts_what_it_leaves_out(repo);
    left_out_findings_do_not_use_the_limit(repo);
    json_and_mcp_keep_every_finding(repo);
    sweep_prints_the_count_once(repo);
}

fn compact_counts_what_it_leaves_out(repo: &Path) {
    let only = diagnostics(repo, "laravel_only", "compact", FILE);
    assert_eq!(only.trim_end(), format!("0 diagnostics\n{FOOTER}"));
    let mixed = diagnostics(repo, "laravel_mixed", "compact", FILE);
    assert_eq!(mixed.trim_end(), format!("{REAL}\n{FOOTER}"));
    let all = diagnostics(
        repo,
        "laravel_mixed",
        "compact",
        &[FILE, &["--all"]].concat(),
    );
    assert_eq!(all.lines().count(), 3, "{all}");
    assert!(all.contains("[likely false: Laravel forwards auth() calls"));
    assert!(!all.contains("left out"), "{all}");
}

fn left_out_findings_do_not_use_the_limit(repo: &Path) {
    let limited = [FILE, &["--limit", "1"]].concat();
    let compact = diagnostics(repo, "laravel_mixed", "compact", &limited);
    assert_eq!(compact.trim_end(), format!("{REAL}\n{FOOTER}"));
    let report = json_report(repo, "laravel_mixed", &limited);
    assert_eq!(report["diagnostics"].as_array().map(Vec::len), Some(1));
    assert_eq!(report["likely_false"], 1);
    assert_eq!(report["truncated"], true);
}

fn json_and_mcp_keep_every_finding(repo: &Path) {
    let output = diagnostics(repo, "laravel_mixed", "json", FILE);
    let report: Value = serde_json::from_str(&output).expect("JSON report");
    assert_eq!(report["diagnostics"].as_array().map(Vec::len), Some(3));
    assert_eq!(report["likely_false"], 2);
    assert!(report["diagnostics"][0]["note"].is_string(), "{report}");
    assert_parity(
        repo,
        "diagnostics",
        json!({"path":"lib.php","trust_lsp":true,"server":server(),
            "server_args":["--rhumbly-mock-lsp","laravel_mixed"]}),
        &output,
    );
    fs::write(repo.join("plain.php"), "<?php\n").expect("write clean file");
    let clean = json_report(repo, "laravel_mixed", &["--path", "plain.php"]);
    assert_eq!(clean.get("likely_false"), None, "{clean}");
}

fn sweep_prints_the_count_once(repo: &Path) {
    let header = "workspace diagnostics\nphp: 2/2 checked";
    let only = diagnostics(repo, "laravel_only", "compact", SWEEP);
    assert_eq!(only.trim_end(), format!("{header}\n{FOOTER}"));
    let limited = [SWEEP, &["--limit", "1"]].concat();
    let mixed = diagnostics(repo, "laravel_mixed", "compact", &limited);
    assert!(mixed.contains(REAL), "{mixed}");
    assert_eq!(mixed.lines().last(), Some(FOOTER), "{mixed}");
    let report = json_report(repo, "laravel_mixed", SWEEP);
    assert_eq!(report["likely_false"], 2);
    let findings = &report["files"]["lib.php"]["diagnostics"];
    assert_eq!(findings.as_array().map(Vec::len), Some(3), "{report}");
}
