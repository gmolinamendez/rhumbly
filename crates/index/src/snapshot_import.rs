//! Bounded versioned JSONL snapshot import and verification (FR-11, FR-12).

mod parse;
mod types;

pub use types::{
    CertaintyCounts, ImportError, RecordCounts, SNAPSHOT_SCHEMA_VERSION, SnapshotEdgeRecord,
    SnapshotFileRecord, SnapshotHeader, SnapshotImportLimits, SnapshotRecord, SnapshotSymbolRecord,
    ValidatedSnapshot,
};

use parse::{parse_and_validate_line, read_bounded_line};
use rhumbly_core::RepoId;
use std::io::{BufReader, Read};

/// Streams, validates, and summarizes a versioned JSONL snapshot scoped to `expected_repo_scope`.
///
/// Enforces byte, line, and record limits before full allocation, requires a single leading
/// `header` record matching `SNAPSHOT_SCHEMA_VERSION` and `expected_repo_scope`, validates every
/// grounding field (`RelativePath`, `ContentHash`, `ByteRange`, `Certainty`), and returns
/// deterministically sorted records ready for inspection or downstream loading.
pub fn import_snapshot_jsonl(
    reader: impl Read,
    expected_repo_scope: &RepoId,
    limits: &SnapshotImportLimits,
) -> Result<ValidatedSnapshot, ImportError> {
    let mut buffered = BufReader::new(reader);
    let mut line_buf = Vec::new();
    let mut total_bytes = 0u64;
    let mut records_seen = 0usize;
    let mut header: Option<SnapshotHeader> = None;
    let mut files = Vec::new();
    let mut symbols = Vec::new();
    let mut edges = Vec::new();
    let mut certainty_counts = CertaintyCounts::default();

    loop {
        let line_number = records_seen + 1;
        if !read_bounded_line(
            &mut buffered,
            &mut line_buf,
            &mut total_bytes,
            line_number,
            limits,
        )? {
            break;
        }
        records_seen += 1;
        if records_seen > limits.max_records {
            return Err(ImportError::TooManyRecords {
                max: limits.max_records,
            });
        }
        let record = parse_and_validate_line(&line_buf, line_number, expected_repo_scope)?;
        match record {
            SnapshotRecord::Header(parsed) => {
                if header.is_some() {
                    return Err(ImportError::DuplicateHeader { line: line_number });
                }
                header = Some(parsed);
            }
            SnapshotRecord::File(file) => {
                ensure_header(&header)?;
                files.push(file);
            }
            SnapshotRecord::Symbol(symbol) => {
                ensure_header(&header)?;
                certainty_counts.record(symbol.certainty);
                symbols.push(symbol);
            }
            SnapshotRecord::Edge(edge) => {
                ensure_header(&header)?;
                certainty_counts.record(edge.certainty);
                edges.push(edge);
            }
        }
    }

    let header = header.ok_or(ImportError::MissingHeader)?;
    sort_records(&mut files, &mut symbols, &mut edges);
    let counts = RecordCounts {
        files: files.len(),
        symbols: symbols.len(),
        edges: edges.len(),
        total: files.len() + symbols.len() + edges.len(),
    };
    Ok(ValidatedSnapshot {
        header,
        counts,
        certainty_counts,
        files,
        symbols,
        edges,
    })
}

fn ensure_header(header: &Option<SnapshotHeader>) -> Result<(), ImportError> {
    if header.is_none() {
        return Err(ImportError::MissingHeader);
    }
    Ok(())
}

fn sort_records(
    files: &mut [SnapshotFileRecord],
    symbols: &mut [SnapshotSymbolRecord],
    edges: &mut [SnapshotEdgeRecord],
) {
    files.sort_unstable_by(|left, right| {
        (&left.path, left.file_hash.as_bytes(), left.size).cmp(&(
            &right.path,
            right.file_hash.as_bytes(),
            right.size,
        ))
    });
    symbols.sort_unstable_by(|left, right| {
        (
            &left.path,
            left.byte_range.start(),
            left.byte_range.end(),
            &left.qualified_name,
            left.kind.as_str(),
            &left.extractor,
            left.certainty.as_str(),
            left.file_hash.as_bytes(),
        )
            .cmp(&(
                &right.path,
                right.byte_range.start(),
                right.byte_range.end(),
                &right.qualified_name,
                right.kind.as_str(),
                &right.extractor,
                right.certainty.as_str(),
                right.file_hash.as_bytes(),
            ))
    });
    edges.sort_unstable_by(|left, right| {
        (
            &left.source_path,
            left.byte_range.start(),
            left.byte_range.end(),
            &left.target_path,
            &left.kind,
            &left.extractor,
            left.certainty.as_str(),
        )
            .cmp(&(
                &right.source_path,
                right.byte_range.start(),
                right.byte_range.end(),
                &right.target_path,
                &right.kind,
                &right.extractor,
                right.certainty.as_str(),
            ))
    });
}
