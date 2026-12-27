//! Storage and lookup for imported semantic symbol dictionaries and edges.

mod read;
pub(super) mod retain;
mod write;

#[cfg(test)]
mod tests;

use crate::{CallSnapshot, Store, StoreError};
use rhumbly_core::{Certainty, ExtractionStatus, Revision};
use std::str::FromStr;

/// Relationship kind persisted in `semantic_edge`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SemanticEdgeKind {
    /// Non-definition reference to a symbol.
    Reference,
    /// Call-site edge to a callable target symbol.
    Call,
    /// Implementation edge to a trait, interface, or base member.
    Implementation,
    /// Type-definition edge from a symbol to its underlying type.
    TypeDefinition,
}

impl SemanticEdgeKind {
    /// Stable SQLite wire representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Call => "call",
            Self::Implementation => "implementation",
            Self::TypeDefinition => "type_definition",
        }
    }
}

impl FromStr for SemanticEdgeKind {
    type Err = StoreError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "reference" => Ok(Self::Reference),
            "call" => Ok(Self::Call),
            "implementation" => Ok(Self::Implementation),
            "type_definition" => Ok(Self::TypeDefinition),
            _ => Err(StoreError::InvalidSemanticEdgeKind),
        }
    }
}

/// Defined symbol (`role & 0x1`) to persist in `semantic_symbol`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SemanticSymbolInput {
    /// Canonical SCIP symbol identifier.
    pub scip_symbol: String,
    /// BLAKE3 digest of the defining file.
    pub file_hash: [u8; 32],
    /// Inclusive start byte offset of the definition.
    pub start_byte: u64,
    /// Exclusive end byte offset of the definition.
    pub end_byte: u64,
}

/// Directed semantic edge to persist in `semantic_edge`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SemanticEdgeInput {
    /// BLAKE3 digest of the source file containing the edge origin.
    pub source_file_hash: [u8; 32],
    /// Inclusive start byte offset of the origin span.
    pub source_start: u64,
    /// Exclusive end byte offset of the origin span.
    pub source_end: u64,
    /// Optional enclosing or origin SCIP symbol.
    pub source_symbol: Option<String>,
    /// Target SCIP symbol.
    pub target_symbol: String,
    /// Optional BLAKE3 digest of the target definition file.
    pub target_file_hash: Option<[u8; 32]>,
    /// Optional inclusive start byte offset of the target definition.
    pub target_start: Option<u64>,
    /// Optional exclusive end byte offset of the target definition.
    pub target_end: Option<u64>,
    /// Relationship kind.
    pub kind: SemanticEdgeKind,
    /// Evidence certainty class.
    pub certainty: Certainty,
}

/// Full semantic index payload for one extractor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SemanticIndexInput {
    /// Extractor identity (for example `"scip:rust-analyzer"`).
    pub extractor: String,
    /// Optional indexer tool name.
    pub tool_name: Option<String>,
    /// Optional indexer tool version.
    pub tool_version: Option<String>,
    /// Optional Git revision associated with the imported index.
    pub revision: Option<Revision>,
    /// Completeness status of the import.
    pub status: ExtractionStatus,
    /// Count of skipped occurrences, documents, or relationships.
    pub skipped_count: u64,
    /// Defined symbols (`role & 0x1`) to index.
    pub symbols: Vec<SemanticSymbolInput>,
    /// Semantic edges to index.
    pub edges: Vec<SemanticEdgeInput>,
}

/// Row counts persisted by [`Store::replace_semantic_index`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SemanticImportSummary {
    /// Assigned `semantic_index.id`.
    pub index_id: i64,
    /// Number of distinct SCIP symbols stored in `semantic_symbol_name`.
    pub symbol_names: usize,
    /// Number of definition rows inserted into `semantic_symbol`.
    pub symbols: usize,
    /// Number of edge rows inserted into `semantic_edge`.
    pub edges: usize,
    /// Whether an existing index for this extractor was replaced.
    pub replaced: bool,
}

/// A persisted semantic edge joined with its owning extractor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredSemanticEdge {
    /// BLAKE3 digest of the source file.
    pub source_file_hash: [u8; 32],
    /// Inclusive start byte offset in the source file.
    pub source_start: u64,
    /// Exclusive end byte offset in the source file.
    pub source_end: u64,
    /// Optional dictionary symbol ID of the source symbol.
    pub source_symbol_id: Option<i64>,
    /// Target definition file hash, when resolved within the repository.
    pub target_file_hash: Option<[u8; 32]>,
    /// Target definition inclusive start byte offset, when resolved.
    pub target_start: Option<u64>,
    /// Target definition exclusive end byte offset, when resolved.
    pub target_end: Option<u64>,
    /// Relationship kind.
    pub kind: SemanticEdgeKind,
    /// Evidence certainty class.
    pub certainty: Certainty,
    /// Owning extractor identity from `semantic_index.extractor`.
    pub extractor: String,
}

/// Summary metadata for a persisted semantic index.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredSemanticIndex {
    /// Extractor identity.
    pub extractor: String,
    /// Indexer tool name, when recorded.
    pub tool_name: Option<String>,
    /// Indexer tool version, when recorded.
    pub tool_version: Option<String>,
    /// Import timestamp in Unix milliseconds.
    pub imported_at_ms: i64,
    /// Git revision at import time, when recorded.
    pub revision: Option<Revision>,
    /// Import completeness status.
    pub status: ExtractionStatus,
    /// Number of skipped items during import.
    pub skipped_count: u64,
    /// Number of symbol names in `semantic_symbol_name`.
    pub symbol_name_count: u64,
    /// Number of definition rows in `semantic_symbol`.
    pub symbol_count: u64,
    /// Number of edge rows in `semantic_edge`.
    pub edge_count: u64,
}

impl Store {
    /// Atomically replaces all semantic index data for `input.extractor`.
    pub fn replace_semantic_index(
        &mut self,
        input: &SemanticIndexInput,
    ) -> Result<SemanticImportSummary, StoreError> {
        write::replace_semantic_index(&mut self.connection, input)
    }

    /// Returns persisted semantic edges whose target span falls inside `[def_start, def_end]` in `file_hash`.
    pub fn semantic_edges_to_target(
        &self,
        file_hash: [u8; 32],
        def_start: u64,
        def_end: u64,
        limit: usize,
    ) -> Result<Vec<StoredSemanticEdge>, StoreError> {
        read::edges_to_target(&self.connection, file_hash, def_start, def_end, limit)
    }

    /// Returns persisted semantic edges whose source span falls inside `[def_start, def_end]` in `file_hash`.
    pub fn semantic_edges_from_source(
        &self,
        file_hash: [u8; 32],
        def_start: u64,
        def_end: u64,
        limit: usize,
    ) -> Result<Vec<StoredSemanticEdge>, StoreError> {
        read::edges_from_source(&self.connection, file_hash, def_start, def_end, limit)
    }

    /// Returns metadata and row counts for all active semantic indexes.
    pub fn semantic_index_summaries(&self) -> Result<Vec<StoredSemanticIndex>, StoreError> {
        read::index_summaries(&self.connection)
    }
}

impl CallSnapshot<'_> {
    /// Identifiers of the semantic imports active in this pinned transaction.
    pub fn semantic_index_ids(&self) -> Result<Vec<i64>, StoreError> {
        let mut statement = self
            .connection()
            .prepare_cached("SELECT id FROM semantic_index ORDER BY id")?;
        Ok(statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// Returns persisted semantic edges whose target span falls inside `[def_start, def_end]` in `file_hash`.
    pub fn semantic_edges_to_target(
        &self,
        file_hash: [u8; 32],
        def_start: u64,
        def_end: u64,
        limit: usize,
    ) -> Result<Vec<StoredSemanticEdge>, StoreError> {
        read::edges_to_target(self.connection(), file_hash, def_start, def_end, limit)
    }

    /// Returns persisted semantic edges whose source span falls inside `[def_start, def_end]` in `file_hash`.
    pub fn semantic_edges_from_source(
        &self,
        file_hash: [u8; 32],
        def_start: u64,
        def_end: u64,
        limit: usize,
    ) -> Result<Vec<StoredSemanticEdge>, StoreError> {
        read::edges_from_source(self.connection(), file_hash, def_start, def_end, limit)
    }

    /// Returns metadata and row counts for all active semantic indexes.
    pub fn semantic_index_summaries(&self) -> Result<Vec<StoredSemanticIndex>, StoreError> {
        read::index_summaries(self.connection())
    }
}
