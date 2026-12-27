//! Versioned query inputs and validation of independent labels.
use crate::{EvalError, Suite, data_file, truth::independent};
use rhumbly_core::RelativePath;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Read},
    path::Path,
};

const SCHEMA: &str = "rhumbly.eval.query.v1";
const MAX_QUERY_FILE_BYTES: u64 = 256 * 1024;
const MAX_DEV_QUERIES: usize = 64;

fn schema() -> String {
    SCHEMA.to_owned()
}

/// Retrieval task being scored.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Context retrieval.
    Context,
    /// Ranked definition lookup.
    Definition,
    /// Direct callers of a symbol.
    Callers,
    /// Static references to a method, scored as call sites.
    CallSites,
}

impl Kind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Context => "context",
            Self::Definition => "definition",
            Self::Callers => "callers",
            Self::CallSites => "call_sites",
        }
    }
}

/// One query and its independently annotated truth.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    #[serde(default = "schema")]
    schema: String,
    pub(crate) id: String,
    pub(crate) suite: Suite,
    pub(crate) fixture: Option<String>,
    pub(crate) repo: Option<String>,
    pub(crate) task: String,
    pub(crate) kind: Kind,
    pub(crate) target: Option<String>,
    pub(crate) relevant: Vec<Relevant>,
    truth: Truth,
    pub(crate) tags: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Relevant {
    pub(crate) path: String,
    pub(crate) start_byte: Option<usize>,
    pub(crate) end_byte: Option<usize>,
    pub(crate) grade: u8,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Truth {
    source: String,
    author: String,
    adjudicated: bool,
}

impl Query {
    pub(crate) fn generated(
        repo: &str,
        kind: Kind,
        ordinal: usize,
        target: String,
        relevant: Vec<Relevant>,
        tool: &str,
        version: &str,
    ) -> Self {
        let mut tags = vec!["generated".into(), "scip".into()];
        let (slug, task) = if kind == Kind::CallSites {
            tags.push("references-as-calls".into());
            ("calls", "Find the direct call sites of")
        } else {
            if relevant.len() > 1 {
                tags.push("multiple-definitions".into());
            }
            ("def", "Locate the definition of")
        };
        Self {
            schema: schema(),
            id: format!("{repo}-{slug}-{ordinal:03}"),
            suite: Suite::Dev,
            fixture: None,
            repo: Some(repo.into()),
            task: format!("{task} {target}"),
            kind,
            target: Some(target),
            relevant,
            truth: Truth {
                source: format!("static:{tool}"),
                author: format!("{tool} {version}"),
                adjudicated: false,
            },
            tags,
        }
    }

    /// Checks the input shape and independent truth contract before evaluation.
    pub fn validate(&self) -> Result<(), EvalError> {
        if self.schema != SCHEMA || !valid_id(&self.id) {
            return self.invalid("invalid query schema or identifier");
        }
        match (&self.fixture, &self.repo) {
            (Some(fixture), None) if valid_id(fixture) => {}
            (None, Some(repo)) if valid_id(repo) => {}
            _ => return self.invalid("expected exactly one valid fixture or repo identifier"),
        }
        if self.task.trim().is_empty() || self.task.len() > rhumbly_context::MAX_TASK_BYTES {
            return self.invalid("task is empty or exceeds the engine limit");
        }
        if self.kind != Kind::Context
            && self
                .target
                .as_deref()
                .is_none_or(|target| target.trim().is_empty())
        {
            return self.invalid("definition, callers and call-site queries require a target");
        }
        if !independent(&self.truth.source, &self.truth.author) {
            return self.invalid("truth source must be independent of Rhumbly and have an author");
        }
        for label in &self.relevant {
            if !label.valid() {
                return self.invalid("invalid relevance path, byte range or grade");
            }
        }
        Ok(())
    }

    pub(crate) fn scope(&self) -> &str {
        self.fixture
            .as_deref()
            .or(self.repo.as_deref())
            .unwrap_or_default()
    }

    pub(crate) fn target(&self) -> &str {
        self.target.as_deref().unwrap_or_default()
    }

    pub(crate) fn invalid<T>(&self, reason: &str) -> Result<T, EvalError> {
        Err(EvalError::Invalid(format!("query {:?}: {reason}", self.id)))
    }
}

impl Relevant {
    fn valid(&self) -> bool {
        let valid_range = match (self.start_byte, self.end_byte) {
            (Some(start), Some(end)) => start < end,
            _ => true,
        };
        RelativePath::new(&self.path).is_ok() && matches!(self.grade, 1 | 2) && valid_range
    }
}

pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// Resolves only the development query path under the selected workspace.
pub(crate) struct DevSuitePath<'a>(&'a Path);

impl<'a> DevSuitePath<'a> {
    pub(crate) fn under(root: &'a Path) -> Self {
        Self(root)
    }

    fn open(&self) -> Result<std::fs::File, EvalError> {
        data_file(self.0, Path::new("eval/queries/dev.jsonl"))
    }
}

pub(crate) fn load_dev(path: DevSuitePath<'_>) -> Result<Vec<Query>, EvalError> {
    let file = path.open()?;
    if file.metadata()?.len() > MAX_QUERY_FILE_BYTES {
        return Err(EvalError::Invalid(
            "development query file exceeds its size limit".into(),
        ));
    }
    let mut ids = BTreeSet::new();
    let mut queries = Vec::new();
    for (index, line) in BufReader::new(file.take(MAX_QUERY_FILE_BYTES + 1))
        .lines()
        .enumerate()
    {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let query: Query = serde_json::from_str(&line).map_err(|error| {
            EvalError::Invalid(format!("development query line {}: {error}", index + 1))
        })?;
        query.validate()?;
        if query.suite != Suite::Dev || !ids.insert(query.id.clone()) {
            return query.invalid("expected a unique development query");
        }
        if queries.len() == MAX_DEV_QUERIES {
            return Err(EvalError::Invalid(
                "development suite exceeds its query limit".into(),
            ));
        }
        queries.push(query);
    }
    if queries.is_empty() {
        return Err(EvalError::Invalid("development suite is empty".into()));
    }
    Ok(queries)
}
