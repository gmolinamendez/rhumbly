//! One tool argument: its schema and its translation to a CLI flag.
use super::super::protocol::RpcError;
use crate::{MAX_BUDGET_BYTES, MAX_LIMIT, MAX_TIMEOUT_SECS};
use clap::Command;
use rhumbly_context as context;
use serde_json::{Map, Value, json};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Text,
    OptionalText,
    Bool,
    True,
    ByteOffset,
    Strings,
    /// Integer from 1 to `max`.
    Integer {
        max: u64,
    },
    /// String restricted to the clap value enum of the argument.
    Choice,
    Tokenizer,
    /// Array of strings restricted to the clap value enum of the argument.
    Choices,
    /// Repository-relative file path; resolved under the repository, escapes rejected.
    RepoFile,
}

pub(super) struct Arg {
    /// Property name in the tool's `inputSchema`.
    pub(super) name: &'static str,
    /// Argument id in the clap definition.
    pub(super) id: &'static str,
    /// Long flag without dashes; unused for positionals.
    flag: &'static str,
    pub(super) kind: Kind,
    pub(super) optional: bool,
}

pub(super) const fn arg(
    name: &'static str,
    id: &'static str,
    flag: &'static str,
    kind: Kind,
) -> Arg {
    Arg {
        name,
        id,
        flag,
        kind,
        optional: false,
    }
}

pub(super) const fn positional(name: &'static str) -> Arg {
    arg(name, name, "", Kind::Text)
}

pub(super) const fn optional_positional(name: &'static str) -> Arg {
    Arg {
        optional: true,
        ..arg(name, name, "", Kind::OptionalText)
    }
}

pub(super) const fn repo_file_positional(name: &'static str) -> Arg {
    Arg {
        kind: Kind::RepoFile,
        ..positional(name)
    }
}

pub(super) const KNOWLEDGE_QUERY: Arg = Arg {
    optional: true,
    ..positional("query")
};
pub(super) const ADAPTER: Arg = arg("adapter", "adapter", "adapter", Kind::Text);
pub(super) const CATEGORY: Arg = arg("category", "category", "category", Kind::Text);
pub(super) const KNOWLEDGE_KIND: Arg = arg("kind", "kind", "kind", Kind::Text);
pub(super) const PATH: Arg = arg("path", "path", "path", Kind::Text);
pub(super) const REV: Arg = arg("rev", "rev", "rev", Kind::Text);
pub(super) const CITATIONS: Arg = arg("citations", "citations", "citations", Kind::Bool);

pub(super) const SNIPPET: Arg = arg("snippet", "snippet", "snippet", Kind::Bool);
pub(super) const SOURCE: Arg = arg("source", "source", "source", Kind::Bool);
pub(super) const IGNORE_CASE: Arg = arg("ignore_case", "ignore_case", "ignore-case", Kind::Bool);
pub(super) const ALL_CANDIDATES: Arg = arg(
    "all_candidates",
    "all_candidates",
    "all-candidates",
    Kind::Bool,
);
pub(super) const LIMIT: Arg = arg(
    "limit",
    "limit",
    "limit",
    Kind::Integer {
        max: MAX_LIMIT as u64,
    },
);
pub(super) const BUDGET: Arg = arg(
    "budget",
    "budget",
    "budget",
    Kind::Integer {
        max: MAX_BUDGET_BYTES as u64,
    },
);
/// `context` and `expand` have their own, tighter bounds than the search commands.
pub(super) const CONTEXT_LIMIT: Arg = arg(
    "limit",
    "limit",
    "limit",
    Kind::Integer {
        max: context::MAX_LIMIT as u64,
    },
);
pub(super) const CONTEXT_BUDGET: Arg = arg(
    "budget",
    "budget",
    "budget",
    Kind::Integer {
        max: context::MAX_BUDGET_BYTES as u64,
    },
);
pub(super) const COVERAGE: Arg = arg("coverage", "coverage", "coverage", Kind::Bool);
pub(super) const TRACE_LIMIT: Arg = arg("limit", "limit", "limit", Kind::Integer { max: 1_000 });
pub(super) const TOKENIZER: Arg = arg("tokenizer", "tokenizer", "tokenizer", Kind::Tokenizer);
pub(super) const STRICT: Arg = arg("strict", "strict", "strict", Kind::Bool);
pub(super) const TIMEOUT: Arg = arg(
    "timeout",
    "seconds",
    "timeout",
    Kind::Integer {
        max: MAX_TIMEOUT_SECS,
    },
);
pub(super) const LEVEL: Arg = arg("level", "level", "level", Kind::Choice);
pub(super) const MATCH: Arg = arg("match", "pattern", "match", Kind::Text);
pub(super) const TIMEOUT_MS: Arg = arg(
    "timeout",
    "milliseconds",
    "timeout",
    Kind::Integer {
        max: rhumbly_search::architecture::MAX_TIMEOUT_MS,
    },
);
pub(super) const IMPLEMENTATION_TIMEOUT_MS: Arg = arg(
    "timeout",
    "timeout",
    "timeout",
    Kind::Integer {
        max: rhumbly_search::implementations::MAX_TIMEOUT_MS,
    },
);
pub(super) const QUERY_TIMEOUT: Arg = arg(
    "timeout",
    "timeout_ms",
    "timeout",
    Kind::Integer {
        max: rhumbly_search::query::MAX_TIMEOUT_MS,
    },
);
pub(super) const LANG: Arg = arg("lang", "language", "lang", Kind::Choice);
pub(super) const LANGUAGE: Arg = arg("language", "language", "language", Kind::Choice);
pub(super) const MODE: Arg = arg("mode", "mode", "mode", Kind::Choice);
pub(super) const KINDS: Arg = arg("kinds", "kinds", "kind", Kind::Choices);
pub(super) const QUALIFIER: Arg = arg("qualifier", "qualifier", "qualifier", Kind::Text);
pub(super) const AFFECTED: Arg = arg("affected", "affected", "affected", Kind::Bool);
pub(super) const ECOSYSTEM: Arg = arg("ecosystem", "ecosystem", "ecosystem", Kind::Choice);
pub(super) const UNRESOLVED: Arg = arg("unresolved", "unresolved", "unresolved", Kind::Bool);
pub(super) const BASE: Arg = arg("base", "base", "base", Kind::Text);
pub(super) const INDEX_SEMANTIC: Arg = arg("semantic", "semantic", "semantic", Kind::Bool);
pub(super) const SEMANTIC_LANGUAGES: Arg = arg(
    "semantic_languages",
    "semantic_languages",
    "semantic-languages",
    Kind::Choices,
);
pub(super) const SCIP: Arg = arg("scip", "scip", "scip", Kind::RepoFile);
pub(super) const CALLERS_DEPTH: Arg = arg(
    "depth",
    "depth",
    "depth",
    Kind::Integer {
        max: rhumbly_search::calls::MAX_CALLERS_DEPTH as u64,
    },
);
pub(super) const DEPTH: Arg = arg("depth", "depth", "depth", Kind::Integer { max: 3 });

pub(super) const GRAPH_NODE: Arg = arg("node", "node", "node", Kind::Text);
pub(super) const GRAPH_DIRECTION: Arg = arg("direction", "direction", "direction", Kind::Choice);
pub(super) const GRAPH_CERTAINTY: Arg = arg(
    "min_certainty",
    "min_certainty",
    "min-certainty",
    Kind::Choice,
);
pub(super) const GRAPH_DEPTH: Arg = arg(
    "depth",
    "depth",
    "depth",
    Kind::Integer {
        max: crate::graph::MAX_DEPTH as u64,
    },
);
pub(super) const GRAPH_LIMIT: Arg = arg(
    "limit",
    "limit",
    "limit",
    Kind::Integer {
        max: crate::graph::MAX_RESULTS as u64,
    },
);

pub(super) const MAX_DEPTH: Arg = arg(
    "max_depth",
    "max_depth",
    "max-depth",
    Kind::Integer {
        max: rhumbly_search::calls::MAX_PATH_DEPTH as u64,
    },
);
pub(super) const IMPLEMENTATION_DEPTH: Arg = arg(
    "depth",
    "depth",
    "depth",
    Kind::Integer {
        max: rhumbly_search::implementations::MAX_DEPTH as u64,
    },
);

impl Arg {
    pub(super) fn type_error(&self, expected: &str) -> RpcError {
        RpcError::invalid_params(format!("argument `{}` must be {expected}", self.name))
    }

    /// The required positional's value, which the caller places after `--`.
    pub(super) fn required_text<'a>(
        &self,
        arguments: &'a Map<String, Value>,
    ) -> Result<&'a str, RpcError> {
        arguments
            .get(self.name)
            .ok_or_else(|| {
                RpcError::invalid_params(format!("missing required argument `{}`", self.name))
            })?
            .as_str()
            .ok_or_else(|| self.type_error("a string"))
    }

    pub(super) fn push_flag(
        &self,
        repo: &Path,
        value: &Value,
        argv: &mut Vec<OsString>,
    ) -> Result<(), RpcError> {
        let flag = self.flag;
        match (self.kind, value) {
            (Kind::Bool | Kind::True, Value::Bool(enabled)) => {
                if *enabled {
                    argv.push(format!("--{flag}").into());
                }
            }
            (Kind::Bool | Kind::True, _) => return Err(self.type_error("a boolean")),
            (Kind::Integer { .. } | Kind::ByteOffset, value) => {
                let number = value
                    .as_u64()
                    .ok_or_else(|| self.type_error("a non-negative integer"))?;
                argv.push(format!("--{flag}={number}").into());
            }
            (
                Kind::Text | Kind::OptionalText | Kind::Choice | Kind::Tokenizer,
                Value::String(text),
            ) => {
                argv.push(format!("--{flag}={text}").into());
            }
            (Kind::Text | Kind::OptionalText | Kind::Choice | Kind::Tokenizer, _) => {
                return Err(self.type_error("a string"));
            }
            (Kind::Choices | Kind::Strings, Value::Array(items)) => self.push_each(items, argv)?,
            (Kind::Choices | Kind::Strings, _) => {
                return Err(self.type_error("an array of strings"));
            }
            (Kind::RepoFile, Value::String(text)) => {
                let resolved = repo_file(repo, text)
                    .ok_or_else(|| self.type_error("an existing repository-relative file path"))?;
                let mut flag_value = OsString::from(format!("--{flag}="));
                flag_value.push(resolved);
                argv.push(flag_value);
            }
            (Kind::RepoFile, _) => return Err(self.type_error("a string")),
        }
        Ok(())
    }

    fn push_each(&self, items: &[Value], argv: &mut Vec<OsString>) -> Result<(), RpcError> {
        for item in items {
            let text = item
                .as_str()
                .ok_or_else(|| self.type_error("an array of strings"))?;
            argv.push(format!("--{}={text}", self.flag).into());
        }
        Ok(())
    }

    /// The clap argument this tool argument maps to.
    pub(super) fn clap_argument<'a>(&self, command: Option<&'a Command>) -> Option<&'a clap::Arg> {
        command?
            .get_arguments()
            .find(|candidate| candidate.get_id() == self.id)
    }

    pub(super) fn schema(&self, command: Option<&Command>) -> Value {
        let clap_argument = self.clap_argument(command);
        let mut schema = match self.kind {
            Kind::Text | Kind::OptionalText | Kind::RepoFile => json!({"type": "string"}),
            Kind::Bool => json!({"type": "boolean"}),
            Kind::True => json!({"type": "boolean", "const": true}),
            Kind::ByteOffset => json!({"type": "integer", "minimum": 0, "maximum": usize::MAX}),
            Kind::Strings => json!({"type": "array", "items": {"type": "string"}}),
            Kind::Integer { max } => json!({"type": "integer", "minimum": 1, "maximum": max}),
            Kind::Choice => json!({"type": "string", "enum": possible_values(clap_argument)}),
            Kind::Tokenizer => json!({
                "type": "string",
                "enum": [context::Tokenizer::Bytes.as_str(), context::Tokenizer::RhumblyCodeV1.as_str()],
            }),
            Kind::Choices => json!({
                "type": "array",
                "items": {"type": "string", "enum": possible_values(clap_argument)},
            }),
        };
        if let Some(help) = clap_argument.and_then(|candidate| candidate.get_help()) {
            schema["description"] = json!(help.to_string());
        }
        schema
    }
}

/// Resolves `relative` under `repo`. Rejects absolute paths, `..`, and symlinks that leave the
/// repository, so a client can only point at files the repository already contains.
pub(super) fn repo_file(repo: &Path, relative: &str) -> Option<PathBuf> {
    let relative = Path::new(relative);
    let mut components = relative.components().peekable();
    components.peek()?;
    if !components.all(|component| matches!(component, Component::Normal(_))) {
        return None;
    }
    let root = repo.canonicalize().ok()?;
    let resolved = root.join(relative).canonicalize().ok()?;
    (resolved.starts_with(&root) && resolved.is_file()).then_some(resolved)
}

pub(super) fn possible_values(argument: Option<&clap::Arg>) -> Vec<String> {
    argument
        .map(|candidate| {
            candidate
                .get_possible_values()
                .iter()
                .map(|value| value.get_name().to_owned())
                .collect()
        })
        .unwrap_or_default()
}
