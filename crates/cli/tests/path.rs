#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{fs, path::Path};

use assert_cmd::Command;
use predicates::prelude::*;
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

const SOURCE: &str = "
fn entry() { detour(); relay(); }
fn detour() { extra(); }
fn extra() { leaf(); }
fn relay() { entry(); leaf(); }
fn leaf() {}
";

fn rhumbly(repo: &Path) -> Command {
    let mut process = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    process.arg("--repo").arg(repo);
    process
}

fn indexed_repo() -> TempDir {
    let repo = tempdir().expect("create workspace");
    fs::write(repo.path().join("lib.rs"), SOURCE).expect("write fixture");
    rhumbly(repo.path()).arg("index").assert().success();
    repo
}

fn path(repo: &Path, args: &[&str]) -> Value {
    let result = rhumbly(repo)
        .args(["--format", "json", "path"])
        .args(args)
        .assert()
        .success();
    serde_json::from_slice(&result.get_output().stdout).expect("parse path report")
}

#[test]
fn path_returns_the_shortest_directed_chain_with_call_evidence() {
    let repo = indexed_repo();
    let result = path(repo.path(), &["entry", "leaf", "--limit", "1"]);
    assert_eq!(result["schema"], "rhumbly.path.v1");
    assert_eq!(result["results"][0]["start"]["name"], "entry");
    let steps = result["results"][0]["steps"]
        .as_array()
        .expect("ordered steps");
    assert_eq!(steps.len(), 2);
    for (step, name) in steps.iter().zip(["relay", "leaf"]) {
        assert_eq!(step["target"]["name"], name);
        assert_eq!(step["certainty"], "inferred");
        let site = &step["site"];
        assert_eq!(site["provenance"]["certainty"], "explicit");
        assert_eq!(site["path"], "lib.rs");
        let range = &site["byte_range"];
        let start = usize::try_from(range["start"].as_u64().expect("start")).expect("offset");
        let end = usize::try_from(range["end"].as_u64().expect("end")).expect("offset");
        assert_eq!(&SOURCE[start..end], format!("{name}()"));
    }
}

#[test]
fn path_obeys_the_depth_bound_and_edge_direction() {
    let repo = indexed_repo();
    for args in [
        &["entry", "leaf", "--max-depth", "1"][..],
        &["leaf", "entry"],
    ] {
        let result = path(repo.path(), args);
        assert_eq!(result["results"], json!([]));
        assert_eq!(result["truncation"]["truncated"], false);
    }
    assert_eq!(
        path(repo.path(), &["leaf", "leaf"])["results"][0]["steps"],
        json!([])
    );
}

#[test]
fn path_omits_the_entire_chain_when_it_exceeds_the_byte_budget() {
    let repo = indexed_repo();
    let result = path(repo.path(), &["entry", "leaf", "--budget", "2500"]);
    assert_eq!(result["results"], json!([]));
    assert_eq!(result["truncation"]["reason"], "budget");
}

#[test]
fn path_follows_ten_calls_when_requested() {
    let repo = tempdir().expect("create workspace");
    let mut source = String::new();
    for index in 0..10 {
        use std::fmt::Write;
        writeln!(source, "fn node{index}() {{ node{}(); }}", index + 1).expect("write call");
    }
    source.push_str("fn node10() {}");
    fs::write(repo.path().join("lib.rs"), source).expect("write fixture");
    rhumbly(repo.path()).arg("index").assert().success();

    let result = path(
        repo.path(),
        &["node0", "node10", "--max-depth", "10", "--budget", "65536"],
    );
    let steps = result["results"][0]["steps"]
        .as_array()
        .expect("path steps");
    assert_eq!(steps.len(), 10);
    assert_eq!(steps[9]["target"]["name"], "node10");
}

#[test]
fn path_rejects_depth_outside_the_supported_range() {
    let repo = indexed_repo();
    for depth in ["0", "11"] {
        rhumbly(repo.path())
            .args(["path", "entry", "leaf", "--max-depth", depth])
            .assert()
            .failure()
            .stderr(predicate::str::contains("--max-depth"));
    }
}

#[test]
fn mcp_path_matches_the_cli_for_two_positionals_and_a_depth() {
    let repo = indexed_repo();
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "path",
            "arguments": {"from": "entry", "to": "leaf", "max_depth": 2}
        }
    });
    let response = rhumbly(repo.path())
        .arg("mcp")
        .write_stdin(format!("{request}\n"))
        .assert()
        .success();
    let reply: Value =
        serde_json::from_slice(&response.get_output().stdout).expect("JSON-RPC response");
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    let result: Value = serde_json::from_str(
        reply["result"]["content"][0]["text"]
            .as_str()
            .expect("text content"),
    )
    .expect("path report");
    // MCP returns single-line JSON, so its budget is charged like `--format jsonl`.
    let cli = rhumbly(repo.path())
        .args(["--format", "jsonl", "path", "entry", "leaf"])
        .args(["--max-depth", "2"])
        .assert()
        .success();
    let cli: Value = serde_json::from_slice(&cli.get_output().stdout).expect("path report");
    assert_eq!(result, cli);
}

const AMBIGUOUS: &str = "
struct Orders;
impl Orders { fn save(&self) { store(); } }
struct Drafts;
impl Drafts { fn save(&self) {} }
struct Labels;
impl Labels { fn save(&self) {} }
fn store() {}
fn lonely() {}
";

fn ambiguous_repo() -> TempDir {
    let repo = tempdir().expect("create workspace");
    fs::write(repo.path().join("lib.rs"), AMBIGUOUS).expect("write fixture");
    rhumbly(repo.path()).arg("index").assert().success();
    repo
}

#[test]
fn path_names_every_definition_of_an_ambiguous_endpoint_and_the_one_it_used() {
    let repo = ambiguous_repo();
    let result = path(repo.path(), &["save", "store"]);
    let endpoints = result["endpoints"].as_array().expect("endpoints");
    assert_eq!(endpoints.len(), 1, "store has one definition");
    let from = &endpoints[0];
    assert_eq!(from["role"], "from");
    assert_eq!(from["name"], "save");
    assert_eq!(from["matched"], json!({"count": 3, "at_least": false}));
    let names: Vec<_> = from["definitions"]
        .as_array()
        .expect("definitions")
        .iter()
        .map(|hit| (hit["qualified_name"].as_str(), hit["used"].as_bool()))
        .collect();
    assert_eq!(
        names,
        [
            (Some("Orders.save"), Some(true)),
            (Some("Drafts.save"), Some(false)),
            (Some("Labels.save"), Some(false)),
        ]
    );

    let compact = rhumbly(repo.path())
        .args(["path", "save", "store"])
        .assert()
        .success();
    let text = String::from_utf8(compact.get_output().stdout.clone()).expect("utf-8 output");
    let first = text.lines().next().expect("first line");
    assert!(
        first.starts_with("`save` matches 3 definitions; used lib.rs:3:18 Orders.save"),
        "{text}"
    );
    assert!(first.contains("Drafts.save") && first.contains("Labels.save"));
    assert!(first.ends_with("use a qualified name to choose"), "{text}");
    assert_eq!(result["notices"][0], first);
}

#[test]
fn path_reports_ambiguity_when_no_definition_leads_to_a_path() {
    let repo = ambiguous_repo();
    let result = path(repo.path(), &["lonely", "save"]);
    assert_eq!(result["results"], json!([]));
    assert_eq!(result["endpoints"][0]["role"], "to");
    let notice = result["notices"][0].as_str().expect("notice");
    assert!(
        notice.starts_with("`save` matches 3 definitions; none is on a path"),
        "{notice}"
    );
}

#[test]
fn path_with_qualified_or_unique_names_reports_no_ambiguity() {
    let repo = ambiguous_repo();
    let result = path(repo.path(), &["Orders.save", "store"]);
    assert_eq!(result["results"].as_array().map(Vec::len), Some(1));
    assert!(result.get("endpoints").is_none());
    assert!(result.get("notices").is_none());
}

#[test]
fn a_path_dropped_by_the_budget_is_not_reported_as_absent() {
    let repo = ambiguous_repo();
    let result = path(repo.path(), &["save", "store", "--budget", "1000"]);
    assert_eq!(result["results"], json!([]));
    assert_eq!(result["truncation"]["reason"], "budget");
    let notices = result["notices"].to_string();
    assert!(!notices.contains("none is on a path"), "{notices}");
    assert!(notices.contains("does not fit the budget"), "{notices}");
}
