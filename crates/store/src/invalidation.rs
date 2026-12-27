mod queries;

use crate::{ExtractionState, GenerationId, PublishedGeneration, Store, StoreError};
use rhumbly_core::{Language, RelativePath, SymbolKind};
use std::time::Duration;

/// Outcome of loading a pinned generation for invalidation planning.
#[derive(Debug)]
pub enum InvalidationSnapshotState {
    /// No published generation exists in the store.
    NotPublished,
    /// The published generation differs from the pinned generation requested.
    GenerationMismatch {
        /// Requested pinned generation.
        expected: GenerationId,
        /// Currently published generation.
        actual: GenerationId,
    },
    /// Read-only dependency facts for the pinned generation.
    Available(InvalidationSnapshot),
}

/// Read-only snapshot of files, symbols, bases, and references in a pinned generation.
#[derive(Debug)]
pub struct InvalidationSnapshot {
    /// Metadata for the pinned published generation.
    pub generation: PublishedGeneration,
    /// Published file paths in binary order, truncated if `files_truncated` is true.
    pub files: Vec<RelativePath>,
    /// True when the generation contains more than `max_files`.
    pub files_truncated: bool,
    /// True when extraction states, symbols, bases, or references exceeded `max_facts`.
    pub facts_truncated: bool,
    /// Extraction status recorded for language files in the generation.
    pub extraction_states: Vec<FileExtractionState>,
    /// Structural symbol declarations with attached base type names.
    pub symbols: Vec<FileSymbolFact>,
    /// Syntactic references emitted in the generation.
    pub references: Vec<FileReferenceFact>,
}

/// Recorded extraction state for one published path.
#[derive(Clone, Debug)]
pub struct FileExtractionState {
    /// Published workspace-relative path.
    pub path: RelativePath,
    /// Extractor language.
    pub language: Language,
    /// Completeness of the stored extraction.
    pub state: ExtractionState,
}

/// Structural symbol fact read from the pinned generation.
#[derive(Clone, Debug)]
pub struct FileSymbolFact {
    /// Published workspace-relative path.
    pub path: RelativePath,
    /// Extractor language.
    pub language: Language,
    /// Completeness of the source extraction.
    pub state: ExtractionState,
    /// Definition kind.
    pub kind: SymbolKind,
    /// Unqualified symbol name.
    pub name: String,
    /// Dot-separated enclosing container.
    pub container: Option<String>,
    /// Base, interface, or trait type names.
    pub bases: Vec<String>,
    /// C# extension receiver type hint.
    pub extension_receiver: Option<String>,
    /// Declared member or return value type hint.
    pub value_type: Option<String>,
    /// Minimum required parameter count.
    pub param_min: Option<u8>,
    /// Maximum parameter count (`None` when unbounded or unknown).
    pub param_max: Option<u8>,
    /// C# generic type parameter arity.
    pub type_arity: Option<u8>,
}

/// Syntactic reference fact read from the pinned generation.
#[derive(Clone, Debug)]
pub struct FileReferenceFact {
    /// Published workspace-relative path containing the reference.
    pub path: RelativePath,
    /// Extractor language.
    pub language: Language,
    /// Unqualified callee spelling.
    pub name: String,
    /// Dot-separated qualifier if written.
    pub qualifier: Option<String>,
    /// Syntactic type hint for an expression receiver.
    pub receiver_type: Option<String>,
    /// Encoded receiver chain or static type head.
    pub receiver_path: Option<String>,
    /// Full name of the PHP class written before `::`.
    pub receiver_class: Option<String>,
}

impl Store {
    /// Reads files, extraction states, symbols, bases, and references for one pinned generation.
    ///
    /// A statement still running when `timeout` has passed since the call began is
    /// interrupted and fails with [`StoreError::Interrupted`].
    pub fn invalidation_snapshot(
        &mut self,
        generation: GenerationId,
        current_extractor_ids: &[&str],
        max_files: usize,
        max_facts: usize,
        timeout: Duration,
    ) -> Result<InvalidationSnapshotState, StoreError> {
        queries::load_snapshot(
            self,
            generation,
            current_extractor_ids,
            max_files,
            max_facts,
            timeout,
        )
    }
}
