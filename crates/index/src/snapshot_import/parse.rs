//! Bounded streaming JSONL parser and validator for snapshot import.

use super::types::{
    ImportError, MAX_EDGE_KIND_BYTES, MAX_EXTRACTOR_BYTES, MAX_EXTRACTOR_VERSIONS,
    MAX_QUALIFIED_NAME_BYTES, SNAPSHOT_SCHEMA_VERSION, SnapshotEdgeRecord, SnapshotFileRecord,
    SnapshotHeader, SnapshotImportLimits, SnapshotRecord, SnapshotSymbolRecord,
};
use rhumbly_core::{ByteRange, Certainty, ContentHash, RelativePath, RepoId, Revision, SymbolKind};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
    str::FromStr,
};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum RawSnapshotRecord {
    Header(RawHeader),
    File(RawFileRecord),
    Symbol(RawSymbolRecord),
    Edge(RawEdgeRecord),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawHeader {
    schema_version: u32,
    repo_id: String,
    #[serde(default)]
    revision: Option<String>,
    generation: u64,
    extractor_versions: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawFileRecord {
    path: String,
    file_hash: String,
    size: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawSymbolRecord {
    path: String,
    file_hash: String,
    byte_range: RawByteRange,
    qualified_name: String,
    kind: String,
    extractor: String,
    certainty: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawEdgeRecord {
    source_path: String,
    target_path: String,
    byte_range: RawByteRange,
    kind: String,
    extractor: String,
    certainty: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawByteRange {
    start: u64,
    end: u64,
}

pub(super) fn read_bounded_line<R: Read>(
    reader: &mut BufReader<R>,
    buf: &mut Vec<u8>,
    total_bytes: &mut u64,
    line_number: usize,
    limits: &SnapshotImportLimits,
) -> Result<bool, ImportError> {
    buf.clear();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            strip_trailing_cr(buf);
            return Ok(!buf.is_empty());
        }
        let newline_pos = available.iter().position(|byte| *byte == b'\n');
        let take = newline_pos.map_or(available.len(), |pos| pos + 1);
        *total_bytes = total_bytes
            .checked_add(take as u64)
            .filter(|sum| *sum <= limits.max_input_bytes)
            .ok_or(ImportError::InputTooLarge {
                limit: limits.max_input_bytes,
            })?;
        let payload_len = newline_pos.unwrap_or(take);
        let next_len = buf
            .len()
            .checked_add(payload_len)
            .filter(|len| *len <= limits.max_line_bytes)
            .ok_or(ImportError::LineTooLarge {
                line: line_number,
                limit: limits.max_line_bytes,
            })?;
        let _ = next_len;
        buf.extend_from_slice(&available[..payload_len]);
        reader.consume(take);
        if newline_pos.is_some() {
            strip_trailing_cr(buf);
            return Ok(true);
        }
    }
}

fn strip_trailing_cr(buf: &mut Vec<u8>) {
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
}

pub(super) fn parse_and_validate_line(
    line_bytes: &[u8],
    line_number: usize,
    expected_repo_scope: &RepoId,
) -> Result<SnapshotRecord, ImportError> {
    let text = std::str::from_utf8(line_bytes)
        .map_err(|_| ImportError::InvalidUtf8 { line: line_number })?;
    if text.trim().is_empty() {
        return Err(ImportError::EmptyLine { line: line_number });
    }
    let raw: RawSnapshotRecord =
        serde_json::from_str(text).map_err(|source| ImportError::InvalidJson {
            line: line_number,
            source,
        })?;
    validate_record(raw, line_number, expected_repo_scope)
}

fn validate_record(
    raw: RawSnapshotRecord,
    line: usize,
    expected_repo_scope: &RepoId,
) -> Result<SnapshotRecord, ImportError> {
    match raw {
        RawSnapshotRecord::Header(header) => Ok(SnapshotRecord::Header(validate_header(
            header,
            line,
            expected_repo_scope,
        )?)),
        RawSnapshotRecord::File(file) => Ok(SnapshotRecord::File(validate_file(file, line)?)),
        RawSnapshotRecord::Symbol(symbol) => {
            Ok(SnapshotRecord::Symbol(validate_symbol(symbol, line)?))
        }
        RawSnapshotRecord::Edge(edge) => Ok(SnapshotRecord::Edge(validate_edge(edge, line)?)),
    }
}

fn validate_header(
    raw: RawHeader,
    line: usize,
    expected_repo_scope: &RepoId,
) -> Result<SnapshotHeader, ImportError> {
    if raw.schema_version != SNAPSHOT_SCHEMA_VERSION {
        return Err(ImportError::UnsupportedSchemaVersion(raw.schema_version));
    }
    let repo_id = RepoId::new(raw.repo_id).map_err(|error| ImportError::InvalidField {
        line,
        field: "repo_id",
        reason: error.to_string(),
    })?;
    if &repo_id != expected_repo_scope {
        return Err(ImportError::RepoScopeMismatch {
            expected: expected_repo_scope.clone(),
            actual: repo_id,
        });
    }
    let revision = raw
        .revision
        .map(|value| {
            Revision::new(value).map_err(|error| ImportError::InvalidField {
                line,
                field: "revision",
                reason: error.to_string(),
            })
        })
        .transpose()?;
    validate_extractor_versions(&raw.extractor_versions, line)?;
    Ok(SnapshotHeader {
        schema_version: raw.schema_version,
        repo_id,
        revision,
        generation: raw.generation,
        extractor_versions: raw.extractor_versions,
    })
}

fn validate_extractor_versions(
    versions: &BTreeMap<String, String>,
    line: usize,
) -> Result<(), ImportError> {
    if versions.len() > MAX_EXTRACTOR_VERSIONS {
        return Err(ImportError::InvalidField {
            line,
            field: "extractor_versions",
            reason: format!("exceeds maximum of {MAX_EXTRACTOR_VERSIONS} entries"),
        });
    }
    for (extractor, version) in versions {
        validate_token(extractor, MAX_EXTRACTOR_BYTES, line, "extractor_versions")?;
        validate_token(version, MAX_EXTRACTOR_BYTES, line, "extractor_versions")?;
    }
    Ok(())
}

fn validate_file(raw: RawFileRecord, line: usize) -> Result<SnapshotFileRecord, ImportError> {
    Ok(SnapshotFileRecord {
        path: validate_path(raw.path, line, "path")?,
        file_hash: validate_hash(&raw.file_hash, line)?,
        size: raw.size,
    })
}

fn validate_symbol(raw: RawSymbolRecord, line: usize) -> Result<SnapshotSymbolRecord, ImportError> {
    validate_token(
        &raw.qualified_name,
        MAX_QUALIFIED_NAME_BYTES,
        line,
        "qualified_name",
    )?;
    validate_token(&raw.extractor, MAX_EXTRACTOR_BYTES, line, "extractor")?;
    let kind = SymbolKind::from_str(&raw.kind).map_err(|error| ImportError::InvalidField {
        line,
        field: "kind",
        reason: error.to_string(),
    })?;
    Ok(SnapshotSymbolRecord {
        path: validate_path(raw.path, line, "path")?,
        file_hash: validate_hash(&raw.file_hash, line)?,
        byte_range: validate_byte_range(raw.byte_range, line)?,
        qualified_name: raw.qualified_name,
        kind,
        extractor: raw.extractor,
        certainty: validate_certainty(&raw.certainty, line)?,
    })
}

fn validate_edge(raw: RawEdgeRecord, line: usize) -> Result<SnapshotEdgeRecord, ImportError> {
    validate_token(&raw.kind, MAX_EDGE_KIND_BYTES, line, "kind")?;
    validate_token(&raw.extractor, MAX_EXTRACTOR_BYTES, line, "extractor")?;
    Ok(SnapshotEdgeRecord {
        source_path: validate_path(raw.source_path, line, "source_path")?,
        target_path: validate_path(raw.target_path, line, "target_path")?,
        byte_range: validate_byte_range(raw.byte_range, line)?,
        kind: raw.kind,
        extractor: raw.extractor,
        certainty: validate_certainty(&raw.certainty, line)?,
    })
}

fn validate_path(
    raw: String,
    line: usize,
    field: &'static str,
) -> Result<RelativePath, ImportError> {
    if raw.contains(['\\', ':']) {
        return Err(ImportError::InvalidField {
            line,
            field,
            reason: "Windows drive or backslash path is not allowed".to_owned(),
        });
    }
    RelativePath::new(raw).map_err(|error| ImportError::InvalidField {
        line,
        field,
        reason: error.to_string(),
    })
}

fn validate_hash(raw: &str, line: usize) -> Result<ContentHash, ImportError> {
    ContentHash::from_str(raw).map_err(|error| ImportError::InvalidField {
        line,
        field: "file_hash",
        reason: error.to_string(),
    })
}

fn validate_byte_range(raw: RawByteRange, line: usize) -> Result<ByteRange, ImportError> {
    ByteRange::new(raw.start, raw.end).map_err(|error| ImportError::InvalidField {
        line,
        field: "byte_range",
        reason: error.to_string(),
    })
}

fn validate_certainty(raw: &str, line: usize) -> Result<Certainty, ImportError> {
    Certainty::from_str(raw).map_err(|error| ImportError::InvalidField {
        line,
        field: "certainty",
        reason: error.to_string(),
    })
}

fn validate_token(
    raw: &str,
    max_bytes: usize,
    line: usize,
    field: &'static str,
) -> Result<(), ImportError> {
    if raw.is_empty()
        || raw.len() > max_bytes
        || raw.bytes().any(|byte| byte == 0 || byte.is_ascii_control())
    {
        return Err(ImportError::InvalidField {
            line,
            field,
            reason: format!("must be 1..={max_bytes} bytes without control characters"),
        });
    }
    Ok(())
}
