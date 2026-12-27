use crate::{CallSnapshot, StoreError};
use rhumbly_core::{ByteRange, language_for_path};
use rusqlite::params;

/// A syntactic fact stored for one file in a pinned generation.
pub struct ExportFact {
    pub extractor: String,
    pub range: ByteRange,
    pub name: String,
    pub kind: String,
    pub detail: ExportDetail,
}

/// The definition or call-site fields of a stored fact.
pub enum ExportDetail {
    Symbol {
        ordinal: u32,
        container: Option<String>,
    },
    Reference {
        enclosing_ordinal: Option<u32>,
    },
}

const SYMBOLS: &str = "SELECT e.extractor, s.start_byte, s.end_byte, s.name, s.kind,
        s.ordinal, s.container
     FROM content c CROSS JOIN extraction e ON e.content_id = c.id
     CROSS JOIN symbol s ON s.extraction_id = e.id
     WHERE c.hash = ?1 AND e.language = ?2
       AND e.extractor IN (SELECT value FROM json_each(?3))
       AND e.status IN ('ok', 'partial')
       AND EXISTS (SELECT 1 FROM file f WHERE f.generation_id = ?5 AND f.content_hash = c.hash)
     ORDER BY e.id, s.ordinal LIMIT ?4";

const REFERENCES: &str = "SELECT e.extractor, r.start_byte, r.end_byte, r.name, r.kind,
        r.enclosing_ordinal, NULL
     FROM content c CROSS JOIN extraction e ON e.content_id = c.id
     CROSS JOIN reference r ON r.extraction_id = e.id
     WHERE c.hash = ?1 AND e.language = ?2
       AND e.extractor IN (SELECT value FROM json_each(?3))
       AND e.status IN ('ok', 'partial')
       AND EXISTS (SELECT 1 FROM file f WHERE f.generation_id = ?5 AND f.content_hash = c.hash)
     ORDER BY e.id, r.ordinal LIMIT ?4";

impl CallSnapshot<'_> {
    /// Visits definitions, then call sites in extractor and stored ordinal order.
    /// The index selects an entry in this snapshot’s `files` slice. The visitor returns false to stop early.
    pub fn visit_export_facts(
        &self,
        file_index: usize,
        limit: usize,
        mut visit: impl FnMut(ExportFact) -> bool,
    ) -> Result<(), StoreError> {
        let Some(file) = self.files.get(file_index) else {
            return Ok(());
        };
        let Some((language, hash)) = language_for_path(&file.path).zip(file.content_hash) else {
            return Ok(());
        };
        let mut remaining = i64::try_from(limit)?;
        for (sql, definitions) in [(SYMBOLS, true), (REFERENCES, false)] {
            let mut statement = self.connection.prepare_cached(sql)?;
            let mut rows = statement.query(params![
                hash.as_bytes().as_slice(),
                language.as_str(),
                self.extractors,
                remaining,
                self.generation.id,
            ])?;
            while let Some(row) = rows.next()? {
                remaining -= 1;
                if !visit(decode(row, file.size, definitions)?) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

fn decode(row: &rusqlite::Row<'_>, size: u64, definition: bool) -> Result<ExportFact, StoreError> {
    let range = ByteRange::new(
        u64::try_from(row.get::<_, i64>(1)?)?,
        u64::try_from(row.get::<_, i64>(2)?)?,
    )?;
    if range.is_empty() || range.end() > size {
        return Err(rhumbly_core::CoreError::InvalidByteRange {
            start: range.start(),
            end: range.end(),
        }
        .into());
    }
    let detail = if definition {
        ExportDetail::Symbol {
            ordinal: row.get(5)?,
            container: row.get(6)?,
        }
    } else {
        ExportDetail::Reference {
            enclosing_ordinal: row.get(5)?,
        }
    };
    Ok(ExportFact {
        extractor: row.get(0)?,
        range,
        name: row.get(3)?,
        kind: row.get(4)?,
        detail,
    })
}
