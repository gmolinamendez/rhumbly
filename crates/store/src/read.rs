use crate::deadline::Watchdog;
use crate::{FileRecord, FileState, GenerationId, PublishedGeneration, Store, StoreError};
use rhumbly_core::{ContentHash, RelativePath};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, types::ValueRef};
use std::time::Duration;

/// Generation metadata and sorted file records read in one database snapshot.
pub type PublishedSnapshot = (PublishedGeneration, Vec<FileRecord>);

impl Store {
    /// Claims the canonical root if unset and returns the root owned by the index.
    pub fn bind_root(&mut self, root: &str) -> Result<String, StoreError> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('canonical_root', ?1)
             ON CONFLICT(key) DO NOTHING",
            [root],
        )?;
        let root = tx.query_row(ROOT_QUERY, [], |row| row.get(0))?;
        tx.commit()?;
        Ok(root)
    }

    /// Reads the workspace root bound to this index, if initialized.
    pub fn canonical_root(&self) -> Result<Option<String>, StoreError> {
        Ok(self
            .connection
            .query_row(ROOT_QUERY, [], |row| row.get(0))
            .optional()?)
    }

    /// Pins a generation and reads at most `limit` file records matching a path predicate.
    pub fn published_matching_files(
        &mut self,
        timeout: Duration,
        limit: usize,
        matches: impl Fn(&str) -> bool,
        lookup: Option<&dyn Fn(&str) -> bool>,
    ) -> Result<Option<(PublishedSnapshot, bool)>, StoreError> {
        let started = std::time::Instant::now();
        let watchdog = Watchdog::start(&self.connection, timeout)?;
        let tx = self.connection.transaction()?;
        let Some(generation) = published(&tx)? else {
            return Ok(None);
        };
        let expired = || started.elapsed() >= timeout;
        let files = matching_files(&tx, generation.id, limit, matches, expired)?;
        let lookup_matched = if let Some(lookup) = lookup {
            !matching_files(&tx, generation.id, 1, lookup, expired)?.is_empty()
        } else {
            true
        };
        tx.commit()?;
        drop(watchdog);
        Ok(Some(((generation, files), lookup_matched)))
    }

    /// Pins the published generation while reading its metadata and file records.
    pub fn published_snapshot(&mut self) -> Result<Option<PublishedSnapshot>, StoreError> {
        let tx = self.connection.transaction()?;
        let Some(generation) = published(&tx)? else {
            return Ok(None);
        };
        let files = read_files(&tx, generation.id, generation.file_count)?;
        tx.commit()?;
        Ok(Some((generation, files)))
    }

    /// Reads up to `limit` ordered files from one published generation.
    pub fn bounded_published_snapshot(
        &mut self,
        limit: u32,
        timeout: Duration,
    ) -> Result<Option<PublishedSnapshot>, StoreError> {
        let tx = self.connection.transaction()?;
        let watchdog = crate::deadline::Watchdog::start(&tx, timeout)?;
        let Some(generation) = published(&tx)? else {
            return Ok(None);
        };
        let mut select = tx.prepare_cached(
            "SELECT path, size, mtime_ns, content_hash, file_state FROM file
             WHERE generation_id = ?1 ORDER BY path COLLATE BINARY LIMIT ?2",
        )?;
        let mut rows = select.query((generation.id, limit))?;
        let mut files = Vec::new();
        while let Some(row) = rows.next()? {
            files.push(decode_file(row)?);
        }
        if files.len() as u64 != generation.file_count.min(u64::from(limit)) {
            return Err(StoreError::FileCount(generation.id));
        }
        drop(watchdog);
        Ok(Some((generation, files)))
    }
}

pub(super) const ROOT_QUERY: &str = "SELECT value FROM meta WHERE key = 'canonical_root'";

pub(super) fn published(
    connection: &Connection,
) -> Result<Option<PublishedGeneration>, StoreError> {
    let row = connection
        .query_row(
            "SELECT g.id, g.revision, g.created_at_ms, g.file_count
             FROM published AS p JOIN generation AS g ON g.id = p.generation_id
             WHERE p.singleton = 1",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get(2)?,
                    row.get::<_, i64>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((id, revision, created_at_ms, file_count)) = row else {
        return Ok(None);
    };
    Ok(Some(PublishedGeneration {
        id,
        revision: revision.map(|value| value.parse()).transpose()?,
        created_at_ms,
        file_count: u64::try_from(file_count)?,
    }))
}

pub(super) fn read_files(
    connection: &Connection,
    generation: GenerationId,
    expected_count: u64,
) -> Result<Vec<FileRecord>, StoreError> {
    let mut select = connection.prepare_cached(FILES_QUERY)?;
    let mut rows = select.query([generation])?;
    let expected_count = usize::try_from(expected_count)?;
    let mut files = Vec::new();
    while let Some(row) = rows.next()? {
        if files.len() == expected_count {
            return Err(StoreError::FileCount(generation));
        }
        files.push(decode_file(row)?);
    }
    if files.len() != expected_count {
        return Err(StoreError::FileCount(generation));
    }
    Ok(files)
}

const FILES_QUERY: &str = "SELECT path, size, mtime_ns, content_hash, file_state
    FROM file WHERE generation_id = ?1 ORDER BY path COLLATE BINARY";

fn matching_files(
    connection: &Connection,
    generation: GenerationId,
    limit: usize,
    matches: impl Fn(&str) -> bool,
    expired: impl Fn() -> bool,
) -> Result<Vec<FileRecord>, StoreError> {
    let mut select = connection.prepare_cached(FILES_QUERY)?;
    let mut rows = select.query([generation])?;
    let mut files = Vec::new();
    while files.len() < limit
        && let Some(row) = rows.next()?
    {
        if expired() {
            return Err(StoreError::Interrupted);
        }
        let path = row.get_ref(0)?.as_str().map_err(|source| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(source),
            )
        })?;
        if matches(path) {
            files.push(decode_file(row)?);
        }
    }
    Ok(files)
}

pub(crate) fn decode_file(row: &Row<'_>) -> Result<FileRecord, StoreError> {
    let file_state = match row.get_ref(4)? {
        ValueRef::Text(b"hashed") => FileState::Hashed,
        ValueRef::Text(b"oversized") => FileState::Oversized,
        ValueRef::Text(b"unstable") => FileState::Unstable,
        _ => return Err(StoreError::InvalidFileState),
    };
    Ok(FileRecord {
        path: RelativePath::new(row.get::<_, String>(0)?)?,
        size: u64::try_from(row.get::<_, i64>(1)?)?,
        mtime_ns: row.get(2)?,
        content_hash: row.get::<_, Option<[u8; 32]>>(3)?.map(ContentHash::new),
        file_state,
    })
}
