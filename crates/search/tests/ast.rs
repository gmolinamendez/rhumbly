#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

mod common;

use std::{fs, time::Duration};

use rhumbly_adapters::{AstQuery, CaptureStatus};

use common::{indexed, request, run};
use proptest::prelude::*;
use rhumbly_core::{Certainty, Language};
use rhumbly_search::{SearchError, SearchMode, SearchRequest, TruncationReason, search};

const RUST_QUERY: &str = "(function_item name: (identifier) @name)";

fn ast_request(pattern: &str, language: Language) -> SearchRequest {
    let mut query = request(pattern, SearchMode::Ast);
    query.language = Some(language);
    query
}

#[test]
fn ast_queries_capture_exact_source_bytes_in_each_supported_language() {
    let rust = "fn éclair() {}";
    let csharp = "class Cake { void Frost() {} }";
    let php = "<?php function bake() {}";
    let workspace = indexed(&[
        ("cake.rs", rust.as_bytes()),
        ("Cake.cs", csharp.as_bytes()),
        ("cake.php", php.as_bytes()),
    ]);

    for (language, pattern, path, source, expected) in [
        (Language::Rust, RUST_QUERY, "cake.rs", rust, "éclair"),
        (
            Language::CSharp,
            "(method_declaration name: (identifier) @name)",
            "Cake.cs",
            csharp,
            "Frost",
        ),
        (
            Language::Php,
            "(function_definition name: (name) @name)",
            "cake.php",
            php,
            "bake",
        ),
    ] {
        let report = run(workspace.path(), &ast_request(pattern, language));
        assert_eq!(report.hits.len(), 1, "{language:?}");
        let hit = &report.hits[0];
        assert_eq!(hit.path.as_str(), path);
        let range = hit.byte_range.expect("captured range");
        let start = usize::try_from(range.start()).expect("start");
        let end = usize::try_from(range.end()).expect("end");
        assert_eq!(&source[start..end], expected);
        assert!(hit.provenance.file_hash.is_some());
        assert_eq!(hit.provenance.certainty, Certainty::Explicit);
        assert_eq!(
            hit.provenance.extractor,
            format!("rhumbly.treesitter.{}.ast/1", language.as_str())
        );
    }
}

#[test]
fn ast_query_respects_predicates_and_returns_each_captured_range() {
    let source = "fn frost() {\n    bake();\n}\nfn serve() {}\n";
    let workspace = indexed(&[("cake.rs", source.as_bytes())]);
    let query = ast_request(
        r#"((function_item name: (identifier) @name body: (block) @body)
            (#eq? @name "frost"))"#,
        Language::Rust,
    );

    let report = run(workspace.path(), &query);
    let captured: Vec<&str> = report
        .hits
        .iter()
        .map(|hit| {
            let range = hit.byte_range.expect("captured range");
            let start = usize::try_from(range.start()).expect("start");
            let end = usize::try_from(range.end()).expect("end");
            &source[start..end]
        })
        .collect();
    assert_eq!(captured, ["frost", "{\n    bake();\n}"]);
}

#[test]
fn ast_query_requires_a_language_and_a_capture() {
    let workspace = indexed(&[("cake.rs", b"fn frost() {}")]);
    let mut query = request(RUST_QUERY, SearchMode::Ast);
    assert!(matches!(
        search(workspace.path(), &query),
        Err(SearchError::AstLanguageRequired)
    ));

    query.language = Some(Language::Rust);
    query.pattern = "(function_item)".to_owned();
    assert!(matches!(
        search(workspace.path(), &query),
        Err(SearchError::AstQuery(
            rhumbly_adapters::AstQueryError::MissingCapture
        ))
    ));
}

#[test]
fn ast_search_applies_result_limit_and_hard_byte_budget() {
    let workspace = indexed(&[("cake.rs", b"fn frost() {}\nfn bake() {}\n")]);
    let mut query = ast_request(RUST_QUERY, Language::Rust);
    query.limit = 1;

    let limited = run(workspace.path(), &query);
    assert_eq!(limited.hits.len(), 1);
    assert_eq!(limited.truncation.reason, Some(TruncationReason::Limit));

    query.budget_bytes = 2;
    let budgeted = run(workspace.path(), &query);
    assert!(budgeted.hits.is_empty());
    assert!(budgeted.budget_used <= query.budget_bytes);
    assert_eq!(budgeted.truncation.reason, Some(TruncationReason::Budget));
}

#[test]
fn strict_ast_search_rejects_changed_indexed_source() {
    let workspace = indexed(&[("cake.rs", b"fn frost() {}\n")]);
    fs::write(workspace.path().join("cake.rs"), "fn bake() {}\n").expect("change source");
    let mut query = ast_request(RUST_QUERY, Language::Rust);
    query.strict = true;

    assert!(matches!(
        search(workspace.path(), &query),
        Err(SearchError::Stale(1))
    ));
}

#[test]
fn zero_timeout_stops_ast_search_before_reading_source() {
    let workspace = indexed(&[("cake.rs", b"fn frost() {}")]);
    let mut query = ast_request(RUST_QUERY, Language::Rust);
    query.timeout = Duration::ZERO;

    let report = run(workspace.path(), &query);
    assert!(report.hits.is_empty());
    assert_eq!(report.coverage.examined_files, 0);
    assert_eq!(
        report.truncation.reason,
        Some(TruncationReason::QueryTimeout)
    );
}

#[test]
fn ast_capture_stream_reports_the_per_file_cap() {
    let query = AstQuery::compile(Language::Rust, RUST_QUERY).expect("compile query");
    let source = "fn frost() {}\n".repeat(5_000);
    let mut captures = 0;

    let status = query
        .captures(&source, Duration::from_secs(30), |_| {
            captures += 1;
            true
        })
        .expect("visit captures");

    assert_eq!(status, CaptureStatus::Capped);
    assert_eq!(captures, 4_096);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, rng_seed: proptest::test_runner::RngSeed::Fixed(1), ..ProptestConfig::default() })]

    #[test]
    fn arbitrary_ast_queries_return_grounded_captures_or_validation_errors(
        pattern in prop_oneof![".{0,80}", Just(RUST_QUERY.to_owned())],
    ) {
        let source = "fn frost() {}";
        let workspace = indexed(&[("cake.rs", source.as_bytes())]);
        let query = ast_request(&pattern, Language::Rust);
        match search(workspace.path(), &query) {
            Ok(report) => {
                for hit in report.hits {
                    let range = hit.byte_range.expect("captured range");
                    let start = usize::try_from(range.start()).expect("start");
                    let end = usize::try_from(range.end()).expect("end");
                    prop_assert!(source.get(start..end).is_some());
                }
            }
            Err(error) => prop_assert!(matches!(
                error,
                SearchError::AstQuery(_) | SearchError::EmptyPattern
            ), "{error:?}"),
        }
    }
}
