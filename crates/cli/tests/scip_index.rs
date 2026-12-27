#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use predicates::prelude::*;
use serde_json::Value;
use std::fs;
use tempfile::tempdir;

#[path = "scip_index/fixture.rs"]
mod fixture;
#[path = "scip_index/impact.rs"]
mod impact;

use fixture::*;

#[test]
fn index_scip_cli_wires_refs_callers_callees_and_stale_fallback() {
    let dir = tempdir().expect("tempdir");
    let repo = dir.path();
    let src = "fn target_fn() {}\n\
               fn other_fn() {}\n\
               fn caller_fn() {\n\
                   other_fn();\n\
                   target_fn();\n\
               }\n";
    let src_path = repo.join("lib.rs");
    fs::write(&src_path, src).expect("write source");

    // Without --scip, JSON output must not contain `scip`.
    let plain = json(repo, &["index", "--format", "json"]);
    assert!(plain.get("scip").is_none());

    let target_sym = "rust-analyzer cargo pkg 1.0 target_fn().";
    let caller_sym = "rust-analyzer cargo pkg 1.0 caller_fn().";
    let target_col = u32::try_from(
        src.lines()
            .next()
            .expect("l0")
            .find("target_fn")
            .expect("target"),
    )
    .expect("u32");
    let caller_col = u32::try_from(
        src.lines()
            .nth(2)
            .expect("l2")
            .find("caller_fn")
            .expect("caller"),
    )
    .expect("u32");
    let call_col = u32::try_from(
        src.lines()
            .nth(4)
            .expect("l4")
            .find("target_fn")
            .expect("call"),
    )
    .expect("u32");

    let doc = scip_doc(
        "lib.rs",
        &[
            occ(
                &[0, target_col, target_col + 9],
                Some(&[0, 0, 17]),
                target_sym,
                1,
            ),
            occ(
                &[2, caller_col, caller_col + 9],
                Some(&[2, 0, 5, 1]),
                caller_sym,
                1,
            ),
            occ(&[4, call_col, call_col + 9], None, target_sym, 0),
        ],
    );
    let scip_file = repo.join("rust.scip");
    fs::write(&scip_file, scip_payload(&[doc])).expect("write scip");

    #[cfg(unix)]
    {
        let link = repo.join("link.scip");
        std::os::unix::fs::symlink(&scip_file, &link).expect("symlink");
        rhumbly(repo, &["index", "--scip", link.to_str().expect("utf8")])
            .assert()
            .failure()
            .stdout(predicate::str::is_empty());
        fs::remove_file(link).expect("remove symlink");
    }

    let with_scip = json(
        repo,
        &[
            "index",
            "--scip",
            scip_file.to_str().expect("utf8"),
            "--format",
            "json",
        ],
    );
    assert_eq!(
        with_scip["scip"]["extractor"],
        "rhumbly.scip.rust-analyzer/1"
    );
    assert_eq!(with_scip["scip"]["documents_processed"], 1);
    assert_eq!(with_scip["scip"]["edges_imported"], 1);

    // Compact output includes scip counts.
    rhumbly(
        repo,
        &["index", "--scip", scip_file.to_str().expect("utf8")],
    )
    .assert()
    .success()
    .stdout(predicate::str::contains(
        "scip rhumbly.scip.rust-analyzer/1",
    ));

    // refs
    let refs_json = json(repo, &["refs", "target_fn", "--format", "json"]);
    let refs = refs_json["results"].as_array().expect("refs array");
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0]["provenance"]["certainty"], "verified_static");
    assert_eq!(
        refs[0]["provenance"]["extractor"],
        "rhumbly.scip.rust-analyzer/1"
    );

    // callers
    let callers_json = json(repo, &["callers", "target_fn", "--format", "json"]);
    let groups = callers_json["results"].as_array().expect("groups");
    assert_eq!(groups.len(), 1);
    let links = groups[0]["links"].as_array().expect("links");
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["certainty"], "verified_static");
    assert_eq!(links[0]["resolver"], "rhumbly.scip.rust-analyzer/1");

    let compact = rhumbly(repo, &["callees", "caller_fn"]).assert().success();
    let compact = String::from_utf8_lossy(&compact.get_output().stdout).into_owned();
    assert!(compact.contains("verified_static"), "{compact}");
    assert!(compact.contains("  target_fn:"), "{compact}");
    assert!(!compact.contains("name only, not links"), "{compact}");

    // callees: verified_static target_fn comes before candidate other_fn.
    let callees_json = json(repo, &["callees", "caller_fn", "--format", "json"]);
    let callees = callees_json["results"].as_array().expect("callees");
    assert_eq!(callees.len(), 2);
    assert_eq!(callees[0]["site"]["name"], "target_fn");
    assert_eq!(callees[0]["certainty"], "verified_static");
    assert_eq!(callees[0]["targets"][0]["certainty"], "verified_static");
    assert_eq!(
        callees[0]["targets"][0]["resolver"],
        "rhumbly.scip.rust-analyzer/1"
    );
    assert_eq!(callees[1]["site"]["name"], "other_fn");
    assert_eq!(callees[1]["certainty"], "candidate");

    // Edit source + re-index without --scip: drops stale SCIP edge & falls back to the syntactic link.
    fs::write(&src_path, format!("{src}// edited\n")).expect("edit source");
    rhumbly(repo, &["index"]).assert().success();

    let refs_stale = json(repo, &["refs", "target_fn", "--format", "json"]);
    assert_eq!(refs_stale["snapshot"]["freshness"], "fresh");
    assert_eq!(
        refs_stale["results"][0]["provenance"]["certainty"],
        "explicit"
    );

    let callers_stale = json(repo, &["callers", "target_fn", "--format", "json"]);
    let link = &callers_stale["results"][0]["links"][0];
    assert_eq!(link["certainty"], "inferred");
    assert_eq!(link["resolution"], "same_file");
}

#[test]
fn plain_reindex_keeps_only_continuously_unchanged_scip_edges() {
    let dir = tempdir().expect("tempdir");
    let repo = dir.path();
    let target = "fn target() {}\n";
    let caller = "fn caller() { crate::target::target(); helper(); }\nfn helper() {}\n";
    fs::write(repo.join("target.rs"), target).expect("target");
    fs::write(repo.join("target_copy.rs"), target).expect("identical-content alias");
    fs::write(repo.join("caller.rs"), caller).expect("caller");
    let target_symbol = "rust-analyzer cargo pkg 1.0 target().";
    let helper_symbol = "rust-analyzer cargo pkg 1.0 helper().";
    let target_col = caller.find("target();").expect("target call") as u32;
    let helper_col = caller.find("helper();").expect("helper call") as u32;
    let payload = scip_payload(&[
        scip_doc("target.rs", &[occ(&[0, 3, 9], None, target_symbol, 1)]),
        scip_doc(
            "caller.rs",
            &[
                occ(&[0, target_col, target_col + 6], None, target_symbol, 0),
                occ(&[0, helper_col, helper_col + 6], None, helper_symbol, 0),
                occ(&[1, 3, 9], None, helper_symbol, 1),
            ],
        ),
    ]);
    let scip = dir.path().join("semantic.scip");
    fs::write(&scip, payload).expect("SCIP");
    rhumbly(repo, &["index", "--scip", scip.to_str().expect("path")])
        .assert()
        .success();

    let verified = || {
        let report = json(repo, &["callees", "caller", "--format", "json"]);
        assert_eq!(report["snapshot"]["freshness"], "fresh");
        report["results"]
            .as_array()
            .expect("results")
            .iter()
            .filter(|site| site["certainty"] == "verified_static")
            .map(|site| site["site"]["name"].as_str().expect("name").to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(verified(), ["target", "helper"]);
    rhumbly(repo, &["index"]).assert().success();
    assert_eq!(verified(), ["target", "helper"]);

    fs::write(repo.join("target.rs"), format!("{target}// changed\n")).expect("edit target");
    rhumbly(repo, &["index"]).assert().success();
    assert_eq!(verified(), ["helper"]);

    fs::write(repo.join("target.rs"), target).expect("restore target bytes");
    rhumbly(repo, &["index"]).assert().success();
    assert_eq!(verified(), ["helper"]);
}

#[test]
fn mcp_index_ingests_a_supplied_scip_document() {
    let repo = tempdir().expect("create workspace");
    let scip = write_rust_call_fixture(repo.path());
    let scip_file = repo.path().join("rust.scip");
    fs::write(&scip_file, scip).expect("write scip");
    let request = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {"name": "index", "arguments": {"scip": "rust.scip"}}
    });
    let output = rhumbly(repo.path(), &["mcp"])
        .write_stdin(format!("{request}\n"))
        .assert()
        .success();
    let response: Value =
        serde_json::from_slice(&output.get_output().stdout).expect("MCP response");
    assert_eq!(response["result"]["isError"], false, "{response}");
    let report: Value = serde_json::from_str(
        response["result"]["content"][0]["text"]
            .as_str()
            .expect("text"),
    )
    .expect("index report");
    assert_eq!(report["scip"]["extractor"], "rhumbly.scip.rust-analyzer/1");
    assert_eq!(report["scip"]["documents_processed"], 1);
    assert_eq!(report["scip"]["edges_imported"], 1);
}
