//! Types, counts, and typed errors for versioned JSONL snapshot import (FR-11, FR-12).

use rhumbly_core::{ByteRange, Certainty, ContentHash, RelativePath, RepoId, Revision, SymbolKind};
use serde::Serialize;
use std::collections::BTreeMap;
use thiserror::Error;

/// Current versioned snapshot JSONL schema version.
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

/// Maximum length of a qualified symbol name, extractor name, or edge kind.
pub(super) const MAX_QUALIFIED_NAME_BYTES: usize = 4096;
pub(super) const MAX_EXTRACTOR_BYTES: usize = 128;
pub(super) const MAX_EDGE_KIND_BYTES: usize = 64;
pub(super) const MAX_EXTRACTOR_VERSIONS: usize = 256;

/// Resource limits enforced before full allocation during snapshot import.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotImportLimits {
    /// Maximum total input bytes accepted from the reader (16 MiB default).
    pub max_input_bytes: u64,
    /// Maximum number of JSONL records (including the header) accepted (100,000 default).
    pub max_records: usize,
    /// Maximum single-line byte length excluding line ending (256 KiB default).
    pub max_line_bytes: usize,
}

impl Default for SnapshotImportLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 16 * 1024 * 1024,
            max_records: 100_000,
            max_line_bytes: 256 * 1024,
        }
    }
}

/// Verified snapshot header record (`schema_version = 1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SnapshotHeader {
    /// Snapshot schema version (must equal [`SNAPSHOT_SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// Repository scope identifier for every record in the snapshot.
    pub repo_id: RepoId,
    /// Git commit revision when the snapshot came from a Git repository.
    pub revision: Option<Revision>,
    /// Monotonic generation identifier from the exporting store.
    pub generation: u64,
    /// Extractor versions recorded when the snapshot was produced.
    pub extractor_versions: BTreeMap<String, String>,
}

/// Verified file inventory record from a snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SnapshotFileRecord {
    /// Repository-relative canonical path.
    pub path: RelativePath,
    /// BLAKE3 digest of the file contents.
    #[serde(serialize_with = "serialize_content_hash")]
    pub file_hash: ContentHash,
    /// File length in bytes.
    pub size: u64,
}

/// Verified source-grounded symbol record from a snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SnapshotSymbolRecord {
    /// Repository-relative path declaring the symbol.
    pub path: RelativePath,
    /// BLAKE3 digest of the declaring file.
    #[serde(serialize_with = "serialize_content_hash")]
    pub file_hash: ContentHash,
    /// Canonical byte range in the declaring file.
    #[serde(serialize_with = "serialize_byte_range")]
    pub byte_range: ByteRange,
    /// Fully qualified symbol name.
    pub qualified_name: String,
    /// Syntactic or semantic symbol kind.
    pub kind: SymbolKind,
    /// Extractor identifier that produced the symbol.
    pub extractor: String,
    /// Certainty class attached to the symbol.
    pub certainty: Certainty,
}

/// Verified source-grounded edge record from a snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SnapshotEdgeRecord {
    /// Repository-relative source file path.
    pub source_path: RelativePath,
    /// Repository-relative target file path.
    pub target_path: RelativePath,
    /// Canonical byte range of the evidence site in `source_path`.
    #[serde(serialize_with = "serialize_byte_range")]
    pub byte_range: ByteRange,
    /// Edge relationship kind.
    pub kind: String,
    /// Extractor identifier that produced the edge.
    pub extractor: String,
    /// Certainty class attached to the edge.
    pub certainty: Certainty,
}

/// One typed JSONL record in a versioned Rhumbly snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SnapshotRecord {
    /// Snapshot metadata header (must appear first and exactly once).
    Header(SnapshotHeader),
    /// Indexed file metadata record.
    File(SnapshotFileRecord),
    /// Grounded symbol record.
    Symbol(SnapshotSymbolRecord),
    /// Grounded relationship edge record.
    Edge(SnapshotEdgeRecord),
}

/// Counts of validated data records grouped by record kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RecordCounts {
    /// Number of `file` records.
    pub files: usize,
    /// Number of `symbol` records.
    pub symbols: usize,
    /// Number of `edge` records.
    pub edges: usize,
    /// Total data records (`files + symbols + edges`).
    pub total: usize,
}

/// Counts of symbol and edge records grouped by [`Certainty`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CertaintyCounts {
    /// Records with `verified_static` certainty.
    pub verified_static: usize,
    /// Records with `explicit` certainty.
    pub explicit: usize,
    /// Records with `inferred` certainty.
    pub inferred: usize,
    /// Records with `candidate` certainty.
    pub candidate: usize,
    /// Records with `unresolved` certainty.
    pub unresolved: usize,
}

impl CertaintyCounts {
    pub(super) fn record(&mut self, certainty: Certainty) {
        match certainty {
            Certainty::VerifiedStatic => self.verified_static += 1,
            Certainty::Explicit => self.explicit += 1,
            Certainty::Inferred => self.inferred += 1,
            Certainty::Candidate => self.candidate += 1,
            Certainty::Unresolved => self.unresolved += 1,
        }
    }
}

/// Deterministic validated snapshot summary and sorted records.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidatedSnapshot {
    /// Verified snapshot header.
    pub header: SnapshotHeader,
    /// Counts by data record kind.
    pub counts: RecordCounts,
    /// Counts by certainty across symbol and edge records.
    pub certainty_counts: CertaintyCounts,
    /// Validated file records sorted deterministically.
    pub files: Vec<SnapshotFileRecord>,
    /// Validated symbol records sorted deterministically.
    pub symbols: Vec<SnapshotSymbolRecord>,
    /// Validated edge records sorted deterministically.
    pub edges: Vec<SnapshotEdgeRecord>,
}

/// Errors produced while reading or validating a snapshot JSONL stream.
#[derive(Debug, Error)]
pub enum ImportError {
    /// Reading from the input stream failed.
    #[error("could not read snapshot stream")]
    Io(#[from] std::io::Error),
    /// Total bytes exceeded [`SnapshotImportLimits::max_input_bytes`].
    #[error("snapshot input exceeds limit of {limit} bytes")]
    InputTooLarge {
        /// Configured byte limit.
        limit: u64,
    },
    /// A line exceeded [`SnapshotImportLimits::max_line_bytes`].
    #[error("snapshot line {line} exceeds limit of {limit} bytes")]
    LineTooLarge {
        /// 1-based line number.
        line: usize,
        /// Configured line limit.
        limit: usize,
    },
    /// Total record count exceeded [`SnapshotImportLimits::max_records`].
    #[error("snapshot exceeds limit of {max} records")]
    TooManyRecords {
        /// Configured record limit.
        max: usize,
    },
    /// A line was not valid UTF-8.
    #[error("snapshot line {line} is not valid UTF-8")]
    InvalidUtf8 {
        /// 1-based line number.
        line: usize,
    },
    /// An empty or whitespace-only line appeared in the JSONL stream.
    #[error("unexpected empty line at line {line}")]
    EmptyLine {
        /// 1-based line number.
        line: usize,
    },
    /// JSON parsing failed (syntax error, trailing garbage, or unknown field).
    #[error("invalid JSON record at line {line}")]
    InvalidJson {
        /// 1-based line number.
        line: usize,
        /// Serde JSON failure details.
        #[source]
        source: serde_json::Error,
    },
    /// The snapshot did not start with a `header` record.
    #[error("missing snapshot header record")]
    MissingHeader,
    /// More than one `header` record appeared in the snapshot.
    #[error("duplicate snapshot header at line {line}")]
    DuplicateHeader {
        /// 1-based line number.
        line: usize,
    },
    /// `header.schema_version` is not supported.
    #[error("unsupported snapshot schema version {0}; expected {SNAPSHOT_SCHEMA_VERSION}")]
    UnsupportedSchemaVersion(u32),
    /// `header.repo_id` did not match the expected repository scope.
    #[error("snapshot repository scope mismatch: expected {expected}, found {actual}")]
    RepoScopeMismatch {
        /// Expected repository identifier.
        expected: RepoId,
        /// Repository identifier present in the snapshot header.
        actual: RepoId,
    },
    /// A field failed Rhumbly value or grounding validation.
    #[error("invalid {field} at line {line}: {reason}")]
    InvalidField {
        /// 1-based line number.
        line: usize,
        /// Name of the invalid field.
        field: &'static str,
        /// Validation failure reason.
        reason: String,
    },
}

#[derive(Serialize)]
struct WireByteRange {
    start: u64,
    end: u64,
}

fn serialize_content_hash<S>(hash: &ContentHash, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(&hash.to_string())
}

fn serialize_byte_range<S>(range: &ByteRange, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    WireByteRange {
        start: range.start(),
        end: range.end(),
    }
    .serialize(serializer)
}
