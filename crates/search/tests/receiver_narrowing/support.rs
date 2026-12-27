use rhumbly_core::{Certainty, Language};
use rhumbly_search::{
    BudgetFormat, DEFAULT_BUDGET_BYTES, DEFAULT_TIMEOUT,
    calls::{
        CallLimits, CallQuery, CallReport, CallRequest, CallResults, Callee, CallerGroup,
        CandidateTarget, find_calls,
    },
};
use std::path::Path;

pub fn query(root: &Path, name: &str, operation: CallQuery, ignore_case: bool) -> CallResults {
    query_with_limits(root, name, operation, ignore_case, CallLimits::default()).results
}

pub fn report(root: &Path, name: &str, operation: CallQuery) -> CallReport {
    query_with_limits(root, name, operation, false, CallLimits::default())
}

fn query_with_limits(
    root: &Path,
    name: &str,
    operation: CallQuery,
    ignore_case: bool,
    limits: CallLimits,
) -> CallReport {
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
            limits,
        },
    )
    .expect("query indexed calls")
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link<'a> {
    pub target: &'a str,
    pub certainty: Certainty,
    pub resolution: &'static str,
    pub resolver: &'a str,
}

impl<'a> Link<'a> {
    pub fn from_target(target: &'a CandidateTarget) -> Self {
        Self {
            target: target.definition.qualified_name.as_str(),
            certainty: target.certainty,
            resolution: target.resolution,
            resolver: target.resolver.as_ref(),
        }
    }

    pub fn rust_own_type(target: &'a str) -> Self {
        Self {
            target,
            certainty: Certainty::Inferred,
            resolution: "own_type",
            resolver: "rhumbly.owntype/1",
        }
    }

    pub fn own_type(target: &'a str) -> Self {
        Self {
            resolver: "rhumbly.owntype/2",
            ..Self::rust_own_type(target)
        }
    }

    pub fn receiver_type(target: &'a str) -> Self {
        Self {
            resolver: "rhumbly.receivertype/2",
            ..Self::rust_receiver_type(target)
        }
    }

    pub fn receiver_chain(target: &'a str) -> Self {
        Self {
            resolver: "rhumbly.receivertype/3",
            ..Self::receiver_type(target)
        }
    }

    pub const fn candidate(target: &'a str) -> Self {
        Self {
            target,
            certainty: Certainty::Candidate,
            resolution: "name_match",
            resolver: "rhumbly.namematch/1",
        }
    }

    pub fn macro_call(target: &'a str) -> Self {
        Self {
            target,
            certainty: Certainty::Inferred,
            resolution: "macro",
            resolver: "rhumbly.macro/1",
        }
    }

    pub const fn same_file(target: &'a str) -> Self {
        Self {
            target,
            certainty: Certainty::Inferred,
            resolution: "same_file",
            resolver: "rhumbly.plaincall/1",
        }
    }

    pub fn rust_receiver_type(target: &'a str) -> Self {
        Self {
            target,
            certainty: Certainty::Inferred,
            resolution: "receiver_type",
            resolver: "rhumbly.receivertype/1",
        }
    }
}

pub fn assert_links(
    root: &Path,
    enclosing: &str,
    called_name: &str,
    name_count: usize,
    expected: &[Link<'_>],
) {
    assert_links_with_limits(
        root,
        enclosing,
        called_name,
        name_count,
        expected,
        CallLimits::default(),
    );
}

pub fn assert_links_with_limits(
    root: &Path,
    enclosing: &str,
    called_name: &str,
    name_count: usize,
    expected: &[Link<'_>],
    limits: CallLimits,
) -> [CallReport; 2] {
    let callee_report = query_with_limits(root, enclosing, CallQuery::Callees, false, limits);
    let calls: Vec<_> = callees(&callee_report.results)
        .iter()
        .filter(|callee| callee.site.name == called_name)
        .collect();
    assert_eq!(calls.len(), 1, "{enclosing} → {called_name}");
    let call = calls[0];
    assert_eq!(call.total.count, name_count, "{enclosing} → {called_name}");
    // Unresolved means no indexed definition; narrowing that removes them all is reported apart.
    assert_eq!(
        call.unresolved,
        name_count == 0,
        "{enclosing} → {called_name}"
    );
    if expected.is_empty() {
        assert_eq!(call.targets_excluded_narrowing, name_count);
    }
    let mut actual: Vec<_> = call.targets.iter().map(Link::from_target).collect();
    actual.sort_unstable_by_key(|link| link.target);
    assert_eq!(actual, expected, "callees of {enclosing} → {called_name}");

    let caller_report = query_with_limits(
        root,
        called_name,
        CallQuery::Callers { depth: 1 },
        call.site.language == Language::Php,
        limits,
    );
    let mut actual: Vec<_> = callers(&caller_report.results)
        .iter()
        .flat_map(|group| &group.links)
        .filter(|link| {
            link.site.name_range == call.site.name_range && link.site.path == call.site.path
        })
        .map(|link| {
            assert_eq!(
                link.ambiguity.count, name_count,
                "{enclosing} → {called_name}"
            );
            Link::from_target(&link.target)
        })
        .collect();
    actual.sort_unstable_by_key(|link| link.target);
    assert_eq!(
        actual, expected,
        "callers of {called_name} from {enclosing}"
    );
    [callee_report, caller_report]
}
