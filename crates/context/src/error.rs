use rhumbly_index::IndexError;
use rhumbly_search::SearchError;
use std::path::PathBuf;
use thiserror::Error;

/// Context compilation or expansion could not run.
#[derive(Debug, Error)]
pub enum ContextError {
    /// The requested tokenizer is unsupported.
    #[error("unknown tokenizer {0:?}; expected bytes or rhumbly-code-v1")]
    UnknownTokenizer(String),
    /// The serialized result has mandatory fields that exceed the token budget.
    #[error("token budget of {0} cannot fit the result envelope; raise --budget")]
    TokenBudgetTooSmall(usize),
    /// The task text is empty.
    #[error("task is empty")]
    EmptyTask,
    /// The task text is longer than [`crate::MAX_TASK_BYTES`].
    #[error("task exceeds {} bytes", crate::MAX_TASK_BYTES)]
    TaskTooLong,
    /// No identifier, path or literal survived term extraction.
    #[error("task has no searchable terms; name a symbol, path or quoted string")]
    NoTerms,
    /// The item limit is zero or above [`crate::MAX_LIMIT`].
    #[error("limit must be between 1 and {}", crate::MAX_LIMIT)]
    LimitOutOfRange,
    /// The budget is zero or above [`crate::MAX_BUDGET_BYTES`].
    #[error("budget must be between 1 and {} bytes", crate::MAX_BUDGET_BYTES)]
    BudgetOutOfRange,
    /// Strict mode refused a snapshot whose published generation changed mid-run.
    #[error("published generation changed during compilation; rerun rhumbly context")]
    GenerationChanged,
    /// Strict mode refused files that no longer match the index.
    #[error("index is stale for {0} files; run `rhumbly index`")]
    Stale(usize),
    /// There is no published generation.
    #[error("no published index; run `rhumbly index`")]
    NoPublishedIndex,
    /// The index belongs to another canonical workspace root.
    #[error(
        "index belongs to another workspace root; delete {} and run `rhumbly init`",
        rhumbly_core::simplified(.0).display()
    )]
    RootMismatch(PathBuf),
    /// The expansion handle is not a well-formed Rhumbly handle.
    #[error("malformed expansion handle: {0}")]
    MalformedHandle(&'static str),
    /// The handle names bytes the index no longer describes.
    #[error("handle invalidated: {0}; rerun rhumbly context")]
    HandleInvalidated(&'static str),
    /// A lookup against the published generation failed.
    #[error(transparent)]
    Search(#[from] SearchError),
    /// Reading the published index failed.
    #[error(transparent)]
    Index(#[from] IndexError),
}
