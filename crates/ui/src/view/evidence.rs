use super::MAX_EVIDENCE_BYTES;
use crate::UiError;
use rhumbly_core::{Certainty, ContentHash, Freshness, RelativePath};
use rhumbly_index::{FileRecord, FileState, PublishedState, read_published, status};
use rhumbly_workspace::{WalkLimits, open_regular_file};
use serde::Serialize;
use std::{io::Read, path::Path};

/// Validated query parameters for `/api/evidence`.
#[derive(Debug)]
pub struct EvidenceRequest {
    /// Validated repository-relative path.
    pub path: RelativePath,
    /// Inclusive byte offset.
    pub start: u32,
    /// Exclusive byte offset.
    pub end: u32,
}

/// Hash-verified snippet response returned by `/api/evidence`.
#[derive(Debug, Serialize)]
pub struct EvidenceView {
    /// Versioned response schema.
    pub schema: &'static str,
    /// Repository-relative path.
    pub path: String,
    /// Pinned generation identifier.
    pub generation: i64,
    /// Pinned Git revision.
    pub revision: Option<String>,
    /// Workspace freshness at read time.
    pub freshness: Freshness,
    /// Verified BLAKE3 digest of the file.
    pub file_hash: String,
    /// Inclusive byte offset read.
    pub start: u32,
    /// Exclusive byte offset returned (capped at `start + 4096`).
    pub end: u32,
    /// Exclusive byte offset originally requested.
    pub requested_end: u32,
    /// True if the snippet was capped to 4 KiB.
    pub truncated: bool,
    /// Grounded UTF-8 source text.
    pub snippet: String,
    /// Grounding certainty (`explicit`).
    pub certainty: Certainty,
}

/// Domain failures for `/api/evidence` mapped to HTTP status codes.
#[derive(Debug)]
pub enum EvidenceError {
    /// Path is not present in the pinned generation.
    NotFound(&'static str),
    /// Byte range exceeds file length or `start > end`.
    InvalidRange(&'static str),
    /// File was oversized or unstable at index time.
    NotHashed(&'static str),
    /// File changed on disk, is a symlink, or failed BLAKE3 verification.
    StaleOrUntrusted(&'static str),
}

/// Reads and BLAKE3-verifies a bounded source snippet from the pinned published generation.
pub fn load_evidence(
    workspace_root: &Path,
    req: &EvidenceRequest,
) -> Result<Result<EvidenceView, EvidenceError>, UiError> {
    let status_report = status(workspace_root)?;
    let state = read_published(workspace_root)?;
    let (workspace, (generation, files)) = match state {
        PublishedState::Available {
            workspace,
            snapshot,
        } => (workspace, snapshot),
        PublishedState::Unavailable(_) | PublishedState::RootMismatch { .. } => {
            return Ok(Err(EvidenceError::NotFound("no published generation")));
        }
    };
    let Ok(index) = files.binary_search_by(|file| file.path.cmp(&req.path)) else {
        return Ok(Err(EvidenceError::NotFound(
            "path not found in published generation",
        )));
    };
    let record = &files[index];
    let Some(expected_hash) = verify_hashed_record(record) else {
        return Ok(Err(EvidenceError::NotHashed(
            "file has no verified content hash in published generation",
        )));
    };
    let Some(bytes) = read_verified_bytes(&workspace.root, record, &expected_hash) else {
        return Ok(Err(EvidenceError::StaleOrUntrusted(
            "file is missing, symlinked, or modified since indexing",
        )));
    };
    let freshness = if status_report.freshness == Freshness::Stale
        || status_report.generation != Some(generation.id)
    {
        Freshness::Stale
    } else {
        Freshness::Fresh
    };
    Ok(slice_evidence(
        req,
        generation.id,
        generation.revision.as_ref().map(|r| r.as_str().to_owned()),
        freshness,
        expected_hash,
        &bytes,
    ))
}

fn verify_hashed_record(record: &FileRecord) -> Option<ContentHash> {
    match (record.file_state, record.content_hash) {
        (FileState::Hashed, Some(hash)) => Some(hash),
        _ => None,
    }
}

fn read_verified_bytes(
    root: &Path,
    record: &FileRecord,
    expected: &ContentHash,
) -> Option<Vec<u8>> {
    let limit = record.size.min(WalkLimits::default().max_file_bytes);
    let file = open_regular_file(root, &record.path).ok()??;
    let mut buffer = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut buffer)
        .ok()?;
    if u64::try_from(buffer.len()) != Ok(record.size) {
        return None;
    }
    if blake3::hash(&buffer).as_bytes() != expected.as_bytes() {
        return None;
    }
    Some(buffer)
}

fn slice_evidence(
    req: &EvidenceRequest,
    generation: i64,
    revision: Option<String>,
    freshness: Freshness,
    file_hash: ContentHash,
    bytes: &[u8],
) -> Result<EvidenceView, EvidenceError> {
    if req.start > req.end
        || usize::try_from(req.end)
            .ok()
            .is_none_or(|end| end > bytes.len())
    {
        return Err(EvidenceError::InvalidRange(
            "byte range out of bounds for indexed file",
        ));
    }
    let cap_end = req.start.saturating_add(MAX_EVIDENCE_BYTES as u32);
    let effective_end = req.end.min(cap_end);
    let truncated = effective_end < req.end;
    let start_idx = req.start as usize;
    let end_idx = effective_end as usize;
    let snippet = String::from_utf8_lossy(&bytes[start_idx..end_idx]).into_owned();
    Ok(EvidenceView {
        schema: "rhumbly.ui.evidence.v1",
        path: req.path.as_str().to_owned(),
        generation,
        revision,
        freshness,
        file_hash: file_hash.to_string(),
        start: req.start,
        end: effective_end,
        requested_end: req.end,
        truncated,
        snippet,
        certainty: Certainty::Explicit,
    })
}
