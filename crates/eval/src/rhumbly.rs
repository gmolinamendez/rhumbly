//! Direct calls to the Rhumbly engine over a temporary fixture index.
use crate::{Budget, Kind, Output, Query, RunFailure, Span, Support, Tool, pack};
use rhumbly_core::{ByteRange, RelativePath};
use rhumbly_search::{
    BudgetFormat, TruncationReason,
    calls::{CallLimits, CallQuery, CallReport, CallRequest, CallResults, find_calls},
    symbols::{SymbolRequest, find_symbols},
};
use std::{
    collections::BTreeSet,
    panic::catch_unwind,
    path::Path,
    time::{Duration, Instant},
};

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What a run evaluates: throwaway fixture snapshots or pinned corpus checkouts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Scope {
    Fixture,
    Corpus,
}

impl Scope {
    pub(crate) const fn index_timeout(self) -> Duration {
        match self {
            Self::Fixture => Duration::from_secs(30),
            Self::Corpus => Duration::from_secs(300),
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Fixture => "fixture",
            Self::Corpus => "corpus",
        }
    }
}

pub(crate) struct Rhumbly<'a>(pub(crate) &'a Path);

impl Rhumbly<'_> {
    /// Whether a published index generation already exists, so indexing starts warm.
    pub(crate) fn has_generation(&self) -> bool {
        matches!(
            rhumbly_index::read_published(self.0),
            Ok(rhumbly_index::PublishedState::Available { .. })
        )
    }

    pub(crate) fn index(&self, scope: Scope) -> Result<(), RunFailure> {
        let timeout = scope.index_timeout();
        let started = Instant::now();
        let limits = rhumbly_index::IndexLimits {
            extraction_deadline: timeout,
            ..rhumbly_index::IndexLimits::default()
        };
        let result = catch_unwind(|| rhumbly_index::index_with_limits(self.0, &limits))
            .map_err(|_| RunFailure::Crash("Rhumbly index setup panicked".into()))?;
        if started.elapsed() >= timeout {
            return Err(RunFailure::Timeout);
        }
        let report = result.map_err(engine_error)?;
        if report.unreadable > 0 || report.changed_during_index > 0 {
            return Err(RunFailure::Error(format!(
                "{} index skipped unreadable or changing source",
                scope.label()
            )));
        }
        Ok(())
    }

    fn context(&self, query: &Query, budget: Budget) -> Result<Vec<Span>, RunFailure> {
        let report = rhumbly_context::compile(
            self.0,
            &rhumbly_context::ContextRequest {
                task: query.task.clone(),
                budget_bytes: rhumbly_context::MAX_BUDGET_BYTES,
                limit: rhumbly_context::MAX_LIMIT,
                language: None,
                strict: true,
                timeout: budget.timeout,
            },
        )
        .map_err(engine_error)?;
        if report.truncation.reasons.contains(&"query_timeout") {
            return Err(RunFailure::Timeout);
        }
        report
            .items
            .into_iter()
            .map(|item| span(item.path, item.byte_range, None))
            .collect()
    }

    fn definition(&self, query: &Query, budget: Budget) -> Result<Vec<Span>, RunFailure> {
        let report = find_symbols(
            self.0,
            &SymbolRequest {
                query: query.target().to_owned(),
                kinds: Vec::new(),
                language: None,
                ignore_case: false,
                limit: rhumbly_search::MAX_LIMIT,
                budget_bytes: rhumbly_search::MAX_BUDGET_BYTES,
                format: BudgetFormat::Json,
                strict: true,
                timeout: budget.timeout,
            },
        )
        .map_err(engine_error)?;
        if report.truncation.reason == Some(TruncationReason::QueryTimeout) {
            return Err(RunFailure::Timeout);
        }
        report
            .results
            .into_iter()
            .map(|item| span(item.path, item.byte_range, None))
            .collect()
    }

    fn calls(&self, query: &Query, budget: Budget) -> Result<Output, RunFailure> {
        let report = find_calls(
            self.0,
            &CallRequest {
                query: query.target().to_owned(),
                operation: CallQuery::Callers { depth: 1 },
                language: None,
                ignore_case: false,
                limit: rhumbly_search::MAX_LIMIT,
                budget_bytes: rhumbly_search::MAX_BUDGET_BYTES,
                format: BudgetFormat::Json,
                all_candidates: true,
                snippet: false,
                strict: true,
                timeout: budget.timeout,
                limits: CallLimits::default(),
            },
        )
        .map_err(engine_error)?;
        pack_calls(report, query.kind, budget)
    }
}

impl Tool for Rhumbly<'_> {
    fn name(&self) -> &'static str {
        "rhumbly"
    }

    fn version(&self) -> Option<&str> {
        Some(VERSION)
    }

    fn supports(&self, _: Kind) -> Support {
        Support::Supported
    }

    fn run(&self, query: &Query, budget: Budget) -> Result<Output, RunFailure> {
        catch_unwind(|| match query.kind {
            Kind::Context => self.context(query, budget).map(|spans| pack(spans, budget)),
            Kind::Definition => self
                .definition(query, budget)
                .map(|spans| pack(spans, budget)),
            Kind::Callers | Kind::CallSites => self.calls(query, budget),
        })
        .map_err(|_| RunFailure::Crash("Rhumbly query panicked".into()))?
    }
}

fn pack_calls(report: CallReport, kind: Kind, budget: Budget) -> Result<Output, RunFailure> {
    if report.truncation_reasons.contains("query_timeout") {
        return Err(RunFailure::Timeout);
    }
    let CallResults::Callers(groups) = report.results else {
        return Err(RunFailure::Error(
            "engine returned the wrong call result kind".into(),
        ));
    };

    let call_sites = matches!(kind, Kind::CallSites);
    let mut seen = BTreeSet::new();
    let mut spans = Vec::new();
    for link in groups.into_iter().flat_map(|group| group.links) {
        let site = link.site;
        let found = if call_sites {
            span(site.path, site.name_range, None)?
        } else {
            span(
                site.path,
                site.range,
                site.enclosing.map(|symbol| symbol.qualified_name),
            )?
        };
        if !call_sites || seen.insert((found.path.clone(), found.start_byte, found.end_byte)) {
            spans.push(found);
        }
    }
    let mut output = pack(spans, budget);
    output.truncation_reasons = report.truncation_reasons;
    Ok(output)
}

fn span(
    path: RelativePath,
    range: ByteRange,
    enclosing_symbol: Option<String>,
) -> Result<Span, RunFailure> {
    Ok(Span {
        path: path.to_string(),
        start_byte: usize::try_from(range.start()).map_err(engine_error)?,
        end_byte: usize::try_from(range.end()).map_err(engine_error)?,
        enclosing_symbol,
    })
}

fn engine_error(error: impl std::fmt::Display) -> RunFailure {
    RunFailure::Error(error.to_string())
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::{Rhumbly, Scope};
    use crate::{Budget, Query, Tool};
    use std::time::Duration;

    #[test]
    fn an_index_is_warm_only_after_a_generation_was_published() {
        let directory = tempfile::tempdir().expect("create workspace");
        let root = directory.path().canonicalize().expect("canonical root");
        std::fs::write(root.join("lib.rs"), "pub fn sample() {}\n").expect("write source");
        let rhumbly = Rhumbly(&root);

        assert!(!rhumbly.has_generation());
        rhumbly.index(Scope::Corpus).expect("index workspace");
        assert!(rhumbly.has_generation());
    }

    #[test]
    fn call_site_queries_return_deduplicated_callee_identifier_spans() {
        let directory = tempfile::tempdir().expect("create workspace");
        let root = directory.path().canonicalize().expect("canonical root");
        let source =
            "fn callee() {}\nfn first() { callee(); }\nfn second() { callee(); callee(); }\n";
        std::fs::write(root.join("lib.rs"), source).expect("write source");
        let rhumbly = Rhumbly(&root);
        rhumbly.index(Scope::Corpus).expect("index workspace");
        let query: Query = serde_json::from_value(serde_json::json!({
            "id": "sample", "suite": "dev", "fixture": "sample",
            "task": "Find the direct call sites of callee", "kind": "call_sites", "target": "callee",
            "relevant": [{"path": "lib.rs", "start_byte": 0, "end_byte": 2, "grade": 2}],
            "truth": {"source": "manual", "author": "tester", "adjudicated": false},
            "tags": []
        }))
        .expect("parse query");
        query.validate().expect("valid call-site query");
        let budget = Budget {
            bytes: 1024,
            timeout: Duration::from_secs(10),
        };

        let output = rhumbly.run(&query, budget).expect("run call-site query");
        assert!(
            serde_json::to_value(&output)
                .expect("serialize output")
                .get("truncation_reasons")
                .is_none()
        );

        let found: Vec<_> = output
            .spans
            .iter()
            .map(|span| (span.start_byte, span.end_byte))
            .collect();
        let expected: Vec<_> = source
            .match_indices("callee();")
            .map(|(start, _)| (start, start + "callee".len()))
            .collect();
        assert_eq!(found, expected);
    }
}
