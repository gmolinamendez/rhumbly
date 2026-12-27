//! Semantic and build-input invalidation DAG and planner (FR-10).

mod classify;
mod dag;
mod graph_builder;
mod plan;

pub use classify::{
    BeforeAfterExtraction, ChangeScope, ChangedFile, ClassifiedChange, ExtractionSnapshot,
    FileChangeKind, SymbolSurface, classify_change, classify_changes, is_build_input,
    symbol_surfaces_from_extraction,
};
pub use dag::{
    InvalidationGraph, InvalidationLimits, InvalidationMode, InvalidationPlan, InvalidationReason,
    plan_invalidation,
};
pub use graph_builder::build_graph_from_snapshot;
pub use plan::plan_from_store;

use rhumbly_core::RelativePath;
use rhumbly_store::{GenerationId, StoreError};
use thiserror::Error;

/// Errors returned while classifying changes or planning invalidation from the store.
#[derive(Debug, Error)]
pub enum InvalidationError {
    /// Reading the pinned snapshot from SQLite failed.
    #[error("index store read failed during invalidation planning")]
    Store(#[from] StoreError),
    /// No published generation exists in the store.
    #[error("no published generation; run `rhumbly index`")]
    NotIndexed,
    /// The pinned generation no longer matches the currently published generation.
    #[error("pinned generation {expected} does not match published generation {actual}")]
    GenerationMismatch {
        /// Generation pinned by the caller.
        expected: GenerationId,
        /// Currently published generation in the store.
        actual: GenerationId,
    },
    /// A rename change did not include its previous repository-relative path.
    #[error("renamed path {0} is missing its previous path")]
    MissingPreviousPath(RelativePath),
}
