#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path, process};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const CALLS: &str = "(a:symbol)-[:calls]->(b:symbol)";
const SOURCE: &str = "fn entry() { middle(); }\nfn middle() { branch(); }\nfn branch() { leaf(); }\nfn leaf() {}\nfn other() { leaf(); }\n";

fn rhumbly(repo: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command.arg("--repo").arg(repo);
    command
}

fn indexed_repo() -> TempDir {
    let repo = tempdir().expect("create workspace");
    fs::write(repo.path().join("lib.rs"), SOURCE).expect("write call fixture");
    fs::write(
        repo.path().join("Types.cs"),
        "interface IWorker {}\nclass Base {}\nclass Worker : Base, IWorker {}\n",
    )
    .expect("write C# base fixture");
    rhumbly(repo.path()).arg("index").assert().success();
    repo
}

fn query(repo: &Path, pattern: &str) -> Command {
    let mut command = rhumbly(repo);
    command.args(["query", "--match", pattern, "--format", "json"]);
    command
}

fn output(command: &mut Command) -> Vec<u8> {
    command.assert().success().get_output().stdout.clone()
}

#[test]
fn rejects_an_unsupported_relationship() {
    let repo = tempdir().expect("create workspace");
    query(repo.path(), "(a:symbol)-[:unknown]->(b:symbol)")
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("relationship"));
}

#[test]
fn strict_query_rejects_a_stale_worktree_generation() {
    let repo = indexed_repo();
    query(repo.path(), CALLS).arg("--strict").assert().success();
    fs::write(repo.path().join("lib.rs"), "fn replacement() {}\n").expect("change call fixture");

    query(repo.path(), CALLS)
        .arg("--strict")
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains("stale"));
}

#[test]
fn mcp_query_matches_the_cli_json() {
    let repo = indexed_repo();
    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "query", "arguments": {"match": CALLS, "limit": 1}}}),
    ];
    let input: String = requests
        .iter()
        .map(|request| format!("{request}\n"))
        .collect();
    let response = output(rhumbly(repo.path()).arg("mcp").write_stdin(input));
    let responses: Vec<Value> = std::str::from_utf8(&response)
        .expect("UTF-8 responses")
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC response"))
        .collect();
    let tools = responses[0]["result"]["tools"].as_array().expect("tools");
    assert!(tools.iter().any(|tool| tool["name"] == "query"));
    let result = &responses[1]["result"];
    assert_eq!(result["isError"], false, "{result}");
    let cli = output(rhumbly(repo.path()).args([
        "query", "--match", CALLS, "--limit", "1", "--format", "jsonl",
    ]));
    let mcp_text = result["content"][0]["text"].as_str().expect("MCP JSON");
    assert_eq!(mcp_text.trim_end().lines().count(), 1);
    assert_eq!(mcp_text.as_bytes(), cli);
}

fn report(repo: &Path, pattern: &str, options: &[&str]) -> Value {
    serde_json::from_slice(&output(query(repo, pattern).args(options))).expect("query report")
}

fn results(report: &Value) -> &[Value] {
    report["results"].as_array().expect("query results")
}

#[test]
fn chained_calls_filter_symbols_and_keep_each_call_site() {
    let repo = indexed_repo();
    let pattern = r#"(a:symbol {name: "entry", kind: "function", path: "lib.rs"})-[:calls]->(b:symbol)-[:calls]->(c:symbol)-[:calls]->(d:symbol {name: "leaf"})"#;
    let query_report = report(repo.path(), pattern, &[]);
    assert_eq!(query_report["schema"], "rhumbly.query.v1");
    let paths = results(&query_report);
    assert_eq!(paths.len(), 1, "{query_report}");
    let path = &paths[0];
    for (index, (alias, name)) in [
        ("a", "entry"),
        ("b", "middle"),
        ("c", "branch"),
        ("d", "leaf"),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(path["nodes"][index]["alias"], alias);
        assert_eq!(path["nodes"][index]["name"], name);
    }
    for (edge, target) in path["edges"]
        .as_array()
        .expect("call edges")
        .iter()
        .zip(["middle", "branch", "leaf"])
    {
        assert_eq!(edge["kind"], "calls");
        assert_eq!(edge["path"], "lib.rs");
        assert_eq!(edge["provenance"]["certainty"], "inferred");
        assert_eq!(edge["provenance"]["revision"], query_report["revision"]);
        for key in ["file_hash", "extractor"] {
            assert!(!edge["provenance"][key].as_str().expect(key).is_empty());
        }
        let range = &edge["byte_range"];
        let start = usize::try_from(range["start"].as_u64().expect("start")).expect("byte offset");
        let end = usize::try_from(range["end"].as_u64().expect("end")).expect("byte offset");
        assert!(
            SOURCE[start..end].starts_with(target),
            "wrong call site: {edge}"
        );
    }
    assert_eq!(path["edges"].as_array().expect("call edges").len(), 3);
    let wrong_path = pattern.replace("lib.rs", "Types.cs");
    assert!(results(&report(repo.path(), &wrong_path, &[])).is_empty());
}

#[test]
fn base_queries_distinguish_csharp_classes_and_interfaces() {
    let repo = indexed_repo();
    let pattern =
        r#"(a:symbol {name: "Worker", language: "csharp"})-[:extends|implements]->(b:symbol)"#;
    let report = report(repo.path(), pattern, &[]);
    let paths = results(&report);
    assert_eq!(paths.len(), 2, "{report}");
    for (kind, name) in [("extends", "Base"), ("implements", "IWorker")] {
        let path = paths
            .iter()
            .find(|path| path["nodes"][1]["name"] == name)
            .expect("path to the declared base");
        let edge = &path["edges"][0];
        assert_eq!(edge["kind"], kind);
        assert_eq!(edge["path"], "Types.cs");
        assert_eq!(edge["provenance"]["certainty"], "candidate");
        assert_eq!(edge["provenance"]["revision"], report["revision"]);
        assert_eq!(
            edge["provenance"]["file_hash"],
            path["nodes"][0]["provenance"]["file_hash"]
        );
        let range = &edge["byte_range"];
        assert!(range["start"].as_u64().expect("start") < range["end"].as_u64().expect("end"));
    }
}

#[test]
fn a_limited_query_returns_a_stable_prefix() {
    let repo = indexed_repo();
    let all = report(repo.path(), CALLS, &[]);
    assert_eq!(results(&all).len(), 4);
    let first = output(query(repo.path(), CALLS).args(["--limit", "1"]));
    let limited: Value = serde_json::from_slice(&first).expect("limited report");
    assert_eq!(results(&limited), &results(&all)[..1]);
    assert_eq!(limited["truncation"]["reason"], "limit");
    assert_eq!(
        first,
        output(query(repo.path(), CALLS).args(["--limit", "1"]))
    );
}

#[test]
fn a_one_byte_budget_reports_omitted_results_without_emitting_paths() {
    let repo = indexed_repo();
    let report = report(repo.path(), CALLS, &["--budget", "1"]);
    assert!(results(&report).is_empty());
    assert_eq!(report["truncation"]["reason"], "budget");
    assert_eq!(report["budget_used"], 0);
    assert!(
        report["truncation"]["omitted_results"]
            .as_u64()
            .expect("omitted results")
            > 0
    );
}

#[test]
fn a_single_matching_symbol_is_consistent_across_output_formats() {
    let repo = indexed_repo();
    let pattern = r#"(target:symbol {name: "leaf", path: "lib.rs"})"#;
    let json = report(repo.path(), pattern, &[]);
    let paths = results(&json);
    assert_eq!(paths.len(), 1, "{json}");
    assert_eq!(paths[0]["nodes"][0]["name"], "leaf");
    assert_eq!(paths[0]["edges"], json!([]));

    let render = |format| {
        output(rhumbly(repo.path()).args(["query", "--match", pattern, "--format", format]))
    };
    let jsonl = render("jsonl");
    assert_eq!(jsonl.iter().filter(|&&byte| byte == b'\n').count(), 1);
    let line: Value = serde_json::from_slice(&jsonl).expect("one JSONL report");
    assert_eq!(line, json);
    let compact = render("compact");
    let compact_str = std::str::from_utf8(&compact).expect("compact UTF-8");
    assert!(compact_str.contains("target=leaf"));
    assert!(!compact_str.contains(" hash "));
    assert!(!compact_str.contains(" rev "));
    assert_eq!(compact, render("compact"));
}

#[test]
fn self_calls_keep_inferred_certainty_in_the_graph_projection() {
    let repo = tempdir().expect("create workspace");
    fs::write(
        repo.path().join("lib.rs"),
        "struct Worker; impl Worker { fn run(&self) { self.save(); } fn save(&self) {} }",
    )
    .expect("write self-call fixture");
    rhumbly(repo.path()).arg("index").assert().success();
    let pattern = r#"(a:symbol {name: "run"})-[:calls]->(b:symbol {name: "save"})"#;
    let report = report(repo.path(), pattern, &[]);
    let paths = results(&report);
    assert_eq!(paths.len(), 1, "{report}");
    let edge = &paths[0]["edges"][0];
    assert_eq!(edge["provenance"]["certainty"], "inferred");
    assert_eq!(edge["resolver"], "rhumbly.graph/1");
}

fn git(repo: &Path, args: &[&str]) -> String {
    let command = process::Command::new("git")
        .current_dir(repo)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "user.name=Rhumbly",
            "-c",
            "user.email=rhumbly@example.test",
        ])
        .args(args)
        .env("GIT_AUTHOR_DATE", "2024-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2024-01-01T00:00:00Z")
        .output()
        .expect("run fixture git command");
    assert!(
        command.status.success(),
        "{}",
        String::from_utf8_lossy(&command.stderr)
    );
    String::from_utf8(command.stdout)
        .expect("git stdout")
        .trim()
        .to_owned()
}

#[test]
fn an_explicit_revision_only_selects_the_published_generation() {
    let repo = tempdir().expect("create Git workspace");
    let repo = repo.path();
    git(repo, &["init", "--quiet"]);
    fs::write(repo.join("lib.rs"), SOURCE).expect("write call fixture");
    git(repo, &["add", "-f", "lib.rs"]);
    git(repo, &["commit", "--quiet", "-m", "indexed"]);
    let revision = git(repo, &["rev-parse", "HEAD"]);
    rhumbly(repo).arg("index").assert().success();

    let indexed = report(repo, CALLS, &["--rev", "HEAD"]);
    assert_eq!(indexed["revision"], revision);
    assert_eq!(indexed["freshness"], "fresh");
    assert_eq!(results(&indexed).len(), 4);

    git(
        repo,
        &["commit", "--quiet", "--allow-empty", "-m", "unpublished"],
    );
    let head = report(repo, CALLS, &["--rev", "HEAD"]);
    assert_eq!(head["freshness"], "unavailable");
    assert!(results(&head).is_empty());
    let pinned = report(repo, CALLS, &["--rev", &revision]);
    assert_eq!(pinned["revision"], revision);
    assert_eq!(pinned["freshness"], "stale");
    assert_eq!(results(&pinned), results(&indexed));
}

#[test]
fn php_base_clauses_exclude_trait_uses_even_with_a_same_named_class() {
    let repo = tempdir().expect("workspace");
    let source = "<?php\ninterface Worker {}\nclass Base {}\nclass Job extends Base implements Worker { use Library\\Helper; }\nclass Helper {}\n";
    fs::write(repo.path().join("job.php"), source).expect("PHP fixture");
    rhumbly(repo.path()).arg("index").assert().success();
    let pattern = r#"(job:symbol {name: "Job"})-[:extends|implements]->(base:symbol)"#;
    let report = report(repo.path(), pattern, &[]);
    let matches = results(&report);
    assert_eq!(matches.len(), 2, "{report}");
    for path in matches {
        let edge = &path["edges"][0];
        let name = path["nodes"][1]["name"].as_str().expect("base name");
        let start = edge["byte_range"]["start"].as_u64().expect("start") as usize;
        let end = edge["byte_range"]["end"].as_u64().expect("end") as usize;
        assert_eq!(&source[start..end], name);
        assert_eq!(
            edge["kind"],
            if name == "Base" {
                "extends"
            } else {
                "implements"
            }
        );
    }
}

#[test]
fn query_lists_docker_and_actions_infrastructure() -> Result<(), Box<dyn std::error::Error>> {
    let repo = tempdir()?;
    fs::write(
        repo.path().join("Dockerfile"),
        "FROM alpine:3.20\nEXPOSE 8080\n",
    )?;
    let workflows = repo.path().join(".github/workflows");
    fs::create_dir_all(&workflows)?;
    fs::write(
        workflows.join("ci.yml"),
        "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n",
    )?;
    rhumbly(repo.path()).arg("index").assert().success();
    let bytes = output(&mut query(
        repo.path(),
        "MATCH (i:infrastructure) RETURN i.name",
    ));
    let result: Value = serde_json::from_slice(&bytes)?;
    let rows = result["rows"].as_array();
    assert!(rows.is_some_and(|rows| rows.iter().any(|row| row["i.name"] == "alpine:3.20")));
    assert!(rows.is_some_and(|rows| rows.iter().any(|row| row["i.name"] == "build")));
    Ok(())
}
