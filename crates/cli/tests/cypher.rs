#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const FOLLOW_CALLERS: &str = "MATCH (leaf:symbol)<-[:calls*1..2]-(caller:symbol) \
    WHERE leaf.name = 'leaf' AND caller.language = 'rust' \
    RETURN caller.name AS caller ORDER BY caller DESC LIMIT 1";

fn rhumbly(repo: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command.arg("--repo").arg(repo);
    command
}

fn indexed_repo(files: &[(&str, &str)]) -> TempDir {
    let repo = tempdir().expect("create workspace");
    for (path, source) in files {
        let path = repo.path().join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create fixture directory");
        }
        fs::write(path, source).expect("write source fixture");
    }
    rhumbly(repo.path()).arg("index").assert().success();
    repo
}

fn rust_repo() -> TempDir {
    indexed_repo(&[(
        "lib.rs",
        "fn entry() { branch(); }\nfn branch() { leaf(); }\nfn leaf() {}\n",
    )])
}

fn query(repo: &Path, pattern: &str, format: &str) -> Vec<u8> {
    rhumbly(repo)
        .args(["query", "--match", pattern, "--format", format])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone()
}

fn report(repo: &Path, pattern: &str) -> Value {
    serde_json::from_slice(&query(repo, pattern, "json")).expect("query report")
}

#[test]
fn reverse_variable_length_paths_sort_before_applying_the_limit() {
    let repo = rust_repo();
    let limited = report(repo.path(), FOLLOW_CALLERS);
    assert_eq!(limited["columns"], json!(["caller"]));
    assert_eq!(limited["rows"], json!([{"caller": "entry"}]));
    assert_eq!(limited["results"], json!([]));

    let unbounded = FOLLOW_CALLERS
        .strip_suffix(" LIMIT 1")
        .expect("query ends with LIMIT");
    assert_eq!(
        report(repo.path(), unbounded)["rows"],
        json!([{"caller": "entry"}, {"caller": "branch"}])
    );
}

#[test]
fn counts_undirected_matches_across_all_indexed_languages() {
    let repo = indexed_repo(&[
        ("lib.rs", "fn entry() { leaf(); }\nfn leaf() {}"),
        (
            "main.go",
            "package main\nfunc entry() { leaf() }\nfunc leaf() {}",
        ),
        (
            "main.ts",
            "function entry() { leaf(); }\nfunction leaf() {}",
        ),
        (
            "main.js",
            "function entry() { leaf(); }\nfunction leaf() {}",
        ),
        (
            "main.py",
            "def entry():\n    leaf()\n\ndef leaf():\n    pass\n",
        ),
        (
            "main.php",
            "<?php function entry() { leaf(); } function leaf() {}",
        ),
        (
            "main.cs",
            "class Program { static void entry() { leaf(); } static void leaf() {} }",
        ),
    ]);
    let pattern = "MATCH (target:symbol)-[:calls]-(caller:symbol) \
        WHERE target.name = 'leaf' RETURN caller.language AS language, count(*) AS total \
        ORDER BY language";
    let actual = report(repo.path(), pattern);
    assert_eq!(actual["columns"], json!(["language", "total"]));
    assert_eq!(
        actual["rows"],
        json!([
            {"language": "csharp", "total": 1},
            {"language": "go", "total": 1},
            {"language": "javascript", "total": 1},
            {"language": "php", "total": 1},
            {"language": "python", "total": 1},
            {"language": "rust", "total": 1},
            {"language": "typescript", "total": 1}
        ])
    );
}

#[test]
fn projected_rows_agree_across_cli_formats_and_mcp() {
    let repo = rust_repo();
    let cli = query(repo.path(), FOLLOW_CALLERS, "json");
    let expected: Value = serde_json::from_slice(&cli).expect("CLI JSON report");

    let jsonl = query(repo.path(), FOLLOW_CALLERS, "jsonl");
    assert_eq!(jsonl.iter().filter(|&&byte| byte == b'\n').count(), 1);
    let jsonl: Value = serde_json::from_slice(&jsonl).expect("single JSONL report");
    assert_eq!(jsonl, expected);

    let compact = query(repo.path(), FOLLOW_CALLERS, "compact");
    let compact = std::str::from_utf8(&compact).expect("compact UTF-8");
    assert!(compact.lines().any(|line| line == "caller"));
    assert!(compact.lines().any(|line| line == "entry"));

    let request = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "query", "arguments": {"match": FOLLOW_CALLERS}}
    });
    let response = rhumbly(repo.path())
        .arg("mcp")
        .write_stdin(format!("{request}\n"))
        .assert()
        .success();
    let response: Value =
        serde_json::from_slice(&response.get_output().stdout).expect("MCP response");
    let result = &response["result"];
    assert_eq!(result["isError"], false, "{response}");
    let mcp_text = result["content"][0]["text"].as_str().expect("MCP JSON");
    assert_eq!(mcp_text.trim_end().lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(mcp_text).expect("parse MCP JSON"),
        expected
    );
}

#[test]
fn legacy_patterns_keep_path_results_in_json() {
    let repo = rust_repo();
    let legacy = report(repo.path(), "(a:symbol)-[:calls]->(b:symbol)");
    assert_eq!(legacy["schema"], "rhumbly.query.v1");
    assert_eq!(legacy["results"].as_array().expect("legacy paths").len(), 2);
    assert!(legacy.get("columns").is_none());
    assert!(legacy.get("rows").is_none());
}

#[test]
fn reverse_base_paths_keep_the_original_edge_evidence() {
    let source = "class Base {}\nclass Worker : Base {}";
    let repo = indexed_repo(&[("Types.cs", source)]);
    let actual = report(
        repo.path(),
        "MATCH (base:symbol {name: 'Base'})<-[:extends]-(child:symbol)",
    );
    let paths = actual["results"].as_array().expect("reverse base paths");
    assert_eq!(paths.len(), 1);
    let path = &paths[0];
    assert_eq!(path["nodes"][0]["name"], "Base");
    assert_eq!(path["nodes"][1]["name"], "Worker");
    let edge = &path["edges"][0];
    assert_eq!(edge["kind"], "extends");
    assert_eq!(edge["path"], "Types.cs");
    assert_eq!(edge["provenance"]["certainty"], "candidate");
    assert_eq!(edge["provenance"]["revision"], actual["revision"]);
    assert_eq!(
        edge["provenance"]["file_hash"],
        path["nodes"][1]["provenance"]["file_hash"]
    );
    let forward = report(
        repo.path(),
        "(child:symbol)-[:extends]->(base:symbol {name: \"Base\"})",
    );
    let mut expected = forward["results"][0]["edges"][0].clone();
    expected["reversed"] = json!(true);
    assert_eq!(edge, &expected);
}

#[test]
fn variable_segments_skip_cycles_and_preserve_each_hops_evidence() {
    let repo = indexed_repo(&[(
        "lib.rs",
        "fn first() { second(); }\nfn second() { first(); third(); }\nfn third() {}",
    )]);
    let query = "MATCH (a:symbol {name:'first'})-[r:calls*2]->(b:symbol)                  WHERE r.certainty >= 'candidate' RETURN b.name AS target, r.kind AS kinds, r AS edges";
    let actual = report(repo.path(), query);
    let rows = actual["rows"].as_array().expect("projected rows");
    assert_eq!(rows.len(), 1, "{actual}");
    assert_eq!(rows[0]["target"], "third");
    assert_eq!(rows[0]["kinds"], json!(["calls", "calls"]));
    let evidence = rows[0]["edges"].as_array().expect("a list of edges");
    assert_eq!(evidence.len(), 2);
    for edge in evidence {
        assert_eq!(edge["path"], "lib.rs");
        assert!(edge["provenance"]["file_hash"].is_string());
        assert!(edge["byte_range"]["start"].is_u64());
    }
}

#[test]
fn orders_raw_matches_and_applies_the_smaller_cli_limit() {
    let repo = rust_repo();
    let pattern = "MATCH (a)-[:calls]->(b) ORDER BY a.name DESC LIMIT 2";
    let command = rhumbly(repo.path())
        .args([
            "query", "--match", pattern, "--limit", "1", "--format", "json",
        ])
        .assert()
        .success();
    let actual: Value = serde_json::from_slice(&command.get_output().stdout).expect("query result");
    assert_eq!(actual["results"].as_array().expect("raw matches").len(), 1);
    assert_eq!(actual["results"][0]["nodes"][0]["name"], "entry");
    assert!(actual.get("rows").is_none());
    assert!(actual["results"][0]["edges"][0].get("reversed").is_none());
}

#[test]
fn global_count_has_a_zero_row_when_no_paths_match() {
    let repo = rust_repo();
    let actual = report(
        repo.path(),
        "MATCH (a)-[:calls]->(b) WHERE a.name = 'absent' RETURN COUNT(*) AS paths",
    );
    assert_eq!(actual["rows"], json!([{"paths": 0}]));
    let empty = report(repo.path(), "MATCH (a) RETURN a LIMIT 0");
    assert_eq!(empty["rows"], json!([]));
}

#[test]
fn regex_where_filters_and_rejects_invalid_regex() {
    let repo = rust_repo();
    let matched = report(
        repo.path(),
        "MATCH (a:symbol) WHERE a.name =~ '^(entry|leaf)$' RETURN a.name AS name ORDER BY name",
    );
    assert_eq!(
        matched["rows"],
        json!([{"name": "entry"}, {"name": "leaf"}])
    );

    rhumbly(repo.path())
        .args([
            "query",
            "--match",
            "MATCH (a:symbol) WHERE a.name =~ '[unclosed' RETURN a.name",
        ])
        .assert()
        .code(1);
}

#[test]
fn multi_match_optional_match_with_and_collect() {
    let repo = indexed_repo(&[(
        "lib.rs",
        "fn entry() { branch(); }\nfn branch() { leaf(); }\nfn leaf() {}\nfn isolated() {}\n",
    )]);

    // Multi-MATCH (comma-separated and chained MATCH clauses) joining on shared variable `b`.
    let comma = report(
        repo.path(),
        "MATCH (a:symbol)-[:calls]->(b:symbol), (b)-[:calls]->(c:symbol) RETURN a.name AS src, b.name AS mid, c.name AS dst",
    );
    assert_eq!(
        comma["rows"],
        json!([{"src": "entry", "mid": "branch", "dst": "leaf"}])
    );

    let chained = report(
        repo.path(),
        "MATCH (a:symbol)-[:calls]->(b:symbol) MATCH (b)-[:calls]->(c:symbol) RETURN a.name AS src, c.name AS dst",
    );
    assert_eq!(chained["rows"], json!([{"src": "entry", "dst": "leaf"}]));

    // OPTIONAL MATCH: preserves rows with null when no outgoing call exists.
    let optional = report(
        repo.path(),
        "MATCH (a:symbol) OPTIONAL MATCH (a)-[:calls]->(b:symbol) RETURN a.name AS caller, b.name AS callee ORDER BY caller, callee",
    );
    assert_eq!(
        optional["rows"],
        json!([
            {"caller": "branch", "callee": "leaf"},
            {"caller": "entry", "callee": "branch"},
            {"caller": "isolated", "callee": null},
            {"caller": "leaf", "callee": null},
        ])
    );

    // WITH + COLLECT + WHERE on aggregate + subsequent MATCH.
    let with_collect = report(
        repo.path(),
        "MATCH (a:symbol) OPTIONAL MATCH (a)-[:calls]->(b:symbol) WITH a, COUNT(b) AS deg, COLLECT(b.name) AS callees WHERE deg > 0 RETURN a.name AS fn_name, deg, callees ORDER BY fn_name",
    );
    assert_eq!(
        with_collect["rows"],
        json!([
            {"fn_name": "branch", "deg": 1, "callees": ["leaf"]},
            {"fn_name": "entry", "deg": 1, "callees": ["branch"]},
        ])
    );

    let with_then_match = report(
        repo.path(),
        "MATCH (a:symbol)-[:calls]->(b:symbol) WITH a, COUNT(b) AS deg WHERE a.name = 'entry' MATCH (a)-[:calls]->(c:symbol) RETURN a.name AS name, deg, c.name AS target",
    );
    assert_eq!(
        with_then_match["rows"],
        json!([{"name": "entry", "deg": 1, "target": "branch"}])
    );
}

#[test]
fn non_symbol_labels_and_edges_query_files_packages_routes_and_tests() {
    let repo = indexed_repo(&[
        (
            "Cargo.toml",
            "[package]\nname = \"demo_pkg\"\nversion = \"0.1.0\"\n[dependencies]\nserde = \"1.0\"\n",
        ),
        (
            "lib.rs",
            "pub fn target() {}\n#[test]\nfn test_target() { target(); }\n",
        ),
        (
            "Api.cs",
            "class Api { [HttpGet(\"/health\")] public void Health() {} }\n",
        ),
    ]);

    let files = report(
        repo.path(),
        "MATCH (f:file)-[:defines]->(s:symbol) WHERE f.name = 'lib.rs' RETURN s.name AS sym ORDER BY sym",
    );
    assert_eq!(
        files["rows"],
        json!([{"sym": "target"}, {"sym": "test_target"}])
    );

    let pkgs = report(
        repo.path(),
        "MATCH (p:package)-[:depends_on]->(d:package) RETURN p.name AS pkg, d.name AS dep",
    );
    assert_eq!(pkgs["rows"], json!([{"pkg": "demo_pkg", "dep": "serde"}]));

    let routes = report(
        repo.path(),
        "MATCH (s:symbol)-[:exposes_route]->(r:route) RETURN s.name AS handler, r.name AS route",
    );
    assert_eq!(
        routes["rows"],
        json!([{"handler": "Health", "route": "/health"}])
    );

    let tests = report(
        repo.path(),
        "MATCH (t:symbol)-[:tests]->(s:symbol) RETURN t.name AS test_fn, s.name AS tested",
    );
    assert_eq!(
        tests["rows"],
        json!([{"test_fn": "test_target", "tested": "target"}])
    );
}

#[test]
fn graph_schema_describes_the_active_graph_and_supported_queries() {
    let repo = rust_repo();
    let result = rhumbly(repo.path())
        .args(["graph", "--mode", "schema", "--format", "json"])
        .assert()
        .success();
    let schema: Value = serde_json::from_slice(&result.get_output().stdout).expect("graph schema");
    assert_eq!(schema["node_kinds"]["file"], 1);
    assert_eq!(schema["node_kinds"]["symbol"], 3);
    assert_eq!(schema["edge_kinds"]["calls"], 2);
    assert!(
        schema["labels"]
            .as_array()
            .expect("labels")
            .contains(&json!("file"))
    );
    assert!(
        schema["relationship_types"]
            .as_array()
            .expect("relationships")
            .contains(&json!("calls"))
    );
}

#[test]
fn file_import_edges_point_to_the_resolved_local_module() {
    let repo = indexed_repo(&[
        ("main.ts", "import { run } from './helper';\nrun();"),
        ("helper.ts", "export function run() {}"),
        ("unrelated.ts", "export function run() {}"),
    ]);
    let matched = report(
        repo.path(),
        "MATCH (a:file)-[:imports]->(b) RETURN a.path AS source, b.path AS target",
    );
    assert_eq!(
        matched["rows"],
        json!([{"source": "main.ts", "target": "helper.ts"}])
    );
}

#[test]
fn import_edges_never_guess_a_target_by_name() {
    let repo = indexed_repo(&[
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        ),
        ("src/lib.rs", "pub mod helper;"),
        ("src/helper.rs", "pub fn run() {}"),
        ("src/bin/tool.rs", "use crate::helper;\nfn main() {}"),
        ("web/page.php", "<?php require 'config.php';"),
        ("config.php", "<?php $x = 1;"),
        ("app/main.ts", "import { gone } from './missing';"),
    ]);
    let matched = report(
        repo.path(),
        "MATCH (a:file)-[:imports]->(b) RETURN a.path AS source, b.name AS target ORDER BY source",
    );
    assert_eq!(
        matched["rows"],
        json!([{"source": "src/lib.rs", "target": "helper.rs"}]),
        "{matched}"
    );
}

#[test]
fn application_edges_expose_di_and_middleware_with_file_evidence() {
    let repo = indexed_repo(&[(
        "Startup.cs",
        "class Startup {
            void Configure(IApplicationBuilder app) { app.UseRouting(); }
            void ConfigureServices(IServiceCollection services) {
                services.AddScoped<IStore, Store>();
            }
        }",
    )]);
    let matched = report(
        repo.path(),
        "MATCH (file:file)-[:defines]->(service:service)
        RETURN file.path AS source, service.category AS category, service.name AS name
        ORDER BY category",
    );
    assert_eq!(
        matched["rows"],
        json!([
            {"source": "Startup.cs", "category": "di_registration", "name": "IStore"},
            {"source": "Startup.cs", "category": "middleware", "name": "UseRouting"}
        ])
    );
}
