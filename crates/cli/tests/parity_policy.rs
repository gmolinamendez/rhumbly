#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

#[allow(dead_code)]
#[path = "parity/config.rs"]
mod config;
#[path = "parity/policy.rs"]
mod policy;
#[path = "parity/scip_validation.rs"]
mod scip_validation;

use policy::{indexer_could_not_launch, missing_tool_is_required, retry_lsp_failure};

#[test]
fn failing_lsp_cell_can_recover_on_retry() {
    let mut attempts = [Err("startup"), Ok(())].into_iter();
    assert_eq!(
        retry_lsp_failure(
            Some("lsp"),
            || attempts.next().expect("expected probe attempt"),
            Result::is_err
        ),
        Ok(())
    );
}

#[test]
fn failing_lsp_cell_reports_second_failure() {
    let mut attempts = [Err::<(), _>("startup"), Err("timeout")].into_iter();
    assert_eq!(
        retry_lsp_failure(
            Some("lsp"),
            || attempts.next().expect("expected probe attempt"),
            Result::is_err
        ),
        Err("timeout")
    );
}

#[test]
fn successful_lsp_and_failing_non_lsp_cells_run_once() {
    for (needs, result) in [(Some("lsp"), Ok(())), (Some("other"), Err("failure"))] {
        let mut attempts = [result].into_iter();
        assert_eq!(
            retry_lsp_failure(
                needs,
                || attempts.next().expect("expected probe attempt"),
                Result::is_err
            ),
            result
        );
    }
}

#[test]
fn missing_lsp_is_required_only_with_opt_in() {
    assert!(missing_tool_is_required("lsp", true));
    assert!(!missing_tool_is_required("lsp", false));
    assert!(!missing_tool_is_required("other", true));
}

mod scip_checks {
    use super::{config::Expected, scip_validation::validate};
    use serde_json::json;

    #[test]
    fn verified_refs_requires_certainty_and_the_grounded_call_position() {
        let source = include_str!("../../../eval/fixtures/parity/rust/src/lib.rs");
        let expected: Expected = toml::from_str(include_str!(
            "../../../eval/fixtures/parity/rust/expected.toml"
        ))
        .expect("fixture labels");
        let start = source.rfind("parity_leaf").expect("call token");
        let end = start + "parity_leaf".len();
        let mut report = json!({
            "results": [{
                "kind": "call",
                "path": "src/lib.rs",
                "name": "parity_leaf",
                "line": 21,
                "column": 18,
                "name_range": {"start": start, "end": end},
                "byte_range": {"start": start, "end": end},
                "provenance": {"certainty": "explicit", "extractor": "rhumbly.treesitter.rust/1"},
            }]
        });
        let check = |report: &serde_json::Value| {
            validate("rhumbly.verified_refs", &expected, source, report)
        };
        assert!(check(&report).is_err(), "structural ref passed");
        report["results"][0]["provenance"]["certainty"] = json!("verified_static");
        assert!(check(&report).is_err(), "verified non-SCIP ref passed");
        report["results"][0]["provenance"]["extractor"] = json!("rhumbly.scip.rust-analyzer/1");
        check(&report).expect("grounded verified ref");
        report["results"][0]["name_range"]["start"] = json!(start + 1);
        assert!(check(&report).is_err(), "shifted range passed");
    }
}

#[test]
fn only_launch_failures_of_a_found_indexer_are_environment_gaps() {
    assert!(indexer_could_not_launch(
        "scip-php failed: scip-php exited with exit status: 127 — env: php: No such file or directory."
    ));
    assert!(indexer_could_not_launch(
        "scip-dotnet failed: scip-dotnet exited with exit status: 150"
    ));
    assert!(!indexer_could_not_launch(
        "scip-dotnet failed: scip-dotnet exited with exit status: 1"
    ));
    assert!(!indexer_could_not_launch(
        "scip-dotnet timed_out: deadline exceeded"
    ));
}

#[test]
fn only_operations_missing_from_intelephense_fall_back_to_phpactor() {
    for row in [
        "ide.analyze_calls",
        "ide.rename_refactoring",
        "ide.apply_quick_fix",
        "ide.optimize_imports",
    ] {
        assert!(policy::uses_alternative_php_server(row), "{row}");
    }
    for row in [
        "rhumbly.live_definition",
        "rhumbly.live_references",
        "ide.get_symbol_info",
        "ide.get_file_problems",
    ] {
        assert!(!policy::uses_alternative_php_server(row), "{row}");
    }
}
