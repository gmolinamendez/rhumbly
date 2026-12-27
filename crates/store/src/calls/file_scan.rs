use super::{
    CallSnapshot, ExtractionScan,
    rows::{decode_reference, reference_select_columns},
};
use crate::{StoreError, lookup::LANGUAGE_PREDICATE};
use rhumbly_core::{Language, RelativePath};
use rusqlite::params;

const EXTRACTION_TOTALS: &str =
    "SELECT COALESCE(SUM(e.symbol_count), 0), COALESCE(SUM(e.reference_count), 0)
     FROM file f
     CROSS JOIN content c ON c.hash = f.content_hash
     CROSS JOIN extraction e ON e.content_id = c.id
     WHERE f.generation_id = ?1
       AND e.extractor IN (SELECT value FROM json_each(?2))
       AND e.status IN ('ok', 'partial')
       AND {LANGUAGE_PREDICATE}";

impl CallSnapshot<'_> {
    /// Sums indexed symbol and reference counts across published files in this snapshot.
    pub fn extraction_totals(&self) -> Result<(u64, u64), StoreError> {
        let sql = EXTRACTION_TOTALS.replace("{LANGUAGE_PREDICATE}", LANGUAGE_PREDICATE);
        let mut statement = self.connection.prepare_cached(&sql)?;
        let (symbols, references): (i64, i64) = statement
            .query_row(params![self.generation.id, self.extractors], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
        Ok((u64::try_from(symbols)?, u64::try_from(references)?))
    }

    /// Lists syntactic references of one published path in ordinal order.
    pub fn file_references(
        &self,
        path: &RelativePath,
        language: Language,
        limit: usize,
    ) -> Result<ExtractionScan, StoreError> {
        let cols = reference_select_columns();
        let sql = format!(
            "SELECT {cols}
             FROM file f
             CROSS JOIN content c ON c.hash = f.content_hash
             CROSS JOIN extraction e ON e.content_id = c.id
             CROSS JOIN reference r ON r.extraction_id = e.id
             WHERE f.generation_id = ?1 AND f.path = ?2 AND e.language = ?3
               AND e.extractor IN (SELECT value FROM json_each(?4))
               AND e.status IN ('ok', 'partial')
             ORDER BY r.ordinal
             LIMIT ?5"
        );
        let mut statement = self.connection.prepare_cached(&sql)?;
        let mut rows = statement.query(params![
            self.generation.id,
            path.as_str(),
            language.as_str(),
            self.extractors,
            i64::try_from(limit)?,
        ])?;
        let mut scan = ExtractionScan::default();
        while let Some(row) = rows.next()? {
            match decode_reference(row) {
                Ok(reference) => scan.references.push(reference),
                Err(_) => scan.invalid += 1,
            }
        }
        Ok(scan)
    }
}

impl CallSnapshot<'_> {
    /// Whether this file has complete extraction using the current extractor.
    pub fn file_extraction_complete(
        &self,
        hash: &rhumbly_core::ContentHash,
        language: Language,
    ) -> Result<bool, StoreError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT EXISTS(
                SELECT 1 FROM content c
                CROSS JOIN extraction e ON e.content_id = c.id
                JOIN file f ON f.content_hash = c.hash
                WHERE c.hash = ?1 AND e.language = ?2
                  AND e.extractor IN (SELECT value FROM json_each(?3))
                  AND e.status = 'ok'
                  AND f.generation_id = ?4
            )",
        )?;
        Ok(statement.query_row(
            params![
                hash.as_bytes().as_slice(),
                language.as_str(),
                self.extractors,
                self.generation.id
            ],
            |row| row.get(0),
        )?)
    }
}
