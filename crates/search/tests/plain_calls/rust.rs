use crate::common::indexed;
use crate::support::{Case, Expected, callees, callers, query, run_cases};
use rhumbly_core::Certainty;
use rhumbly_search::calls::{
    CallQuery,
    architecture::{ArchitectureRequest, architecture},
};
use std::time::Duration;

const UNRELATED: (&str, &str) = ("unrelated.rs", "pub fn helper() -> i32 { 0 }\n");

#[test]
fn rust_plain_calls_link_in_same_file() {
    run_cases(&[
        Case {
            label: "rust def before call",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nfn caller() -> i32 { helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.rs",
                target: "helper",
            },
        },
        Case {
            label: "rust def after call",
            files: &[
                (
                    "a.rs",
                    "fn caller() -> i32 { helper() }\nfn helper() -> i32 { 1 }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.rs",
                target: "helper",
            },
        },
        Case {
            label: "rust call from method with same-name method in file",
            files: &[
                (
                    "a.rs",
                    "struct S;\nimpl S {\n    fn helper(&self) -> i32 { 2 }\n    fn caller(&self) -> i32 { helper() }\n}\nfn helper() -> i32 { 1 }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("S.caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.rs",
                target: "helper",
            },
        },
        Case {
            label: "rust call from nested function",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nfn outer() {\n    fn caller() -> i32 { helper() }\n    let _ = caller();\n}\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("outer.caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.rs",
                target: "helper",
            },
        },
        Case {
            label: "rust nested function called in its own scope",
            files: &[
                (
                    "a.rs",
                    "fn caller() -> i32 {\n    fn helper() -> i32 { 1 }\n    helper()\n}\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.rs",
                target: "caller.helper",
            },
        },
        Case {
            label: "rust local of same name in another function",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nfn other() { let helper = || 2; let _ = helper; }\nfn caller() -> i32 { helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.rs",
                target: "helper",
            },
        },
        Case {
            label: "rust mod tests with use super star",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nmod tests {\n    use super::*;\n    fn caller() -> i32 { helper() }\n}\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("tests.caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.rs",
                target: "helper",
            },
        },
        Case {
            label: "rust assert_eq macro payload call",
            files: &[
                (
                    "a.rs",
                    "fn helper() -> i32 { 1 }\nfn caller() { assert_eq!(helper(), 1); }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.rs",
                target: "helper",
            },
        },
        Case {
            label: "rust module-level glob beside same-module function still links",
            files: &[
                (
                    "a.rs",
                    "use crate::unrelated::*;\nfn helper() -> i32 { 1 }\nfn caller() -> i32 { helper() }\n",
                ),
                UNRELATED,
            ],
            call_file: "a.rs",
            caller: Some("caller"),
            callee: "helper",
            expected: Expected::SameFile {
                path: "a.rs",
                target: "helper",
            },
        },
    ]);
}

#[test]
fn identical_content_at_two_paths_links_each_call_to_its_own_copy() {
    let source = b"fn helper() -> i32 { 1 }\nfn caller() -> i32 { helper() }\n";
    let workspace = indexed(&[("one/a.rs", source), ("two/a.rs", source)]);
    let results = query(workspace.path(), "caller", CallQuery::Callees, false);
    let sites = callees(&results);
    assert_eq!(sites.len(), 2);
    for call in sites {
        assert_eq!(call.targets.len(), 1, "for {}", call.site.path);
        let target = &call.targets[0];
        assert_eq!(target.definition.path, call.site.path);
        assert_eq!(target.certainty, Certainty::Inferred);
        assert_eq!(target.resolution, "same_file");
        assert_eq!(target.resolver.as_ref(), "rhumbly.plaincall/1");
    }
    let incoming = query(
        workspace.path(),
        "helper",
        CallQuery::Callers { depth: 1 },
        false,
    );
    let links: Vec<_> = callers(&incoming)
        .iter()
        .flat_map(|group| &group.links)
        .collect();
    assert_eq!(links.len(), 2);
    for link in links {
        assert_eq!(link.site.path, link.target.definition.path);
        assert_eq!(link.target.certainty, Certainty::Inferred);
        assert_eq!(link.target.resolution, "same_file");
    }
}

#[test]
fn architecture_drops_false_module_cycle_for_same_file_plain_calls() {
    let workspace = indexed(&[
        (
            "mod_a/a.rs",
            b"fn helper() -> i32 { 1 }\npub fn run_a() -> i32 { helper() }\n",
        ),
        (
            "mod_b/b.rs",
            b"fn helper() -> i32 { 2 }\npub fn run_b() -> i32 { helper() }\n",
        ),
    ]);
    let report = architecture(
        workspace.path(),
        &ArchitectureRequest {
            limit: 50,
            strict: false,
            rev: None,
            timeout: Duration::from_secs(10),
        },
    )
    .expect("architecture report");
    assert!(
        report.edges.is_empty(),
        "expected no cross-module edges, got {} edges",
        report.edges.len()
    );
    assert!(
        report.cycles.is_empty(),
        "expected no false module cycle, got {:?}",
        report.cycles
    );
}

#[test]
fn capped_definition_scan_falls_back_to_name_candidates() {
    use rhumbly_search::{
        BudgetFormat, DEFAULT_BUDGET_BYTES, DEFAULT_TIMEOUT,
        calls::{CallLimits, CallRequest, find_calls},
    };
    let workspace = indexed(&[
        (
            "a.rs",
            b"fn helper() -> i32 { 1 }\nfn caller() -> i32 { helper() }\n",
        ),
        ("unrelated.rs", b"pub fn helper() -> i32 { 0 }\n"),
    ]);
    let report = find_calls(
        workspace.path(),
        &CallRequest {
            query: "caller".to_owned(),
            operation: CallQuery::Callees,
            language: None,
            ignore_case: false,
            limit: 50,
            budget_bytes: DEFAULT_BUDGET_BYTES,
            format: BudgetFormat::Compact,
            all_candidates: true,
            snippet: false,
            strict: false,
            timeout: DEFAULT_TIMEOUT,
            limits: CallLimits {
                count_cap: 1,
                ..CallLimits::default()
            },
        },
    )
    .expect("capped callees query");
    assert!(report.truncation_reasons.contains("target_cap"));
    let sites = callees(&report.results);
    assert_eq!(sites.len(), 1);
    assert!(!sites[0].targets.is_empty());
    assert!(sites[0].targets.iter().all(|target| {
        target.certainty == Certainty::Candidate
            && target.resolution == "name_match"
            && target.resolver == "rhumbly.namematch/1"
    }));
}
