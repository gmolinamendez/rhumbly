use crate::{
    FileRecord, PublishedGeneration, Store, StoreError,
    read::{decode_file, published},
};
use rhumbly_core::{ContentHash, Language, RelativePath, language_for_path};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::collections::{BTreeMap, HashMap};

/// Persisted extraction status for one indexed file path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredExtractionStatus {
    /// Syntax extraction succeeded without error nodes or caps.
    Ok,
    /// Syntax extraction recovered from errors or hit a limit.
    Partial,
    /// Syntax extraction failed or violated a storage invariant.
    Failed,
    /// Syntax extraction timed out.
    Timeout,
}

/// Stored extraction summary for one path's content and active extractor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredPathExtraction {
    /// Versioned extractor identifier.
    pub extractor: String,
    /// Persisted extraction status.
    pub status: StoredExtractionStatus,
}

/// Stored file record and active-extractor status in a pinned generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredPathRecord {
    /// Published file metadata and digest.
    pub file: FileRecord,
    /// Active extractor status for the file's content, when present.
    pub extraction: Option<StoredPathExtraction>,
}

/// Pinned generation and lookup results for the requested paths.
#[derive(Debug)]
pub struct PublishedPathSnapshot {
    /// Published generation metadata.
    pub generation: PublishedGeneration,
    /// Records found for the requested paths.
    pub records: HashMap<RelativePath, StoredPathRecord>,
}

impl Store {
    /// Reads file and active-extractor records for only `paths` in one published snapshot.
    pub fn published_path_records(
        &mut self,
        paths: &[RelativePath],
        extractor_ids: &BTreeMap<Language, &str>,
    ) -> Result<Option<PublishedPathSnapshot>, StoreError> {
        let tx = self.connection.transaction()?;
        let Some(generation) = published(&tx)? else {
            return Ok(None);
        };
        let mut records = HashMap::with_capacity(paths.len());
        for path in paths {
            if let Some(file) = read_file_record(&tx, generation.id, path)? {
                let extraction = read_extraction(&tx, &file, extractor_ids)?;
                records.insert(path.clone(), StoredPathRecord { file, extraction });
            }
        }
        tx.commit()?;
        Ok(Some(PublishedPathSnapshot {
            generation,
            records,
        }))
    }

    /// Persists a `timeout` extraction row for an indexed content hash.
    pub fn record_extraction_timeout(
        &mut self,
        hash: ContentHash,
        extractor: &str,
        language: Language,
    ) -> Result<(), StoreError> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO extraction (content_id, extractor, language, status, error_nodes, symbol_count, reference_count)
             VALUES ((SELECT id FROM content WHERE hash = ?1), ?2, ?3, 'timeout', 0, 0, 0)
             ON CONFLICT(content_id, extractor) DO UPDATE SET
                 language = excluded.language,
                 status = 'timeout',
                 error_nodes = 0,
                 symbol_count = 0,
                 reference_count = 0",
            params![hash.as_bytes().as_slice(), extractor, language.as_str()],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn read_file_record(
    connection: &Connection,
    generation: crate::GenerationId,
    path: &RelativePath,
) -> Result<Option<FileRecord>, StoreError> {
    let mut statement = connection.prepare_cached(
        "SELECT path, size, mtime_ns, content_hash, file_state
         FROM file
         WHERE generation_id = ?1 AND path = ?2",
    )?;
    statement
        .query_row(params![generation, path.as_str()], |row| {
            Ok(decode_file(row))
        })
        .optional()?
        .transpose()
}

fn read_extraction(
    connection: &Connection,
    file: &FileRecord,
    extractor_ids: &BTreeMap<Language, &str>,
) -> Result<Option<StoredPathExtraction>, StoreError> {
    let Some(hash) = file.content_hash else {
        return Ok(None);
    };
    let Some(language) = language_for_path(&file.path) else {
        return Ok(None);
    };
    let Some(&extractor) = extractor_ids.get(&language) else {
        return Ok(None);
    };
    let mut statement = connection.prepare_cached(
        "SELECT e.extractor, e.status
         FROM content c
         JOIN extraction e ON e.content_id = c.id
         WHERE c.hash = ?1 AND e.extractor = ?2 AND e.language = ?3",
    )?;
    let row: Option<(String, String)> = statement
        .query_row(
            params![hash.as_bytes().as_slice(), extractor, language.as_str()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    row.map(|(extractor, status)| {
        let status = match status.as_str() {
            "ok" => StoredExtractionStatus::Ok,
            "partial" => StoredExtractionStatus::Partial,
            "failed" => StoredExtractionStatus::Failed,
            "timeout" => StoredExtractionStatus::Timeout,
            _ => return Err(StoreError::InvalidExtractionStatus),
        };
        Ok(StoredPathExtraction { extractor, status })
    })
    .transpose()
}
