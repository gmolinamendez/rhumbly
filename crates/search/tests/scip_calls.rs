#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_core::{Certainty, Freshness};
use rhumbly_index::{WalkLimits, import_scip, index};
use rhumbly_search::{
    BudgetFormat, DEFAULT_BUDGET_BYTES, DEFAULT_LIMIT, DEFAULT_TIMEOUT,
    calls::{CallLimits, CallQuery, CallRequest, CallResults, find_calls},
    query::{Pattern, QueryRequest, query},
};
use std::{fs, path::Path};
use tempfile::tempdir;

fn bytes_field(tag: u8, value: &[u8], out: &mut Vec<u8>) {
    out.push((tag << 3) | 2);
    write_varint(value.len() as u64, out);
    out.extend_from_slice(value);
}

fn int_field(tag: u8, value: u64, out: &mut Vec<u8>) {
    out.push(tag << 3);
    write_varint(value, out);
}

fn write_varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 128 {
        out.push(u8::try_from(value & 127).expect("7 bits") | 128);
        value >>= 7;
    }
    out.push(u8::try_from(value).expect("7 bits"));
}

fn occ(range: &[u32], enclosing: Option<&[u32]>, symbol: &str, roles: u64) -> Vec<u8> {
    let mut out = Vec::new();
    for &v in range {
        int_field(1, u64::from(v), &mut out);
    }
    bytes_field(2, symbol.as_bytes(), &mut out);
    if roles != 0 {
        int_field(3, roles, &mut out);
    }
    if let Some(enc) = enclosing {
        for &v in enc {
            int_field(7, u64::from(v), &mut out);
        }
    }
    out
}

fn build_scip(src: &str) -> Vec<u8> {
    let target_line = 0u32;
    let target_col = u32::try_from(
        src.lines()
            .next()
            .expect("line 0")
            .find("target_fn")
            .expect("target_fn"),
    )
    .expect("u32");
    let caller_line = 2u32;
    let caller_col = u32::try_from(
        src.lines()
            .nth(2)
            .expect("line 2")
            .find("caller_fn")
            .expect("caller_fn"),
    )
    .expect("u32");
    let call_line = 3u32;
    let call_col = u32::try_from(
        src.lines()
            .nth(3)
            .expect("line 3")
            .find("target_fn")
            .expect("target_fn"),
    )
    .expect("u32");

    let target_sym = "rust-analyzer cargo pkg 1.0 target_fn().";
    let caller_sym = "rust-analyzer cargo pkg 1.0 caller_fn().";
    let occs = [
        occ(
            &[target_line, target_col, target_col + 9],
            Some(&[
                0,
                0,
                u32::try_from(src.lines().next().expect("line 0").len()).expect("u32"),
            ]),
            target_sym,
            1,
        ),
        occ(
            &[caller_line, caller_col, caller_col + 9],
            Some(&[2, 0, 5, 1]),
            caller_sym,
            1,
        ),
        occ(&[call_line, call_col, call_col + 9], None, target_sym, 0),
    ];

    let mut doc = Vec::new();
    bytes_field(1, b"lib.rs", &mut doc);
    for o in occs {
        bytes_field(2, &o, &mut doc);
    }
    bytes_field(4, b"rust", &mut doc);
    int_field(6, 1, &mut doc);

    let mut tool = Vec::new();
    bytes_field(1, b"rust-analyzer", &mut tool);
    bytes_field(2, b"1.100", &mut tool);
    let mut meta = Vec::new();
    bytes_field(2, &tool, &mut meta);
    int_field(4, 1, &mut meta);

    let mut out = Vec::new();
    bytes_field(1, &meta, &mut out);
    bytes_field(2, &doc, &mut out);
    out
}

fn call_request(query: &str, operation: CallQuery) -> CallRequest {
    CallRequest {
        query: query.to_owned(),
        operation,
        language: None,
        ignore_case: false,
        limit: DEFAULT_LIMIT,
        budget_bytes: DEFAULT_BUDGET_BYTES,
        format: BudgetFormat::Json,
        all_candidates: true,
        snippet: false,
        strict: false,
        timeout: DEFAULT_TIMEOUT,
        limits: CallLimits::default(),
    }
}

fn query_calls(
    root: &Path,
    query: &str,
    operation: CallQuery,
) -> rhumbly_search::calls::CallReport {
    find_calls(root, &call_request(query, operation)).expect("find_calls")
}

#[test]
fn simple_cypher_returns_verified_scip_call() -> Result<(), Box<dyn std::error::Error>> {
    assert_single_verified_call(
        "fn target_fn() {}\nfn other_fn() {}\nfn caller_fn() {\n    target_fn();\n}\n",
    )
}

#[test]
fn cypher_deduplicates_verified_self_method_call() -> Result<(), Box<dyn std::error::Error>> {
    assert_single_verified_call(
        "impl Service { fn target_fn(&self) {}\n\nfn caller_fn(&self) {\n    self.target_fn();\n}\n}\n",
    )
}

fn assert_single_verified_call(source: &str) -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempdir()?;
    fs::write(dir.path().join("lib.rs"), source)?;
    index(dir.path(), &WalkLimits::default())?;
    let scip = dir.path().join("rust.scip");
    fs::write(&scip, build_scip(source))?;
    import_scip(dir.path(), &scip)?;

    let pattern = Pattern::parse(
        "MATCH (a:symbol)-[r:calls]->(b:symbol) RETURN a.name, b.name, r.certainty",
    )?;
    let report = query(
        dir.path(),
        &QueryRequest {
            pattern,
            revision: None,
            limit: DEFAULT_LIMIT,
            budget_bytes: DEFAULT_BUDGET_BYTES,
            timeout: DEFAULT_TIMEOUT,
            strict: false,
        },
    )?;
    assert_eq!(
        serde_json::to_value(report.rows)?,
        serde_json::json!([{"a.name": "caller_fn", "b.name": "target_fn", "r.certainty": "verified_static"}])
    );
    Ok(())
}

#[test]
fn verified_scip_edges_upgrade_deduplicate_and_drop_when_stale() {
    let dir = tempdir().expect("tempdir");
    let src = "fn target_fn() {}\n\
               fn other_fn() {}\n\
               fn caller_fn() {\n\
                   other_fn();\n\
                   target_fn();\n\
               }\n";
    let file_path = dir.path().join("lib.rs");
    fs::write(&file_path, src).expect("write source");
    index(dir.path(), &WalkLimits::default()).expect("index");

    let scip_path = dir.path().join("rust.scip");
    // In `src`, `target_fn();` is on line 4 (0-indexed); adjust build_scip to match line 4!
    let mut adjusted = src.replace(
        "other_fn();\n                   target_fn();",
        "target_fn();\n                   other_fn();",
    );
    if adjusted == src {
        adjusted = "fn target_fn() {}\n\
                    fn other_fn() {}\n\
                    fn caller_fn() {\n\
                        target_fn();\n\
                        other_fn();\n\
                    }\n"
        .to_owned();
    }
    fs::write(&file_path, &adjusted).expect("write source");
    index(dir.path(), &WalkLimits::default()).expect("index");
    fs::write(&scip_path, build_scip(&adjusted)).expect("write scip");
    import_scip(dir.path(), &scip_path).expect("import scip");

    // 1. refs: deduplicated and upgraded to VerifiedStatic.
    let refs_report = query_calls(dir.path(), "target_fn", CallQuery::Refs { qualifier: None });
    let sites = match refs_report.results {
        CallResults::Refs(sites) => Some(sites),
        _ => None,
    }
    .expect("expected refs");
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0].provenance.certainty, Certainty::VerifiedStatic);
    assert_eq!(
        sites[0].provenance.extractor,
        "rhumbly.scip.rust-analyzer/1"
    );

    // 2. callers: deduplicated and upgraded to VerifiedStatic.
    let callers_report = query_calls(dir.path(), "target_fn", CallQuery::Callers { depth: 1 });
    let groups = match callers_report.results {
        CallResults::Callers(groups) => Some(groups),
        _ => None,
    }
    .expect("expected callers");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].links.len(), 1);
    let link = &groups[0].links[0];
    assert_eq!(link.target.certainty, Certainty::VerifiedStatic);
    assert_eq!(link.target.resolver, "rhumbly.scip.rust-analyzer/1");
    assert_eq!(link.site.provenance.certainty, Certainty::VerifiedStatic);

    // 3. callees: verified_static target_fn emitted BEFORE candidate other_fn, no duplicates.
    let callees_report = query_calls(dir.path(), "caller_fn", CallQuery::Callees);
    let callees = match callees_report.results {
        CallResults::Callees(callees) => Some(callees),
        _ => None,
    }
    .expect("expected callees");
    assert_eq!(callees.len(), 2);
    assert_eq!(callees[0].site.name, "target_fn");
    assert_eq!(callees[0].certainty, Certainty::VerifiedStatic);
    assert_eq!(callees[0].targets.len(), 1);
    assert_eq!(callees[0].targets[0].certainty, Certainty::VerifiedStatic);
    assert_eq!(
        callees[0].targets[0].resolver,
        "rhumbly.scip.rust-analyzer/1"
    );

    assert_eq!(callees[1].site.name, "other_fn");
    assert_eq!(callees[1].certainty, Certainty::Candidate);
    assert_eq!(callees[1].targets[0].certainty, Certainty::Inferred);
    assert_eq!(callees[1].targets[0].resolution, "same_file");
    assert_eq!(callees[1].targets[0].resolver, "rhumbly.plaincall/1");

    // 4. Modify source + re-index without re-importing SCIP -> drops stale SCIP edge & falls back cleanly.
    let edited = format!("{adjusted}// modified\n");
    fs::write(&file_path, edited).expect("edit source");
    index(dir.path(), &WalkLimits::default()).expect("re-index");

    let refs_after = query_calls(dir.path(), "target_fn", CallQuery::Refs { qualifier: None });
    assert_eq!(refs_after.freshness, Freshness::Fresh);
    let sites_after = match refs_after.results {
        CallResults::Refs(sites) => Some(sites),
        _ => None,
    }
    .expect("expected refs");
    assert_eq!(sites_after.len(), 1);
    assert_eq!(sites_after[0].provenance.certainty, Certainty::Explicit);

    let callers_after = query_calls(dir.path(), "target_fn", CallQuery::Callers { depth: 1 });
    assert_eq!(callers_after.freshness, Freshness::Fresh);
    let groups_after = match callers_after.results {
        CallResults::Callers(groups) => Some(groups),
        _ => None,
    }
    .expect("expected callers");
    assert_eq!(groups_after.len(), 1);
    assert_eq!(groups_after[0].links.len(), 1);
    assert_eq!(
        groups_after[0].links[0].target.certainty,
        Certainty::Inferred
    );
    assert_eq!(groups_after[0].links[0].target.resolution, "same_file");
    assert_eq!(
        groups_after[0].links[0].target.resolver,
        "rhumbly.plaincall/1"
    );

    let callees_after = query_calls(dir.path(), "caller_fn", CallQuery::Callees);
    assert_eq!(callees_after.freshness, Freshness::Fresh);
    let callees_after = match callees_after.results {
        CallResults::Callees(callees) => Some(callees),
        _ => None,
    }
    .expect("expected callees");
    assert_eq!(callees_after.len(), 2);
    assert!(
        callees_after
            .iter()
            .all(|c| c.certainty == Certainty::Candidate)
    );
}

#[test]
fn non_call_scip_reference_appears_in_refs_but_not_callers_or_callees() {
    let dir = tempdir().expect("tempdir");
    let src = "fn target_fn() {}\nfn holder_fn() {\n    let f = target_fn;\n    let _ = f;\n}\n";
    let file_path = dir.path().join("lib.rs");
    fs::write(&file_path, src).expect("write source");
    index(dir.path(), &WalkLimits::default()).expect("index");

    let target_col = u32::try_from(
        src.lines()
            .next()
            .expect("l0")
            .find("target_fn")
            .expect("target"),
    )
    .expect("u32");
    let holder_col = u32::try_from(
        src.lines()
            .nth(1)
            .expect("l1")
            .find("holder_fn")
            .expect("holder"),
    )
    .expect("u32");
    let ref_col = u32::try_from(
        src.lines()
            .nth(2)
            .expect("l2")
            .find("target_fn")
            .expect("ref"),
    )
    .expect("u32");

    let target_sym = "rust-analyzer cargo pkg 1.0 target_fn().";
    let holder_sym = "rust-analyzer cargo pkg 1.0 holder_fn().";
    let occs = [
        occ(
            &[0, target_col, target_col + 9],
            Some(&[0, 0, 17]),
            target_sym,
            1,
        ),
        occ(
            &[1, holder_col, holder_col + 9],
            Some(&[1, 0, 4, 1]),
            holder_sym,
            1,
        ),
        occ(&[2, ref_col, ref_col + 9], None, target_sym, 0),
    ];

    let mut doc = Vec::new();
    bytes_field(1, b"lib.rs", &mut doc);
    for o in occs {
        bytes_field(2, &o, &mut doc);
    }
    bytes_field(4, b"rust", &mut doc);
    int_field(6, 1, &mut doc);

    let mut tool = Vec::new();
    bytes_field(1, b"rust-analyzer", &mut tool);
    bytes_field(2, b"1.100", &mut tool);
    let mut meta = Vec::new();
    bytes_field(2, &tool, &mut meta);
    int_field(4, 1, &mut meta);

    let mut payload = Vec::new();
    bytes_field(1, &meta, &mut payload);
    bytes_field(2, &doc, &mut payload);

    let scip_path = dir.path().join("refs.scip");
    fs::write(&scip_path, payload).expect("write scip");
    import_scip(dir.path(), &scip_path).expect("import scip");

    // Plain reference MUST appear in `refs` with `VerifiedStatic`.
    let refs_report = query_calls(dir.path(), "target_fn", CallQuery::Refs { qualifier: None });
    let sites = match refs_report.results {
        CallResults::Refs(sites) => Some(sites),
        _ => None,
    }
    .expect("expected refs");
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0].provenance.certainty, Certainty::VerifiedStatic);

    // Plain reference MUST NOT be promoted to a call in `callers` or `callees`.
    let callers_report = query_calls(dir.path(), "target_fn", CallQuery::Callers { depth: 1 });
    let groups = match callers_report.results {
        CallResults::Callers(groups) => Some(groups),
        _ => None,
    }
    .expect("expected callers");
    assert!(
        groups.is_empty(),
        "expected no callers, got {}",
        groups.len()
    );

    let callees_report = query_calls(dir.path(), "holder_fn", CallQuery::Callees);
    let callees = match callees_report.results {
        CallResults::Callees(callees) => Some(callees),
        _ => None,
    }
    .expect("expected callees");
    assert!(
        callees.is_empty(),
        "expected no callees, got {}",
        callees.len()
    );
}
