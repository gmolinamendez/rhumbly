use super::{
    CANDIDATE_FAN_OUT_LIMIT, ContentHash, FACT_LIMIT, GenerationEdge, GenerationId, StoreError,
    params,
};
use std::collections::HashMap;

pub(super) fn read_candidate_edges(
    connection: &rusqlite::Connection,
    generation: GenerationId,
    revision: Option<&str>,
    compare_to: Option<GenerationId>,
) -> Result<(Vec<GenerationEdge>, bool, bool), StoreError> {
    let sql = format!(
        "WITH changed_paths AS MATERIALIZED (
             SELECT f.generation_id, f.path, f.content_hash
             FROM file f
             LEFT JOIN file peer ON peer.generation_id = CASE f.generation_id WHEN ?1 THEN ?3 ELSE ?1 END
                AND peer.path = f.path
             WHERE f.generation_id IN (?1, ?3)
               AND (peer.path IS NULL OR f.content_hash IS NOT peer.content_hash)
         ), changed_names AS MATERIALIZED (
             SELECT DISTINCT e.language, s.name COLLATE BINARY AS name
             FROM changed_paths f
             JOIN content c ON c.hash = f.content_hash
             JOIN extraction e ON e.content_id = c.id
             JOIN symbol s ON s.extraction_id = e.id
         ), sites AS MATERIALIZED (
             SELECT sf.path, sf.content_hash, e.extractor, e.language, e.id,
                    r.ordinal, r.enclosing_ordinal, r.name, r.start_byte, r.end_byte
             FROM file sf
             JOIN content c ON c.hash = sf.content_hash
             JOIN extraction e ON e.content_id = c.id
             JOIN reference r ON r.extraction_id = e.id AND r.kind = 'call'
             LEFT JOIN changed_paths changed ON changed.generation_id = ?1 AND changed.path = sf.path
             LEFT JOIN changed_names affected ON affected.language = e.language
                AND affected.name = r.name COLLATE BINARY
             WHERE sf.generation_id = ?1 AND e.status IN ('ok', 'partial')
               AND (?3 IS NULL OR changed.path IS NOT NULL OR affected.name IS NOT NULL)
         ), names AS MATERIALIZED (
             SELECT DISTINCT language, name COLLATE BINARY AS name FROM sites
         ), targets AS MATERIALIZED (
             SELECT names.language, names.name, f.path, f.content_hash,
                    s.extraction_id, s.ordinal, s.start_byte, s.end_byte,
                    row_number() OVER (
                        PARTITION BY names.language, names.name
                        ORDER BY f.path COLLATE BINARY, s.start_byte, s.ordinal, s.extraction_id
                    ) AS rank
             FROM names
             CROSS JOIN symbol s INDEXED BY symbol_by_name
             JOIN extraction e ON e.id = s.extraction_id AND e.language = names.language
                AND e.status IN ('ok', 'partial')
             JOIN content c ON c.id = e.content_id
             JOIN file f ON f.generation_id = ?1 AND f.content_hash = c.hash
             WHERE s.name = names.name COLLATE NOCASE AND s.name = names.name COLLATE BINARY
         )
         SELECT sites.path, sites.content_hash, sites.extractor, source.name,
                sites.start_byte, sites.end_byte, sites.name, targets.path, targets.content_hash,
                targets.start_byte, targets.end_byte, sites.id, sites.ordinal
         FROM sites
         JOIN targets ON targets.language = sites.language AND targets.name = sites.name COLLATE BINARY
                     AND targets.rank <= {CANDIDATE_FAN_OUT_LIMIT}
         LEFT JOIN symbol source ON source.extraction_id = sites.id AND source.ordinal = sites.enclosing_ordinal
         ORDER BY sites.path COLLATE BINARY, sites.start_byte, sites.name, targets.rank
         LIMIT ?2"
    );
    let mut statement = connection.prepare_cached(&sql)?;
    let limit = i64::try_from(FACT_LIMIT)?;
    let mut rows = statement.query(params![generation, limit, compare_to])?;
    let mut edges = Vec::new();
    let mut fan_out = HashMap::<(String, i64, i64), usize>::new();
    let mut fan_out_capped = false;
    while let Some(row) = rows.next()? {
        let source_hash: [u8; 32] = row.get(1)?;
        let target_hash: [u8; 32] = row.get(8)?;
        let reference = (
            row.get::<_, String>(0)?,
            row.get::<_, i64>(11)?,
            row.get::<_, i64>(12)?,
        );
        let targets = fan_out.entry(reference).or_default();
        *targets += 1;
        fan_out_capped |= *targets >= CANDIDATE_FAN_OUT_LIMIT;
        edges.push(GenerationEdge {
            source_path: row.get(0)?,
            source_file_hash: ContentHash::new(source_hash).to_string(),
            revision: revision.map(str::to_owned),
            extractor: row.get(2)?,
            source_symbol: row.get(3)?,
            source_start: u64::try_from(row.get::<_, i64>(4)?)?,
            source_end: u64::try_from(row.get::<_, i64>(5)?)?,
            kind: "calls".to_owned(),
            target_symbol: row.get(6)?,
            target_path: row.get(7)?,
            target_file_hash: Some(ContentHash::new(target_hash).to_string()),
            target_start: Some(u64::try_from(row.get::<_, i64>(9)?)?),
            target_end: Some(u64::try_from(row.get::<_, i64>(10)?)?),
            certainty: "candidate".to_owned(),
        });
    }
    let truncated = edges.len() == FACT_LIMIT || fan_out_capped;
    edges.truncate(FACT_LIMIT - 1);
    Ok((edges, truncated, fan_out_capped))
}
