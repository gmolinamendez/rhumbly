//! Independent caller identities supplement the common relevance schema.
use crate::{EvalError, Kind, Query, Span, data_file};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CallerTruth {
    schema: String,
    source: String,
    author: String,
    #[serde(rename = "adjudicated")]
    _adjudicated: bool,
    callers: BTreeMap<String, Vec<Caller>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Caller {
    path: String,
    start_byte: usize,
    enclosing_symbol: String,
}

impl CallerTruth {
    pub(crate) fn load(root: &Path, queries: &[Query]) -> Result<Self, EvalError> {
        let caller_queries: BTreeMap<_, _> = queries
            .iter()
            .filter(|query| query.kind == Kind::Callers && query.fixture.is_some())
            .map(|query| (query.id.as_str(), query))
            .collect();
        if caller_queries.is_empty() {
            return Ok(Self::default());
        }
        const LIMIT: usize = 64 * 1024;
        let mut text = String::new();
        data_file(root, Path::new("eval/truth/callers.toml"))?
            .take((LIMIT + 1) as u64)
            .read_to_string(&mut text)?;
        if text.len() > LIMIT {
            return Err(EvalError::Invalid(
                "caller truth exceeds its size limit".into(),
            ));
        }
        let truth: Self = toml::from_str(&text)?;
        if truth.schema != "rhumbly.eval.callers_truth.v1"
            || truth
                .callers
                .keys()
                .any(|id| !caller_queries.contains_key(id.as_str()))
        {
            return Err(EvalError::Invalid(
                "invalid caller truth schema or query identifier".into(),
            ));
        }
        if !independent(&truth.source, &truth.author) {
            return Err(EvalError::Invalid(
                "caller truth must use an independent source and author".into(),
            ));
        }
        Ok(truth)
    }

    pub(crate) fn apply(&self, query: &Query, spans: Vec<Span>) -> Result<Vec<Span>, EvalError> {
        if query.kind != Kind::Callers {
            return Ok(spans);
        }
        let callers = self.callers.get(&query.id).map_or(&[][..], Vec::as_slice);
        let expected: BTreeMap<_, _> = spans
            .iter()
            .map(|span| ((span.path.as_str(), span.start_byte), span))
            .collect();
        if expected.len() != spans.len() || expected.len() != callers.len() {
            return query.invalid("each caller truth label must identify one relevant span");
        }
        let mut locations = BTreeSet::new();
        let mut annotated = Vec::with_capacity(callers.len());
        for caller in callers {
            let location = (caller.path.as_str(), caller.start_byte);
            let Some(span) = expected.get(&location) else {
                return query.invalid("caller truth location must match a relevant span");
            };
            if caller.enclosing_symbol.trim().is_empty() || !locations.insert(location) {
                return query.invalid("caller truth requires a symbol and a unique location");
            }
            annotated.push(Span {
                enclosing_symbol: Some(caller.enclosing_symbol.clone()),
                ..(*span).clone()
            });
        }
        Ok(annotated)
    }
}

// Used for both query annotations and their caller identity supplement.
pub(crate) fn independent(source: &str, author: &str) -> bool {
    const TOOLS: &[&str] = &[
        "rustc",
        "rust-analyzer",
        "roslyn",
        "scip-dotnet",
        "scip-php",
        "scip-typescript",
        "scip-python",
        "scip-go",
        "phpstan",
        "psalm",
        "scip-rust",
    ];
    let prohibited = |text: &str| {
        let text = text.to_ascii_lowercase();
        text.contains("rhumbly") || text.contains("tree-sitter")
    };
    !author.trim().is_empty()
        && !prohibited(author)
        && !prohibited(source)
        && (source == "manual"
            || source.split_once(':').is_some_and(|(family, tool)| {
                matches!(family, "compiler" | "static") && TOOLS.contains(&tool)
            }))
}
