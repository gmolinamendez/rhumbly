#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use std::{env, fs, time::Duration};

use rhumbly_eval::{Budget, Kind, Query, Ripgrep, Span, Support, Tool, pack};
use serde_json::json;
use tempfile::tempdir;

#[test]
fn truth_sources_must_use_the_independent_allowlist() {
    for (source, should_accept) in [
        ("manual", true),
        ("compiler:rustc", true),
        ("static:rust-analyzer", true),
        ("compiler:roslyn", true),
        ("compiler:scip-dotnet", true),
        ("static:scip-php", true),
        ("static:phpstan", true),
        ("static:psalm", true),
        ("static:scip-rust", true),
        ("static:semgrep", false),
        ("rhumbly", false),
        ("rhumbly:adapter", false),
        ("rhumbly-generated", false),
        ("static:Rhumbly", false),
        ("compiler:preRhUmBlYpost", false),
        ("tree-sitter", false),
        ("static:tree-sitter-rust", false),
        ("compiler:TrEe-SiTtEr", false),
        ("compiler:", false),
        ("manual:rustc", false),
    ] {
        let query = example_query("Locate the example function", source);
        assert_eq!(query.validate().is_ok(), should_accept, "source {source}");
    }
}

#[test]
fn truth_authors_must_be_independent() {
    for author in ["using RhUmBlY output", "DEV-tree-SITTER fixture"] {
        let query = query_with_author("Locate the example function", "manual", author);
        assert!(query.validate().is_err(), "author {author}");
    }
}

fn example_query(task: &str, source: &str) -> Query {
    query_with_author(task, source, "test")
}

fn query_with_author(task: &str, source: &str, author: &str) -> Query {
    serde_json::from_value(json!({
        "id": "example",
        "suite": "dev",
        "fixture": "example",
        "task": task,
        "kind": "context",
        "relevant": [{"path": "example.rs", "grade": 2}],
        "truth": {"source": source, "author": author, "adjudicated": true},
        "tags": []
    }))
    .expect("parse query")
}

#[test]
fn pack_counts_returned_byte_ranges_and_uses_ceiling_for_estimated_tokens() {
    let candidates = [
        Span {
            path: "example.rs".into(),
            start_byte: 10,
            end_byte: 14,
            enclosing_symbol: None,
        },
        Span {
            path: "other.rs".into(),
            start_byte: 20,
            end_byte: 23,
            enclosing_symbol: None,
        },
    ];

    let output = pack(
        candidates,
        Budget {
            bytes: 4,
            timeout: Duration::from_secs(1),
        },
    );

    assert_eq!(output.spans.len(), 1);
    assert_eq!(output.spans[0].path, "example.rs");
    assert_eq!(output.emitted_bytes, 4);
    assert_eq!(output.token_estimate, 2);
    assert_eq!(output.token_estimate_method, "bytes_div_3_ceil");
}

#[test]
fn ripgrep_reports_unsupported_when_its_executable_is_absent_from_path() {
    let directory = tempdir().expect("create isolated PATH");
    let ripgrep = Ripgrep::discover(directory.path(), directory.path().as_os_str());

    assert!(matches!(
        ripgrep.supports(Kind::Context),
        Support::Unsupported(_)
    ));
}

#[test]
fn real_ripgrep_returns_three_lines_on_either_side_of_a_match() {
    let directory = tempdir().expect("create fixture");
    let root = directory
        .path()
        .canonicalize()
        .expect("resolve fixture path");
    let path = env::var_os("PATH").unwrap_or_default();
    let ripgrep = Ripgrep::discover(&root, &path);
    if matches!(ripgrep.supports(Kind::Context), Support::Unsupported(_)) {
        assert!(
            env::var_os("RHUMBLY_EVAL_REQUIRE_RG").is_none(),
            "rg is required for the real-rg window check"
        );
        eprintln!("skipping real ripgrep window check because rg is unavailable");
        return;
    }
    let source =
        "before0\nbefore1\nbefore2\nbefore3\nneedle_target\nafter0\nafter1\nafter2\nafter3\n";
    fs::write(root.join("example.rs"), source).expect("write fixture source");

    let output = ripgrep
        .run(
            &example_query("Locate needle_target", "manual"),
            Budget {
                bytes: source.len(),
                timeout: Duration::from_secs(5),
            },
        )
        .expect("run ripgrep");

    assert_eq!(
        output.spans,
        [Span {
            path: "example.rs".into(),
            start_byte: "before0\n".len(),
            end_byte: source.find("after3").expect("last source line"),
            enclosing_symbol: None,
        }]
    );
}
