#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

mod common;

use common::{compile, fixture};
use rhumbly_context::{Channel, UnitKind, View, item_cost};
use rhumbly_core::Certainty;

#[test]
fn qualified_term_returns_that_definition_first_with_receiver_type_callers() {
    let repo = fixture();
    let report = compile(repo.path(), "fix Repository.Refresh when it fails", 20_000);

    let first = report.items.first().expect("at least one item");
    let symbol = first.symbol.as_ref().expect("definition symbol");
    assert!(
        symbol.qualified_name.ends_with("Repository.Refresh"),
        "{symbol:?}"
    );
    assert_eq!(first.rank, 1);
    assert!(first.text.contains("Reload();"));
    assert!(first.evidence.iter().any(|entry| {
        entry.channel == Channel::Symbol
            && entry.term.as_deref() == Some("Repository.Refresh")
            && entry.certainty == Certainty::Explicit
    }));

    let caller = report
        .items
        .iter()
        .find(|item| item.text.contains("repository.Refresh();"))
        .expect("the caller is included");
    let link = caller
        .evidence
        .iter()
        .find(|entry| entry.channel == Channel::Callers)
        .expect("callers evidence");
    assert_eq!(link.certainty, Certainty::Inferred);
    assert_eq!(link.resolution, Some("receiver_type"));
    assert!(
        link.via
            .as_deref()
            .is_some_and(|via| via.ends_with("Repository.Refresh"))
    );
}

#[test]
fn rust_and_php_definitions_are_found_by_name() {
    let repo = fixture();
    let report = compile(
        repo.path(),
        "look at spawn_worker and the Report class",
        20_000,
    );
    let found = |path: &str, term: &str| {
        report.items.iter().any(|item| {
            item.path.as_str() == path
                && item.evidence.iter().any(|entry| {
                    entry.channel == Channel::Symbol && entry.term.as_deref() == Some(term)
                })
        })
    };
    assert!(found("src/worker.rs", "spawn_worker"));
    assert!(found("src/Report.php", "Report"));
}

#[test]
fn no_item_or_evidence_is_verified_static() {
    let repo = fixture();
    let report = compile(repo.path(), "Repository.Refresh spawn_worker", 20_000);
    for item in &report.items {
        assert_eq!(item.provenance.certainty, Certainty::Explicit);
        assert!(item.evidence.iter().all(|entry| matches!(
            entry.certainty,
            Certainty::Explicit | Certainty::Candidate | Certainty::Inferred
        )));
    }
}

#[test]
fn output_is_deterministic_and_never_repeats_bytes() {
    let repo = fixture();
    let task = "Repository.Refresh Reload Run";
    let first = compile(repo.path(), task, 20_000);
    let second = compile(repo.path(), task, 20_000);
    let handles = |report: &rhumbly_context::ContextReport| -> Vec<String> {
        report
            .items
            .iter()
            .map(|item| item.handle.clone().expect("handle"))
            .collect()
    };
    assert_eq!(handles(&first), handles(&second));

    let mut ranges: Vec<_> = first
        .items
        .iter()
        .map(|item| {
            (
                item.path.clone(),
                item.byte_range.start(),
                item.byte_range.end(),
            )
        })
        .collect();
    ranges.sort();
    for pair in ranges.windows(2) {
        assert!(pair[0].0 != pair[1].0 || pair[0].2 <= pair[1].1, "{pair:?}");
    }
}

#[test]
fn large_definitions_show_a_signature_and_a_working_handle() {
    let repo = fixture();
    let body = "        total += compute(1);\n".repeat(150);
    let source =
        format!("pub fn big_job() -> u64 {{\n    let mut total = 0;\n{body}    total\n}}\n");
    common::write(repo.path(), "src/big.rs", &source);
    common::reindex(repo.path());

    let report = compile(repo.path(), "inspect big_job", 20_000);
    let item = report
        .items
        .iter()
        .find(|item| {
            item.symbol
                .as_ref()
                .is_some_and(|s| s.qualified_name == "big_job")
        })
        .expect("big_job item");
    assert_eq!(item.view, View::Signature);
    assert_eq!(item.text, "pub fn big_job() -> u64 {");

    let request = rhumbly_context::ExpandRequest {
        handle: item.handle.clone().expect("handle"),
        budget_bytes: 100_000,
    };
    let expanded = rhumbly_context::expand(repo.path(), &request).expect("expand");
    assert!(
        expanded.text == source.trim_end(),
        "expansion differs from the definition"
    );
    assert!(!expanded.truncated);

    let small = rhumbly_context::ExpandRequest {
        budget_bytes: 100,
        ..request
    };
    let cut = rhumbly_context::expand(repo.path(), &small).expect("expand");
    assert!(cut.truncated && cut.text.len() <= 100 && source.starts_with(&cut.text));
}

#[test]
fn hard_budget_holds_and_omissions_are_recorded() {
    let repo = fixture();
    let mut source = String::new();
    for index in 0..30 {
        source.push_str(&format!(
            "pub fn probe_{index}() -> &'static str {{\n    \"quote \\\" tab \\t control \\u{{1}} é\"\n}}\n"
        ));
    }
    common::write(repo.path(), "src/probes.rs", &source);
    common::reindex(repo.path());

    for budget in [1_500, 4_000, 9_000] {
        let report = compile(
            repo.path(),
            "probe_1 probe_2 probe_3 probe_4 probe_5 probe_6",
            budget,
        );
        let charged: usize = report.items.iter().map(item_cost).sum();
        assert_eq!(charged, report.budget_used);
        assert!(
            report.budget_used <= budget,
            "{} > {budget}",
            report.budget_used
        );
        if report.truncation.omitted_units > 0 {
            assert!(!report.omissions.is_empty());
            assert!(
                report
                    .omissions
                    .iter()
                    .all(|omission| omission.handle.is_some())
            );
        }
    }

    let mut limited = common::request("probe_1 probe_2 probe_3", 100_000);
    limited.limit = 1;
    let report = rhumbly_context::compile(repo.path(), &limited).expect("compile");
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.truncation.reason, Some("limit"));
    assert!(
        report
            .omissions
            .iter()
            .all(|omission| omission.reason.as_str() == "limit")
    );
}

#[test]
fn a_qualified_call_does_not_seed_an_unrelated_definition_of_the_same_name() {
    let repo = fixture();
    common::write(
        repo.path(),
        "src/store.rs",
        "pub struct Store;\nimpl Store {\n    pub fn publish(&self) {\n        let _ = std::collections::HashSet::new();\n    }\n}\n",
    );
    common::write(
        repo.path(),
        "src/walk.rs",
        "pub struct Walker;\nimpl Walker {\n    pub fn new() -> Self {\n        Walker\n    }\n}\n",
    );
    common::reindex(repo.path());

    let report = compile(repo.path(), "publish keeps failing", 20_000);
    assert!(
        report
            .items
            .iter()
            .any(|item| item.path.as_str() == "src/store.rs")
    );
    assert!(
        report
            .items
            .iter()
            .all(|item| item.path.as_str() != "src/walk.rs")
    );
}

#[test]
fn a_php_static_call_through_an_import_alias_seeds_the_method_of_the_real_class() {
    let repo = fixture();
    common::write(
        repo.path(),
        "src/record.php",
        "<?php\nnamespace App;\nclass Record { public static function locate() { return 1; } }\n",
    );
    common::write(
        repo.path(),
        "src/publisher.php",
        "<?php\nuse App\\Record as Draft;\nfunction publishDraft() { return Draft::locate(); }\n",
    );
    common::reindex(repo.path());

    let report = compile(repo.path(), "publishDraft returns nothing", 20_000);

    assert!(
        report
            .items
            .iter()
            .any(|item| item.path.as_str() == "src/record.php")
    );
}

#[test]
fn callee_links_to_very_ambiguous_names_are_skipped_and_counted() {
    let repo = fixture();
    let mut source = String::from("pub fn runner() {\n    helper();\n}\n");
    for index in 0..22 {
        source.push_str(&format!(
            "pub struct S{index};\nimpl S{index} {{\n    pub fn helper() {{}}\n}}\n"
        ));
    }
    common::write(repo.path(), "src/many.rs", &source);
    common::reindex(repo.path());

    let report = compile(repo.path(), "runner is slow", 20_000);
    assert!(report.channels[&Channel::Callees].skipped_generic >= 1);
    assert!(
        report
            .items
            .iter()
            .filter_map(|item| item.symbol.as_ref())
            .all(|symbol| !symbol.qualified_name.ends_with(".helper"))
    );
}

#[test]
fn primary_terms_are_searched_before_sub_words_use_the_cap() {
    let repo = fixture();
    let task = "zed_aaa zed_bbb zed_ccc zed_ddd zed_eee spawn_worker";
    let report = compile(repo.path(), task, 20_000);
    let worker = report
        .items
        .iter()
        .find(|item| item.path.as_str() == "src/worker.rs")
        .expect("worker item");
    assert!(worker.evidence.iter().any(|entry| {
        entry.channel == Channel::Lexical && entry.term.as_deref() == Some("spawn_worker")
    }));
    assert!(report.channels[&Channel::Lexical].capped);
}

#[test]
fn a_match_deep_inside_a_large_definition_gets_a_window_labeled_with_it() {
    let repo = fixture();
    let filler = "    let _ = compute(1);\n".repeat(120);
    let source = format!("pub fn big_job() {{\n{filler}    log(\"needle_marker\");\n{filler}}}\n");
    common::write(repo.path(), "src/big.rs", &source);
    common::reindex(repo.path());

    let report = compile(repo.path(), "where is needle_marker used", 20_000);
    let item = report
        .items
        .iter()
        .find(|item| item.text.contains("needle_marker"))
        .expect("window item");
    assert_eq!(
        (item.view, item.unit_kind),
        (View::Window, UnitKind::Window)
    );
    assert_eq!(
        item.symbol.as_ref().map(|s| s.qualified_name.as_str()),
        Some("big_job")
    );
    assert!(item.text.len() <= 2_000);
}

#[test]
fn a_file_hit_does_not_replace_the_named_definition() {
    let repo = fixture();
    let report = compile(
        repo.path(),
        "fix Repository.Refresh in Repository.cs",
        20_000,
    );
    let first = report.items.first().expect("item");
    assert_eq!(first.unit_kind, UnitKind::Definition);
    assert!(
        first
            .symbol
            .as_ref()
            .is_some_and(|symbol| symbol.qualified_name.ends_with("Repository.Refresh"))
    );
}

#[test]
fn an_expired_deadline_returns_a_partial_report_not_an_error() {
    let repo = fixture();
    let mut request = common::request("Repository.Refresh", 20_000);
    request.timeout = std::time::Duration::from_nanos(1);
    let report = rhumbly_context::compile(repo.path(), &request).expect("partial report");
    assert!(report.partial_reasons.contains(&"query_timeout"));
    assert_eq!(report.truncation.reason, Some("query_timeout"));
}

#[test]
fn truncation_reports_every_reason_in_precedence_order() {
    let repo = fixture();
    let mut request = common::request("Repository.Refresh Service.Run Reload", 20_000);
    request.limit = 1;
    let report = rhumbly_context::compile(repo.path(), &request).expect("compile");
    assert_eq!(report.truncation.reason, Some("limit"));
    assert!(report.truncation.reasons.starts_with(&["limit"]));
}
