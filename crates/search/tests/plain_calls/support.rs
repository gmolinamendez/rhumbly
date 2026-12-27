use crate::common::indexed;
use rhumbly_core::Certainty;
use rhumbly_search::{
    BudgetFormat, DEFAULT_BUDGET_BYTES, DEFAULT_TIMEOUT,
    calls::{
        CallLimits, CallQuery, CallRequest, CallResults, Callee, CallerGroup, CandidateTarget,
        find_calls,
    },
};
use std::path::Path;

#[derive(Clone, Copy, Debug)]
pub enum Expected<'a> {
    SameFile { path: &'a str, target: &'a str },
    SamePackage { path: &'a str, target: &'a str },
    Imported { path: &'a str, target: &'a str },
    Candidates(&'a [(&'a str, &'a str)]),
    OwnType { path: &'a str, target: &'a str },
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
struct Link {
    path: String,
    target: String,
    certainty: u8,
    resolution: &'static str,
    resolver: String,
}

impl Link {
    fn from_target(target: &CandidateTarget) -> Self {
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
            Expected::SameFile { path, target } => vec![Self {
                path: path.to_owned(),
                target: target.to_owned(),
                certainty: Certainty::Inferred.strength(),
                resolution: "same_file",
                resolver: "rhumbly.plaincall/1".to_owned(),
            }],
            Expected::SamePackage { path, target } => vec![Self {
                path: path.to_owned(),
                target: target.to_owned(),
                certainty: Certainty::Inferred.strength(),
                resolution: "same_package",
                resolver: "rhumbly.plaincall/1".to_owned(),
            }],
            Expected::Imported { path, target } => vec![Self {
                path: path.to_owned(),
                target: target.to_owned(),
                certainty: Certainty::Inferred.strength(),
                resolution: "imported",
                resolver: "rhumbly.import/1".to_owned(),
            }],
            Expected::OwnType { path, target } => vec![Self {
                path: path.to_owned(),
                target: target.to_owned(),
                certainty: Certainty::Inferred.strength(),
                resolution: "own_type",
                resolver: "rhumbly.owntype/2".to_owned(),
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
        "{} plain-call cases failed:\n{}",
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
    let ignore_case = case.call_file.ends_with(".php");
    let expected = Link::expected(case.expected);
    let name_range = match case.caller {
        Some(enclosing) => {
            check_callees(workspace.path(), case, enclosing, ignore_case, &expected)?
        }
        None => top_level_site(workspace.path(), case, ignore_case)?,
    };
    check_callers(workspace.path(), case, ignore_case, name_range, &expected)
}

fn check_callees(
    root: &Path,
    case: &Case<'_>,
    enclosing: &str,
    ignore_case: bool,
    expected: &[Link],
) -> Result<rhumbly_core::ByteRange, String> {
    let results = query(root, enclosing, CallQuery::Callees, ignore_case);
    let matching: Vec<&Callee> = callees(&results)
        .iter()
        .filter(|call| {
            call.site.path.as_str() == case.call_file
                && names_match(&call.site.name, case.callee, ignore_case)
        })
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

fn top_level_site(
    root: &Path,
    case: &Case<'_>,
    ignore_case: bool,
) -> Result<rhumbly_core::ByteRange, String> {
    let results = query(
        root,
        case.callee,
        CallQuery::Refs { qualifier: None },
        ignore_case,
    );
    let CallResults::Refs(sites) = results else {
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
    ignore_case: bool,
    name_range: rhumbly_core::ByteRange,
    expected: &[Link],
) -> Result<(), String> {
    let results = query(
        root,
        case.callee,
        CallQuery::Callers { depth: 1 },
        ignore_case,
    );
    let mut actual: Vec<Link> = callers(&results)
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

fn names_match(left: &str, right: &str, ignore_case: bool) -> bool {
    left == right || ignore_case && left.eq_ignore_ascii_case(right)
}

pub fn query(root: &Path, name: &str, operation: CallQuery, ignore_case: bool) -> CallResults {
    find_calls(
        root,
        &CallRequest {
            query: name.to_owned(),
            operation,
            language: None,
            ignore_case,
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
    .expect("query indexed calls")
    .results
}

pub fn callees(results: &CallResults) -> &[Callee] {
    match results {
        CallResults::Callees(callees) => callees,
        _ => &[],
    }
}

pub fn callers(results: &CallResults) -> &[CallerGroup] {
    match results {
        CallResults::Callers(groups) => groups,
        _ => &[],
    }
}
