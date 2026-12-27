use super::{SemanticEdgeKind, StoredSemanticEdge, StoredSemanticIndex};
use crate::StoreError;
use rhumbly_core::{Certainty, ExtractionStatus, Revision};
use rusqlite::{Connection, Row, params};
use std::str::FromStr;

const EDGE_COLUMNS: &str = "e.source_file_hash, e.source_start, e.source_end, e.source_symbol_id,
    e.target_file_hash, e.target_start, e.target_end, e.kind, e.certainty, si.extractor";

pub(super) fn edges_to_target(
    connection: &Connection,
    file_hash: [u8; 32],
    def_start: u64,
    def_end: u64,
    limit: usize,
) -> Result<Vec<StoredSemanticEdge>, StoreError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT {EDGE_COLUMNS}
         FROM semantic_edge e
         JOIN semantic_index si ON si.id = e.index_id
         WHERE e.target_file_hash = ?1
           AND EXISTS (
               SELECT 1 FROM file f JOIN published p ON p.generation_id = f.generation_id
               WHERE f.content_hash = e.target_file_hash)
           AND EXISTS (
               SELECT 1 FROM file f JOIN published p ON p.generation_id = f.generation_id
               WHERE f.content_hash = e.source_file_hash)
           AND e.target_start >= ?2
           AND e.target_start < ?3
           AND e.target_end <= ?3
         ORDER BY e.source_file_hash, e.source_start, e.source_end, e.kind, si.extractor, e.ordinal
         LIMIT ?4"
    );
    query_edges(connection, &sql, file_hash, def_start, def_end, limit)
}

pub(super) fn edges_from_source(
    connection: &Connection,
    file_hash: [u8; 32],
    def_start: u64,
    def_end: u64,
    limit: usize,
) -> Result<Vec<StoredSemanticEdge>, StoreError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT {EDGE_COLUMNS}
         FROM semantic_edge e
         JOIN semantic_index si ON si.id = e.index_id
         WHERE e.source_file_hash = ?1
           AND EXISTS (
               SELECT 1 FROM file f JOIN published p ON p.generation_id = f.generation_id
               WHERE f.content_hash = e.source_file_hash)
           AND (
               e.target_file_hash IS NULL OR EXISTS (
                   SELECT 1 FROM file f JOIN published p ON p.generation_id = f.generation_id
                   WHERE f.content_hash = e.target_file_hash))
           AND e.source_start >= ?2
           AND e.source_start < ?3
           AND e.source_end <= ?3
         ORDER BY e.source_start, e.source_end, e.kind, si.extractor, e.ordinal
         LIMIT ?4"
    );
    query_edges(connection, &sql, file_hash, def_start, def_end, limit)
}

fn query_edges(
    connection: &Connection,
    sql: &str,
    file_hash: [u8; 32],
    def_start: u64,
    def_end: u64,
    limit: usize,
) -> Result<Vec<StoredSemanticEdge>, StoreError> {
    let mut stmt = connection.prepare_cached(sql)?;
    let mut rows = stmt.query(params![
        file_hash.as_slice(),
        i64::try_from(def_start)?,
        i64::try_from(def_end)?,
        i64::try_from(limit)?,
    ])?;
    let mut edges = Vec::new();
    while let Some(row) = rows.next()? {
        edges.push(decode_edge(row)?);
    }
    Ok(edges)
}

fn decode_edge(row: &Row<'_>) -> Result<StoredSemanticEdge, StoreError> {
    let source_start = u64::try_from(row.get::<_, i64>(1)?)?;
    let source_end = u64::try_from(row.get::<_, i64>(2)?)?;
    let target_start = row
        .get::<_, Option<i64>>(5)?
        .map(u64::try_from)
        .transpose()?;
    let target_end = row
        .get::<_, Option<i64>>(6)?
        .map(u64::try_from)
        .transpose()?;
    let kind = SemanticEdgeKind::from_str(&row.get::<_, String>(7)?)?;
    let certainty = Certainty::from_str(&row.get::<_, String>(8)?)?;
    Ok(StoredSemanticEdge {
        source_file_hash: row.get(0)?,
        source_start,
        source_end,
        source_symbol_id: row.get(3)?,
        target_file_hash: row.get(4)?,
        target_start,
        target_end,
        kind,
        certainty,
        extractor: row.get(9)?,
    })
}

pub(super) fn index_summaries(
    connection: &Connection,
) -> Result<Vec<StoredSemanticIndex>, StoreError> {
    let active = active_index_predicate();
    let sql = format!(
        "SELECT si.extractor, si.tool_name, si.tool_version, si.imported_at_ms,
                si.revision, si.status, si.skipped_count,
                (SELECT count(*) FROM semantic_symbol_name ssn WHERE ssn.index_id = si.id
                    AND (EXISTS (
                        SELECT 1 FROM semantic_symbol ss
                        JOIN file f ON f.content_hash = ss.file_hash
                        JOIN published p ON p.generation_id = f.generation_id
                        WHERE ss.index_id = ssn.index_id AND ss.symbol_id = ssn.symbol_id)
                    OR EXISTS (
                        SELECT 1 FROM semantic_edge se
                        JOIN file sf ON sf.content_hash = se.source_file_hash
                        JOIN published p ON p.generation_id = sf.generation_id
                        WHERE se.index_id = ssn.index_id
                          AND (se.source_symbol_id = ssn.symbol_id
                               OR se.target_symbol_id = ssn.symbol_id)
                          AND (se.target_file_hash IS NULL OR EXISTS (
                              SELECT 1 FROM file tf
                              JOIN published tp ON tp.generation_id = tf.generation_id
                              WHERE tf.content_hash = se.target_file_hash))))),
                (SELECT count(*) FROM semantic_symbol ss WHERE ss.index_id = si.id
                    AND EXISTS (
                        SELECT 1 FROM file f JOIN published p ON p.generation_id = f.generation_id
                        WHERE f.content_hash = ss.file_hash)),
                (SELECT count(*) FROM semantic_edge se WHERE se.index_id = si.id
                    AND EXISTS (
                        SELECT 1 FROM file f JOIN published p ON p.generation_id = f.generation_id
                        WHERE f.content_hash = se.source_file_hash)
                    AND (se.target_file_hash IS NULL OR EXISTS (
                        SELECT 1 FROM file f JOIN published p ON p.generation_id = f.generation_id
                        WHERE f.content_hash = se.target_file_hash)))
         FROM semantic_index si
         WHERE {active}
         ORDER BY si.extractor"
    );
    let mut stmt = connection.prepare_cached(&sql)?;
    let mut rows = stmt.query([])?;
    let mut summaries = Vec::new();
    while let Some(row) = rows.next()? {
        summaries.push(decode_summary(row)?);
    }

    Ok(summaries)
}

pub(super) fn active_index_predicate() -> &'static str {
    "EXISTS (
        SELECT 1 FROM semantic_symbol ss
        JOIN file f ON f.content_hash = ss.file_hash
        JOIN published p ON p.generation_id = f.generation_id
        WHERE ss.index_id = si.id)
     OR EXISTS (
        SELECT 1 FROM semantic_edge se
        JOIN file f ON f.content_hash = se.source_file_hash
        JOIN published p ON p.generation_id = f.generation_id
        WHERE se.index_id = si.id
          AND (se.target_file_hash IS NULL OR EXISTS (
              SELECT 1 FROM file tf
              JOIN published tp ON tp.generation_id = tf.generation_id
              WHERE tf.content_hash = se.target_file_hash)))"
}

fn decode_summary(row: &Row<'_>) -> Result<StoredSemanticIndex, StoreError> {
    let revision = row
        .get::<_, Option<String>>(4)?
        .map(Revision::new)
        .transpose()?;
    let status = match row.get::<_, String>(5)?.as_str() {
        "ok" => ExtractionStatus::Ok,
        "partial" => ExtractionStatus::Partial,
        _ => return Err(StoreError::InvalidExtractionStatus),
    };
    Ok(StoredSemanticIndex {
        extractor: row.get(0)?,
        tool_name: row.get(1)?,
        tool_version: row.get(2)?,
        imported_at_ms: row.get(3)?,
        revision,
        status,
        skipped_count: u64::try_from(row.get::<_, i64>(6)?)?,
        symbol_name_count: u64::try_from(row.get::<_, i64>(7)?)?,
        symbol_count: u64::try_from(row.get::<_, i64>(8)?)?,
        edge_count: u64::try_from(row.get::<_, i64>(9)?)?,
    })
}
