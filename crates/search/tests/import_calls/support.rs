use crate::common::indexed;
use rhumbly_core::{Certainty, Language};
use rhumbly_search::{
    BudgetFormat, DEFAULT_BUDGET_BYTES, DEFAULT_TIMEOUT,
    calls::{
        CallLimits, CallQuery, CallReport, CallRequest, CallResults, Callee, CallerGroup,
        CandidateTarget, find_calls,
    },
};
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub enum Expected<'a> {
    Imported { path: &'a str, target: &'a str },
    Candidates(&'a [(&'a str, &'a str)]),
}

pub struct Case<'a> {
    pub label: &'a str,
    pub files: &'a [(&'a str, &'a str)],
    pub call_file: &'a str,
    pub caller: Option<&'a str>,
    pub callee: &'a str,
    pub expected: Expected<'a>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Link {
    pub path: String,
    pub target: String,
    pub certainty: u8,
    pub resolution: &'static str,
    pub resolver: String,
}

impl Link {
    pub fn from_target(target: &CandidateTarget) -> Self {
        Self {
            path: target.definition.path.as_str().to_owned(),
            target: target.definition.qualified_name.clone(),
            certainty: target.certainty.strength(),
            resolution: target.resolution,
            resolver: target.resolver.as_ref().to_owned(),
        }
    }

    fn expected(expected: Expected<'_>) -> Vec<Self> {
        let mut links = match expected {
            Expected::Imported { path, target } => vec![Self {
                path: path.to_owned(),
                target: target.to_owned(),
                certainty: Certainty::Inferred.strength(),
                resolution: "imported",
                resolver: "rhumbly.import/1".to_owned(),
            }],
            Expected::Candidates(rows) => rows
                .iter()
                .map(|(path, target)| Self {
                    path: (*path).to_owned(),
                    target: (*target).to_owned(),
                    certainty: Certainty::Candidate.strength(),
                    resolution: "name_match",
                    resolver: "rhumbly.namematch/1".to_owned(),
                })
                .collect(),
        };
        links.sort();
        links
    }
}

pub fn run_cases(cases: &[Case<'_>]) {
    let mut failures = Vec::new();
    for case in cases {
        if let Err(message) = check_case(case) {
            failures.push(format!("[{}] {message}", case.label));
        }
    }
    assert!(
        failures.is_empty(),
        "{} import-call cases failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn check_case(case: &Case<'_>) -> Result<(), String> {
    let files: Vec<(&str, &[u8])> = case
        .files
        .iter()
        .map(|(path, source)| (*path, source.as_bytes()))
        .collect();
    let workspace = indexed(&files);
    check_case_in(workspace.path(), case)
}

pub fn check_case_in(root: &Path, case: &Case<'_>) -> Result<(), String> {
    let expected = Link::expected(case.expected);
    let name_range = match case.caller {
        Some(enclosing) => check_callees(root, case, enclosing, &expected)?,
        None => top_level_site(root, case)?,
    };
    check_callers(root, case, name_range, &expected)
}

fn check_callees(
    root: &Path,
    case: &Case<'_>,
    enclosing: &str,
    expected: &[Link],
) -> Result<rhumbly_core::ByteRange, String> {
    let report = query_report(root, enclosing, CallQuery::Callees, None);
    let matching: Vec<&Callee> = callees(&report.results)
        .iter()
        .filter(|call| call.site.path.as_str() == case.call_file && call.site.name == case.callee)
        .collect();
    if matching.len() != 1 {
        return Err(format!(
            "expected 1 callee site for {enclosing} -> {} in {}, got {}",
            case.callee,
            case.call_file,
            matching.len()
        ));
    }
    let call = matching[0];
    let mut actual: Vec<Link> = call.targets.iter().map(Link::from_target).collect();
    actual.sort();
    if actual != expected {
        return Err(format!(
            "callees mismatch:\n  expected: {expected:?}\n  actual:   {actual:?}"
        ));
    }
    Ok(call.site.name_range)
}

fn top_level_site(root: &Path, case: &Case<'_>) -> Result<rhumbly_core::ByteRange, String> {
    let report = query_report(root, case.callee, CallQuery::Refs { qualifier: None }, None);
    let CallResults::Refs(sites) = report.results else {
        return Err("expected refs results".to_owned());
    };
    let matching: Vec<_> = sites
        .iter()
        .filter(|site| site.path.as_str() == case.call_file && site.enclosing.is_none())
        .collect();
    if matching.len() != 1 {
        return Err(format!(
            "expected 1 top-level ref for {} in {}, got {}",
            case.callee,
            case.call_file,
            matching.len()
        ));
    }
    Ok(matching[0].name_range)
}

fn check_callers(
    root: &Path,
    case: &Case<'_>,
    name_range: rhumbly_core::ByteRange,
    expected: &[Link],
) -> Result<(), String> {
    let report = query_report(root, case.callee, CallQuery::Callers { depth: 1 }, None);
    let mut actual: Vec<Link> = callers(&report.results)
        .iter()
        .flat_map(|group| &group.links)
        .filter(|link| {
            link.site.path.as_str() == case.call_file && link.site.name_range == name_range
        })
        .map(|link| Link::from_target(&link.target))
        .collect();
    actual.sort();
    if actual != expected {
        return Err(format!(
            "callers mismatch:\n  expected: {expected:?}\n  actual:   {actual:?}"
        ));
    }
    Ok(())
}

pub fn query_report(
    root: &Path,
    name: &str,
    operation: CallQuery,
    language: Option<Language>,
) -> CallReport {
    find_calls(
        root,
        &CallRequest {
            query: name.to_owned(),
            operation,
            language,
            ignore_case: false,
            limit: 50,
            budget_bytes: DEFAULT_BUDGET_BYTES,
            format: BudgetFormat::Compact,
            all_candidates: true,
            snippet: false,
            strict: false,
            timeout: DEFAULT_TIMEOUT,
            limits: CallLimits::default(),
        },
    )
    .expect("call query")
}

pub fn callees(results: &CallResults) -> &[Callee] {
    match results {
        CallResults::Callees(items) => items,
        _ => unreachable!("expected callees"),
    }
}

pub fn callers(results: &CallResults) -> &[CallerGroup] {
    match results {
        CallResults::Callers(items) => items,
        _ => unreachable!("expected callers"),
    }
}
