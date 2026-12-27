use super::CallSnapshot;
use crate::{StoreError, lookup::LANGUAGE_PREDICATE};
use rhumbly_core::{ByteRange, Certainty, ContentHash, Language, RelativePath, language_for_path};
use rusqlite::params;

/// An import tied to the file and extractor in a pinned generation.
pub struct StoredImport {
    /// Repository-relative importing file.
    pub path: RelativePath,
    /// Hash of the source bytes.
    pub file_hash: ContentHash,
    /// Versioned extractor.
    pub extractor: String,
    /// Source language.
    pub language: Language,
    /// Normalized module specifier.
    pub target: String,
    /// Explicit local alias, if any.
    pub alias: Option<String>,
    /// Source bytes establishing the import.
    pub range: ByteRange,
    /// Certainty of the written import.
    pub certainty: Certainty,
}

impl CallSnapshot<'_> {
    /// Streams at most `limit` current imports in file and source order. Stop by returning
    /// false from the visitor.
    pub fn visit_imports<E: From<StoreError>>(
        &self,
        limit: usize,
        mut visit: impl FnMut(StoredImport) -> Result<bool, E>,
    ) -> Result<(), E> {
        let sql = VISIT_IMPORTS.replace("{LANGUAGE_PREDICATE}", LANGUAGE_PREDICATE);
        let mut statement = self
            .connection
            .prepare_cached(&sql)
            .map_err(StoreError::from)?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut rows = statement
            .query(params![self.generation.id, self.extractors, limit])
            .map_err(StoreError::from)?;
        while let Some(row) = rows.next().map_err(StoreError::from)? {
            if let Some(import) = decode(row)?
                && !visit(import)?
            {
                break;
            }
        }
        Ok(())
    }
}

/// Parameters: `?1` generation, `?2` extractor JSON array, `?3` row limit.
const VISIT_IMPORTS: &str = "SELECT f.path, i.file_hash, i.extractor, e.language, i.target,
        i.alias, i.start_byte, i.end_byte, i.certainty
     FROM file f
     CROSS JOIN import_fact i ON i.file_hash = f.content_hash
     CROSS JOIN extraction e ON e.content_id = i.content_id AND e.extractor = i.extractor
     WHERE f.generation_id = ?1
       AND i.extractor IN (SELECT value FROM json_each(?2))
       AND e.status IN ('ok', 'partial')
       AND {LANGUAGE_PREDICATE}
     ORDER BY f.path, i.extractor, i.start_byte, i.end_byte, i.target
     LIMIT ?3";

fn decode(row: &rusqlite::Row<'_>) -> Result<Option<StoredImport>, StoreError> {
    let path = RelativePath::new(row.get::<_, String>(0)?)?;
    let Some(language) = language_for_path(&path) else {
        return Ok(None);
    };
    if row.get::<_, String>(3)? != language.as_str() {
        return Ok(None);
    }
    Ok(Some(StoredImport {
        path,
        file_hash: ContentHash::new(row.get(1)?),
        extractor: row.get(2)?,
        language,
        target: row.get(4)?,
        alias: row.get(5)?,
        range: ByteRange::new(
            u64::try_from(row.get::<_, i64>(6)?)?,
            u64::try_from(row.get::<_, i64>(7)?)?,
        )?,
        certainty: row.get::<_, String>(8)?.parse()?,
    }))
}
