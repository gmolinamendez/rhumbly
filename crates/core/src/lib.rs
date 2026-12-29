//! Validated Rhumbly values independent of storage and I/O.
#![forbid(unsafe_code)]

mod extraction;
mod extraction_counts;
mod paths;
mod receiver_path;
mod references;
mod symbols;
mod text;
mod values;

pub use extraction::{
    ANY_EXTENSION_RECEIVER, ExtractedImport, ExtractedImportName, ExtractedSymbol, Extraction,
    ExtractionStatus, Language, MAX_BASES_PER_TYPE, MAX_IMPORT_NAMES, MAX_SYMBOL_BASES,
    UnknownLanguage, language_for_path, rust_impl_name,
};
pub use extraction_counts::ExtractionCounts;
pub use paths::{
    serialize_simplified, serialize_simplified_option, simplified, without_verbatim_prefix,
};
pub use receiver_path::{
    GLOBAL_MARKER, MAX_PATH_MEMBERS, MAX_TYPE_ARITY, PathHead, PathMember, ReceiverPath,
    awaited_value_type, split_arity, split_global, valid_class_name, valid_type_hint,
    valid_value_type, with_arity, with_global,
};
pub use references::{ExtractedReference, MAX_REFERENCES, PlainScope, ReceiverKind, ReferenceKind};
pub use symbols::SymbolKind;
pub use text::needs_terminal_escape;

pub use values::{ByteRange, ContentHash, MAX_REPO_ID_BYTES, RelativePath, RepoId, Revision};

use serde::Serialize;
use std::str::FromStr;
use thiserror::Error;

/// A value violates the Rhumbly data contract.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CoreError {
    /// The symbol kind is unknown.
    #[error("invalid symbol kind")]
    InvalidSymbolKind,
    /// The reference kind is unknown.
    #[error("invalid reference kind")]
    InvalidReferenceKind,
    /// The call receiver kind is unknown.
    #[error("invalid call receiver kind")]
    InvalidReceiverKind,
    /// The plain-call scope label is unknown.
    #[error("invalid plain-call scope")]
    InvalidPlainScope,
    /// The certainty label is unknown.
    #[error("invalid certainty label")]
    InvalidCertainty,
    /// The range ends before it starts.
    #[error("byte range start {start} exceeds end {end}")]
    InvalidByteRange {
        /// Inclusive start offset.
        start: u64,
        /// Exclusive end offset.
        end: u64,
    },
    /// The digest is not exactly 64 hexadecimal characters.
    #[error("invalid BLAKE3 digest")]
    InvalidContentHash,
    /// The object ID is not a 40- or 64-character hexadecimal string.
    #[error("invalid Git revision")]
    InvalidRevision,
    /// The path is not canonical and relative.
    #[error("invalid repository-relative path")]
    InvalidRelativePath,
    /// The repository identifier violates format or length constraints.
    #[error("invalid repository identifier")]
    InvalidRepoId,
}

/// Evidence attached to a relationship.
///
/// Ordered weakest-to-strongest (`Unresolved < Candidate < Inferred < Explicit < VerifiedStatic`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Certainty {
    /// Verified by static analysis.
    VerifiedStatic,
    /// Explicitly declared in source or configuration.
    Explicit,
    /// Inferred from evidence.
    Inferred,
    /// A possible target.
    Candidate,
    /// No target was established.
    Unresolved,
}

impl Certainty {
    /// Numeric strength rank from weakest (`0`) to strongest (`4`).
    pub const fn strength(self) -> u8 {
        match self {
            Self::Unresolved => 0,
            Self::Candidate => 1,
            Self::Inferred => 2,
            Self::Explicit => 3,
            Self::VerifiedStatic => 4,
        }
    }

    /// Returns `true` when `self` is at least as strong as `minimum`.
    pub const fn at_least(self, minimum: Self) -> bool {
        self.strength() >= minimum.strength()
    }

    /// Returns the stable wire label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VerifiedStatic => "verified_static",
            Self::Explicit => "explicit",
            Self::Inferred => "inferred",
            Self::Candidate => "candidate",
            Self::Unresolved => "unresolved",
        }
    }
}

impl PartialOrd for Certainty {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Certainty {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.strength().cmp(&other.strength())
    }
}

impl FromStr for Certainty {
    type Err = CoreError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "verified_static" => Ok(Self::VerifiedStatic),
            "explicit" => Ok(Self::Explicit),
            "inferred" => Ok(Self::Inferred),
            "candidate" => Ok(Self::Candidate),
            "unresolved" => Ok(Self::Unresolved),
            _ => Err(CoreError::InvalidCertainty),
        }
    }
}

/// How current an index is against its workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    /// The generation matches the workspace.
    Fresh,
    /// The index has incomplete coverage.
    Partial,
    /// The generation differs from the workspace.
    Stale,
    /// No published generation is available.
    Unavailable,
}

impl Freshness {
    /// Returns the stable wire label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fresh => "fresh",
            Self::Partial => "partial",
            Self::Stale => "stale",
            Self::Unavailable => "unavailable",
        }
    }
}
