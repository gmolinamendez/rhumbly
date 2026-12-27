use super::{CallSnapshot, REFERENCE_PROJECTION, ReferenceRow, ReferenceScan};
use crate::{FileRecord, StoreError, lookup::PublishedPath};
use rhumbly_core::language_for_path;
use rusqlite::params;

impl CallSnapshot<'_> {
    /// Reads enclosed call sites for a pinned file, in extractor and ordinal order.
    pub fn file_calls(&self, file: &FileRecord, limit: usize) -> Result<ReferenceScan, StoreError> {
        let mut scan = ReferenceScan::default();
        let (Some(hash), Some(language)) = (file.content_hash, language_for_path(&file.path))
        else {
            return Ok(scan);
        };
        let path = PublishedPath {
            path: file.path.clone(),
            hash,
        };
        let sql = format!(
            "WITH picked AS (
                SELECT r.*, e.extractor, e.language, e.status
                FROM content c
                CROSS JOIN extraction e ON e.content_id = c.id
                CROSS JOIN reference r ON r.extraction_id = e.id
                WHERE c.hash = ?1 AND e.language = ?2 AND r.enclosing_ordinal IS NOT NULL
                  AND e.status IN ('ok', 'partial')
                  AND e.extractor IN (SELECT value FROM json_each(?3))
                  AND EXISTS (
                      SELECT 1 FROM file f WHERE f.generation_id = ?5 AND f.content_hash = c.hash)
                ORDER BY e.id, r.ordinal LIMIT ?4)
            {REFERENCE_PROJECTION}
            ORDER BY p.extraction_id, p.ordinal"
        );
        let mut statement = self.connection.prepare_cached(&sql)?;
        let mut rows = statement.query(params![
            hash.as_bytes(),
            language.as_str(),
            self.extractors,
            i64::try_from(limit)?,
            self.generation.id
        ])?;
        while let Some(row) = rows.next()? {
            scan.examined += 1;
            match ReferenceRow::decode(row) {
                Ok(decoded) => scan.sites.push(decoded.at(&path)),
                Err(_) => scan.invalid += 1,
            }
        }
        scan.cap_hit = scan.examined == limit;
        Ok(scan)
    }
}
