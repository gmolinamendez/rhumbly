use super::CallSnapshot;
use crate::StoreError;
use rusqlite::params;

/// Ancestors of a definition within its extraction, nearest first. The definition itself is
/// depth zero.
const OWNING_TYPES: &str =
    "WITH RECURSIVE owners(ordinal, parent_ordinal, kind, name, container, depth) AS (
        SELECT ordinal, parent_ordinal, kind, name, container, 0 FROM symbol
         WHERE extraction_id = ?1 AND ordinal = ?2
           AND EXISTS (
               SELECT 1 FROM extraction e
               JOIN content c ON c.id = e.content_id
               JOIN file f ON f.content_hash = c.hash
               WHERE e.id = ?1 AND f.generation_id = ?3)
        UNION ALL
        SELECT s.ordinal, s.parent_ordinal, s.kind, s.name, s.container, o.depth + 1
          FROM owners o JOIN symbol s
            ON s.extraction_id = ?1 AND s.ordinal = o.parent_ordinal
         WHERE s.ordinal < o.ordinal AND o.depth < 256
    )
    SELECT coalesce(container || '.', '') || name FROM owners
     WHERE kind IN ('class', 'struct', 'record', 'interface', 'trait', 'impl', 'enum', 'union')
     ORDER BY depth LIMIT ?4";

impl CallSnapshot<'_> {
    /// Reads the written bases in source order for a type returned by this snapshot.
    pub fn type_bases(&self, extraction_id: i64, ordinal: u32) -> Result<Vec<String>, StoreError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT b.name FROM symbol_base b
             WHERE b.extraction_id = ?1 AND b.symbol_ordinal = ?2
               AND EXISTS (
                   SELECT 1 FROM extraction e
                   JOIN content c ON c.id = e.content_id
                   JOIN file f ON f.content_hash = c.hash
                   WHERE e.id = b.extraction_id AND f.generation_id = ?3)
             ORDER BY b.position",
        )?;
        let rows = statement
            .query_map(params![extraction_id, ordinal, self.generation.id], |row| {
                row.get(0)
            })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Finds up to `limit` owning types of a definition, nearest first, so a caller can walk
    /// outward from a nested type.
    pub fn enclosing_types(
        &self,
        extraction_id: i64,
        ordinal: u32,
        limit: u32,
    ) -> Result<Vec<String>, StoreError> {
        let mut statement = self.connection.prepare_cached(OWNING_TYPES)?;
        let rows = statement.query_map(
            params![extraction_id, ordinal, self.generation.id, limit],
            |row| row.get(0),
        )?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
