use crate::{GenerationId, StoreError};
use rusqlite::{Connection, OptionalExtension};

/// Prune facts whose endpoint hashes do not keep the same set of indexed paths.
pub(crate) fn retain_unchanged(
    connection: &Connection,
    generation: GenerationId,
) -> Result<(), StoreError> {
    let previous: Option<GenerationId> = connection
        .query_row("SELECT generation_id FROM published", [], |row| row.get(0))
        .optional()?;
    let Some(previous) = previous else {
        return Ok(());
    };
    let mut indexes = connection.prepare_cached("SELECT id FROM semantic_index ORDER BY id")?;
    let ids = indexes
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for index in ids {
        prune_index(connection, previous, generation, index)?;
    }
    Ok(())
}

fn prune_index(
    connection: &Connection,
    previous: GenerationId,
    generation: GenerationId,
    index: i64,
) -> Result<(), StoreError> {
    // With hash-only endpoints, a changed path must invalidate the hash even
    // if another path in the generation still has those same bytes.
    const UNCHANGED: &str = "
        SELECT content_hash FROM file WHERE generation_id = ?1 AND content_hash IS NOT NULL
        EXCEPT
        SELECT file.content_hash FROM file
        LEFT JOIN file AS peer
            ON peer.generation_id = CASE file.generation_id WHEN ?1 THEN ?2 ELSE ?1 END
            AND peer.path = file.path
        WHERE file.generation_id IN (?1, ?2)
            AND file.content_hash IS NOT NULL
            AND file.content_hash IS NOT peer.content_hash";
    let edges = connection
        .prepare_cached(&format!(
            "DELETE FROM semantic_edge WHERE index_id = ?3 AND (
                 source_file_hash NOT IN ({UNCHANGED})
                 OR (target_file_hash IS NOT NULL AND target_file_hash NOT IN ({UNCHANGED}))
             )"
        ))?
        .execute([previous, generation, index])?;
    let symbols = connection
        .prepare_cached(&format!(
            "DELETE FROM semantic_symbol WHERE index_id = ?3
             AND file_hash NOT IN ({UNCHANGED})"
        ))?
        .execute([previous, generation, index])?;
    if edges != 0 || symbols != 0 {
        connection.execute(
            "UPDATE semantic_index SET status = 'partial' WHERE id = ?1",
            [index],
        )?;
    }
    Ok(())
}
