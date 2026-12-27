use crate::{GenerationId, Store, StoreError};
use rhumbly_core::{ContentHash, RelativePath};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use std::collections::HashSet;

const MAX_OBSERVATIONS: usize = 1_000;
pub(crate) const MAX_OBSERVATIONS_PER_SNAPSHOT: usize = 200_000;

/// Outcome of an idempotent trace ingestion.
#[derive(Debug, PartialEq, Eq)]
pub struct ObservationIngest {
    /// Number of new span observations stored.
    pub recorded: usize,
    /// The same trace digest was already stored for this snapshot.
    pub already_ingested: bool,
}

/// One validated span mapping ready for storage.
pub struct ObservationInput {
    /// OTLP span identifier within the trace digest.
    pub span_id: String,
    /// Parent span identifier, when present.
    pub parent_span_id: Option<String>,
    /// Bounded span name.
    pub span_name: String,
    /// Stable source symbol key, when mapped.
    pub source_id: Option<String>,
    /// Parent span's mapped source symbol key, when mapped.
    pub target_id: Option<String>,
    /// Mapped source path, only when it belongs to the pinned snapshot.
    pub file_path: Option<RelativePath>,
    /// Pinned file hash for the mapped source.
    pub file_hash: Option<ContentHash>,
    /// Mapped half-open source range.
    pub byte_range: Option<(u64, u64)>,
    /// One-based source line from OTLP.
    pub line: Option<u32>,
    /// Mapping certainty; runtime evidence is never static or explicit.
    pub certainty: &'static str,
    /// Source extractor used for mapping.
    pub extractor: String,
    /// Span start time in Unix nanoseconds.
    pub first_seen_ns: i64,
    /// Span end time in Unix nanoseconds.
    pub last_seen_ns: i64,
    /// Number of discarded attributes or redacted values.
    pub redactions: u32,
}

/// One stored runtime observation with freshness relative to the active generation.
#[derive(Debug)]
pub struct ObservationRecord {
    /// Owning generation.
    pub snapshot_id: GenerationId,
    /// Trace filename without its directory.
    pub trace_source: String,
    /// OTLP span identifier.
    pub span_id: String,
    /// Parent OTLP span identifier.
    pub parent_span_id: Option<String>,
    /// Runtime observation kind.
    pub kind: String,
    /// Span name.
    pub span_name: String,
    /// Mapped source symbol key.
    pub source_id: Option<String>,
    /// Mapped parent symbol key.
    pub target_id: Option<String>,
    /// Mapped repository path.
    pub file_path: Option<RelativePath>,
    /// File hash used when this observation was mapped.
    pub file_hash: Option<ContentHash>,
    /// Mapped half-open source range.
    pub byte_range: Option<(u64, u64)>,
    /// One-based source line from OTLP.
    pub line: Option<u32>,
    /// Mapping certainty.
    pub certainty: String,
    /// Source extractor used for mapping.
    pub extractor: String,
    /// Revision associated with the pinned generation, when available.
    pub revision: Option<String>,
    /// Repeated span count for this trace.
    pub span_count: u32,
    /// First observed timestamp.
    pub first_seen_ns: i64,
    /// Last observed timestamp.
    pub last_seen_ns: i64,
    /// Whether the active generation no longer has the mapped file hash.
    pub stale: bool,
}

/// Bounded observation listing.
#[derive(Debug)]
pub struct ObservationList {
    /// Rows in deterministic order.
    pub observations: Vec<ObservationRecord>,
    /// Additional rows exist beyond the requested limit.
    pub truncated: bool,
}

impl Store {
    /// Adds validated observations to a retained snapshot.
    pub fn record_observations(
        &mut self,
        snapshot_id: GenerationId,
        trace_source: &str,
        trace_digest: &[u8; 32],
        observations: &[ObservationInput],
    ) -> Result<ObservationIngest, StoreError> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let published: Option<GenerationId> = tx
            .query_row(
                "SELECT generation_id FROM published WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if published != Some(snapshot_id) {
            return Err(StoreError::InactiveObservationGeneration {
                requested: snapshot_id,
                published,
            });
        }
        let already_ingested: bool = tx.query_row(
            "SELECT EXISTS(
                 SELECT 1 FROM observation
                 WHERE snapshot_id = ?1 AND trace_digest = ?2
             )",
            params![snapshot_id, trace_digest.as_slice()],
            |row| row.get(0),
        )?;
        if already_ingested {
            tx.commit()?;
            return Ok(ObservationIngest {
                recorded: 0,
                already_ingested: true,
            });
        }

        let mut seen = HashSet::new();
        let unique = observations
            .iter()
            .filter(|observation| seen.insert(observation.span_id.as_str()))
            .collect::<Vec<_>>();
        let existing: i64 = tx.query_row(
            "SELECT count(*) FROM observation WHERE snapshot_id = ?1",
            [snapshot_id],
            |row| row.get(0),
        )?;
        let total = usize::try_from(existing)?.saturating_add(unique.len());
        if total > MAX_OBSERVATIONS_PER_SNAPSHOT {
            return Err(StoreError::ObservationLimit);
        }
        let mut statement = tx.prepare_cached(
            "INSERT INTO observation (
                 snapshot_id, evidence_kind, kind, trace_source, trace_digest, span_id,
                 parent_span_id, span_name, source_id, target_id, file_path, file_hash,
                 start_byte, end_byte, line, certainty, extractor, span_count, first_seen_ns,
                 last_seen_ns, redactions
             ) VALUES (
                 ?1, 'observed_runtime', 'span', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                 ?11, ?12, ?13, ?14, ?15, 1, ?16, ?17, ?18
             )",
        )?;
        for observation in &unique {
            let (start_byte, end_byte) = match observation.byte_range {
                Some((start, end)) => (Some(i64::try_from(start)?), Some(i64::try_from(end)?)),
                None => (None, None),
            };
            statement.execute(params![
                snapshot_id,
                trace_source,
                trace_digest.as_slice(),
                observation.span_id,
                observation.parent_span_id,
                observation.span_name,
                observation.source_id,
                observation.target_id,
                observation.file_path.as_ref().map(RelativePath::as_str),
                observation.file_hash.as_ref().map(ContentHash::as_bytes),
                start_byte,
                end_byte,
                observation.line.map(i64::from),
                observation.certainty,
                observation.extractor,
                observation.first_seen_ns,
                observation.last_seen_ns,
                i64::from(observation.redactions),
            ])?;
        }
        drop(statement);
        tx.commit()?;
        Ok(ObservationIngest {
            recorded: unique.len(),
            already_ingested: false,
        })
    }

    /// Lists recent observations and marks mappings stale against the active generation.
    pub fn list_observations(&self, limit: usize) -> Result<ObservationList, StoreError> {
        let limit = limit.min(MAX_OBSERVATIONS);
        let mut statement = self.connection.prepare_cached(
            "SELECT o.snapshot_id, o.trace_source, o.span_id, o.parent_span_id, o.kind,
                    o.span_name, o.source_id, o.target_id, o.file_path, o.file_hash, o.certainty,
                    o.start_byte, o.end_byte, o.line, o.extractor, g.revision,
                    o.span_count, o.first_seen_ns, o.last_seen_ns,
                    CASE WHEN o.file_path IS NOT NULL AND (
                        o.file_hash IS NULL OR
                        active_file.path IS NULL OR active_file.content_hash IS NULL OR
                        active_file.content_hash != o.file_hash
                    ) THEN 1 ELSE 0 END
             FROM observation o
             JOIN generation g ON g.id = o.snapshot_id
             LEFT JOIN published p ON p.singleton = 1
             LEFT JOIN file active_file
               ON active_file.generation_id = p.generation_id
              AND active_file.path = o.file_path
             ORDER BY o.first_seen_ns DESC, o.id DESC
             LIMIT ?1",
        )?;
        let rows = statement.query_map([i64::try_from(limit + 1)?], |row| {
            Ok(ObservationRecord {
                snapshot_id: row.get(0)?,
                trace_source: row.get(1)?,
                span_id: row.get(2)?,
                parent_span_id: row.get(3)?,
                kind: row.get(4)?,
                span_name: row.get(5)?,
                source_id: row.get(6)?,
                target_id: row.get(7)?,
                file_path: row
                    .get::<_, Option<String>>(8)?
                    .map(RelativePath::new)
                    .transpose()
                    .map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            8,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })?,
                file_hash: row.get::<_, Option<[u8; 32]>>(9)?.map(ContentHash::new),
                certainty: row.get(10)?,
                byte_range: match (optional_u64(row, 11)?, optional_u64(row, 12)?) {
                    (Some(start), Some(end)) => Some((start, end)),
                    _ => None,
                },
                line: optional_u32(row, 13)?,
                extractor: row.get(14)?,
                revision: row.get(15)?,
                span_count: row.get(16)?,
                first_seen_ns: row.get(17)?,
                last_seen_ns: row.get(18)?,
                stale: row.get::<_, bool>(19)?,
            })
        })?;
        let mut observations = rows.collect::<Result<Vec<_>, _>>()?;
        let truncated = observations.len() > limit;
        observations.truncate(limit);
        Ok(ObservationList {
            observations,
            truncated,
        })
    }
}

fn optional_u64(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Option<u64>> {
    row.get::<_, Option<i64>>(index)?
        .map(|value| {
            u64::try_from(value).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    index,
                    rusqlite::types::Type::Integer,
                    Box::new(error),
                )
            })
        })
        .transpose()
}

fn optional_u32(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Option<u32>> {
    row.get::<_, Option<i64>>(index)?
        .map(|value| {
            u32::try_from(value).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    index,
                    rusqlite::types::Type::Integer,
                    Box::new(error),
                )
            })
        })
        .transpose()
}

#[cfg(test)]
mod tests;
