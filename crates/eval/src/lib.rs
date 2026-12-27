//! Development evaluation harness governed by the Rhumbly evaluation protocol.
#![forbid(unsafe_code)]

mod artifacts;
mod attempt;
mod budget;
mod corpus;
mod environment;
mod fixture;
mod generated;
mod git_metadata;
mod holdout;
mod metrics;
mod process;
mod queries;
mod reproduction;
mod results;
mod rhumbly;
mod ripgrep;
pub mod scip;
mod scratch;
mod source;
mod stats;
mod summary;
mod truth;

pub use budget::{Budget, Output, Span, pack};
pub use corpus::{CorpusOptions, FetchRecord, FetchStatus, check_corpus, fetch};
pub use generated::{TruthOptions, TruthRecord, TruthStatus, build_truth};
pub use holdout::{Suite, check_holdout};
pub use queries::{Kind, Query};
pub use results::{CorpusRun, RunOptions, ToolName, run, run_corpus};
pub use ripgrep::Ripgrep;

use std::{fs::File, io, path::Path};
use thiserror::Error;

/// Label carried by every development artifact.
pub const SIGNAL: &str = "development";
/// Required diagnostic for a development run.
pub const DEV_NOTICE: &str =
    "dev signal only — not a publishable result (see rhumbly-eval claim gate)";

/// A suite or artifact could not be processed.
#[derive(Debug, Error)]
pub enum EvalError {
    #[error("corpus fetch and truth build require --allow-network")]
    NetworkRequired,
    #[error("truth build requires --trust-tool")]
    TrustRequired,
    #[error("corpus Git operations are unsupported on this platform")]
    Unsupported,
    #[error(transparent)]
    Scip(#[from] scip::ScipError),
    #[error(transparent)]
    Process(#[from] RunFailure),
    /// Invalid suite, manifest, query, truth or artifact configuration.
    #[error("{0}")]
    Invalid(String),
    /// The held-out query digest disagrees with the committed lock.
    #[error("held-out query lock mismatch (expected {expected}, computed {actual})")]
    HoldoutMismatch {
        /// Digest in the lock.
        expected: String,
        /// Digest computed from the file.
        actual: String,
    },
    /// The held-out protocol is unavailable in this slice.
    #[error(
        "the held-out suite is empty and locked; running it requires the documented evaluation protocol"
    )]
    HoldoutUnavailable,
    /// An input or artifact could not be read or written.
    #[error("evaluation I/O: {0}")]
    Io(#[from] io::Error),
    /// A JSON input or artifact could not be decoded or encoded.
    #[error("evaluation JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// The corpus manifest could not be decoded.
    #[error("corpus manifest: {0}")]
    Manifest(#[from] toml::de::Error),
}

/// Whether a tool can meaningfully attempt a query kind.
#[derive(Debug, PartialEq, Eq)]
pub enum Support {
    /// The tool can attempt the query.
    Supported,
    /// The tool cannot attempt the query, with the reason.
    Unsupported(&'static str),
}

/// Failure of a supported attempt.
#[derive(Debug, Error)]
pub enum RunFailure {
    /// The per-query deadline passed.
    #[error("query timed out")]
    Timeout,
    /// The tool terminated abnormally.
    #[error("{0}")]
    Crash(String),
    /// The tool or its index setup returned an error.
    #[error("{0}")]
    Error(String),
}

impl From<io::Error> for RunFailure {
    fn from(error: io::Error) -> Self {
        Self::Error(error.to_string())
    }
}

/// One runner bound to the scope of the fixture being evaluated.
pub trait Tool {
    /// Stable result directory name.
    fn name(&self) -> &'static str;
    /// Recorded tool version, if available.
    fn version(&self) -> Option<&str>;
    /// Capability of the runner in the current environment.
    fn supports(&self, kind: Kind) -> Support;
    /// Runs one query and returns shared-budget output.
    fn run(&self, query: &Query, budget: Budget) -> Result<Output, RunFailure>;
}

// Evaluation data is checked in under the selected workspace, including its parent directories.
fn data_file(root: &Path, relative: &Path) -> Result<File, EvalError> {
    let path = root.canonicalize()?.join(relative);
    if path.canonicalize()? != path || !path.metadata()?.is_file() {
        return Err(EvalError::Invalid(format!(
            "evaluation input must be a local regular file: {relative:?}"
        )));
    }
    Ok(File::open(path)?)
}
