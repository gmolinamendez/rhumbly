use crate::{
    BudgetFormat, DEFAULT_BUDGET_BYTES, DEFAULT_TIMEOUT,
    calls::{CallLimits, CallQuery, CallRequest, CallResults, find_calls},
};
use rhumbly_index::{WalkLimits, index};

fn request(query: &str, limit: usize, limits: CallLimits) -> CallRequest {
    CallRequest {
        query: query.to_owned(),
        operation: CallQuery::Refs { qualifier: None },
        language: None,
        ignore_case: false,
        limit,
        budget_bytes: DEFAULT_BUDGET_BYTES,
        format: BudgetFormat::Compact,
        all_candidates: false,
        snippet: false,
        strict: false,
        timeout: DEFAULT_TIMEOUT,
        limits,
    }
}

fn widget_repo(calls: usize) -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let body = "new Widget();\n".repeat(calls);
    std::fs::write(
        dir.path().join("a.cs"),
        format!(
            "namespace App; public class Widget {{}}\npublic class U {{ public void M() {{\n{body}}} }}\n"
        ),
    )?;
    index(dir.path(), &WalkLimits::default())?;
    Ok(dir)
}

#[test]
fn refs_limit_excludes_all_scanned_call_sites_from_counts() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = widget_repo(10)?;
    let report = find_calls(dir.path(), &request("Widget", 3, CallLimits::default()))?;
    let CallResults::Refs(sites) = &report.results else {
        return Err("expected refs results".into());
    };
    assert_eq!(sites.len(), 3);
    assert!(report.text_matches.is_empty());
    assert_eq!(report.total_results.count, 10);
    assert!(!report.total_results.at_least);
    assert_eq!(report.omitted_results, 7);
    Ok(())
}

#[test]
fn refs_candidate_cap_does_not_surface_capped_calls_as_text_matches()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = widget_repo(6)?;
    let limits = CallLimits {
        candidate_cap: 3,
        ..CallLimits::default()
    };
    let report = find_calls(dir.path(), &request("Widget", 20, limits))?;
    let CallResults::Refs(sites) = &report.results else {
        return Err("expected refs results".into());
    };
    assert_eq!(sites.len(), 3);
    assert!(
        report.text_matches.is_empty(),
        "capped call sites reappeared as text_matches: {}",
        report.text_matches.len()
    );
    assert!(report.truncation_reasons.contains("candidate_cap"));
    Ok(())
}
