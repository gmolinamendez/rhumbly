use crate::{Store, StoreError, import_names, reference_write, symbol_bases};
use rhumbly_core::{
    ContentHash, ExtractedImport, ExtractedImportName, ExtractedReference, ExtractedSymbol,
    Extraction, ExtractionStatus, Language,
};
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use std::collections::HashSet;

/// A content hash and the versioned extractor that produced its facts.
pub type CacheKey = (ContentHash, String);

/// Outcome persisted for a content/extractor pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExtractionState {
    /// Complete extraction.
    Ok,
    /// Extraction with incomplete coverage.
    Partial,
    /// Extraction failed or violated a storage invariant.
    Failed,
}

impl ExtractionState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }
}

/// Parser-independent outcome supplied by the indexer.
pub enum ExtractionOutcome {
    /// An extraction that returned definitions or an empty result.
    Ok(Extraction),
    /// Extraction could not complete.
    Failed,
}

/// Extraction whose shape has been checked before publication.
pub struct CachedExtraction {
    hash: ContentHash,
    language: Language,
    extractor: String,
    state: ExtractionState,
    error_nodes: u32,
    symbols: Vec<ExtractedSymbol>,
    references: Vec<ExtractedReference>,
    imports: Vec<ExtractedImport>,
    import_names: Vec<ExtractedImportName>,
    import_names_complete: bool,
    skipped_references: u32,
    skipped_symbols: u32,
}

impl CachedExtraction {
    /// Validates extraction data and records failures as empty cache entries.
    pub fn new(
        hash: ContentHash,
        extractor: String,
        language: Language,
        source_len: usize,
        outcome: ExtractionOutcome,
    ) -> Self {
        let mut cached = Self {
            hash,
            language,
            extractor,
            state: ExtractionState::Failed,
            error_nodes: 0,
            symbols: Vec::new(),
            references: Vec::new(),
            imports: Vec::new(),
            import_names: Vec::new(),
            import_names_complete: false,
            skipped_references: 0,
            skipped_symbols: 0,
        };
        if let ExtractionOutcome::Ok(extraction) = outcome
            && valid(&extraction, source_len)
        {
            cached.state = match extraction.status {
                ExtractionStatus::Ok => ExtractionState::Ok,
                ExtractionStatus::Partial => ExtractionState::Partial,
            };
            cached.error_nodes = extraction.error_nodes;
            cached.symbols = extraction.symbols;
            let skipped_imports;
            (cached.imports, skipped_imports) = sanitize_imports(extraction.imports);
            let import_remap;
            (
                cached.import_names,
                cached.import_names_complete,
                import_remap,
            ) = import_names::sanitize(
                extraction.import_names,
                extraction.import_names_complete,
                source_len,
            );
            cached.skipped_symbols = extraction
                .skipped_symbols
                .saturating_add(symbol_bases::sanitize(&mut cached.symbols, language));
            (cached.references, cached.skipped_references) = reference_write::validate(
                extraction.references,
                extraction.skipped_references,
                &cached.symbols,
                &import_remap,
                cached.import_names.len(),
                source_len,
                language,
            );
            if cached.skipped_references != 0 || cached.skipped_symbols != 0 || skipped_imports {
                cached.state = ExtractionState::Partial;
            }
        }
        cached
    }

    /// Outcome after validation.
    pub fn state(&self) -> ExtractionState {
        self.state
    }

    /// Validated definitions for this extraction.
    pub fn symbols(&self) -> &[ExtractedSymbol] {
        &self.symbols
    }

    /// Validated syntactic call sites for this extraction.
    pub fn references(&self) -> &[ExtractedReference] {
        &self.references
    }

    /// Declarations or base names omitted by the adapter or cache validation.
    pub fn skipped_symbols(&self) -> u32 {
        self.skipped_symbols
    }

    /// Validated explicit import specifiers.
    pub fn imports(&self) -> &[ExtractedImport] {
        &self.imports
    }

    /// Validated import and export name bindings.
    pub fn import_names(&self) -> &[ExtractedImportName] {
        &self.import_names
    }

    /// Whether every import and export of the file is represented in `import_names`.
    pub fn import_names_complete(&self) -> bool {
        self.import_names_complete
    }

    /// Calls omitted by the adapter or rejected by cache validation.
    pub fn skipped_references(&self) -> u32 {
        self.skipped_references
    }
}

fn valid(extraction: &Extraction, source_len: usize) -> bool {
    (extraction.status != ExtractionStatus::Ok
        || (extraction.error_nodes == 0 && extraction.skipped_symbols == 0))
        && extraction.imports.iter().all(|import| {
            !import.range.is_empty()
                && usize::try_from(import.range.end()).is_ok_and(|end| end <= source_len)
                && valid_text(&import.target, 1024)
                && import
                    .alias
                    .as_deref()
                    .is_none_or(|alias| valid_text(alias, 1024))
        })
        && extraction.symbols.len() <= 1_048_576
        && extraction
            .symbols
            .iter()
            .enumerate()
            .all(|(ordinal, symbol)| {
                !symbol.range.is_empty()
                    && i64::try_from(symbol.range.end()).is_ok()
                    && usize::try_from(symbol.range.end()).is_ok_and(|end| end <= source_len)
                    && !symbol.name_range.is_empty()
                    && symbol.name_range.start() >= symbol.range.start()
                    && symbol.name_range.end() <= symbol.range.end()
                    && valid_text(&symbol.name, 1024)
                    && symbol
                        .container
                        .as_deref()
                        .is_none_or(|value| valid_text(value, 4096))
                    && symbol.parent.is_none_or(|parent| {
                        usize::try_from(parent).is_ok_and(|parent| parent < ordinal)
                    })
            })
}

pub(super) fn valid_text(value: &str, limit: usize) -> bool {
    !value.is_empty() && !value.contains('\0') && value.chars().count() <= limit
}

impl Store {
    /// Streams all cached content/extractor keys from a single database snapshot.
    pub fn existing_extractions(&self) -> Result<HashSet<CacheKey>, StoreError> {
        let mut statement = self.connection.prepare(
            "SELECT c.hash, e.extractor FROM extraction e JOIN content c ON c.id = e.content_id
             WHERE e.status <> 'timeout'",
        )?;
        let mut rows = statement.query([])?;
        let mut keys = HashSet::new();
        while let Some(row) = rows.next()? {
            keys.insert((ContentHash::new(row.get(0)?), row.get(1)?));
        }
        Ok(keys)
    }
}

pub(super) fn verify_reused(
    connection: &Connection,
    reused: &HashSet<CacheKey>,
) -> Result<(), StoreError> {
    let mut select = connection.prepare_cached(
        "SELECT 1 FROM content c JOIN extraction e ON e.content_id = c.id
         WHERE c.hash = ?1 AND e.extractor = ?2 AND e.status <> 'timeout'",
    )?;
    for (hash, extractor) in reused {
        if select
            .query_row(params![hash.as_bytes().as_slice(), extractor], |_| Ok(()))
            .optional()?
            .is_none()
        {
            return Err(StoreError::ExtractionCacheChanged);
        }
    }
    Ok(())
}

pub(super) fn insert(
    connection: &Connection,
    extractions: &[CachedExtraction],
) -> Result<(), StoreError> {
    let mut insert = connection.prepare_cached(
        "INSERT INTO extraction (content_id, extractor, language, status, error_nodes, symbol_count, reference_count, import_names_complete)
         VALUES ((SELECT id FROM content WHERE hash = ?1), ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(content_id, extractor) DO UPDATE SET
             language = excluded.language, status = excluded.status,
             error_nodes = excluded.error_nodes, symbol_count = excluded.symbol_count,
             reference_count = excluded.reference_count,
             import_names_complete = excluded.import_names_complete
         WHERE extraction.status = 'timeout'
         RETURNING id, content_id",
    )?;
    for extraction in extractions {
        let count = i64::try_from(extraction.symbols.len())?;
        let reference_count = i64::try_from(extraction.references.len())?;
        let ids: Option<(i64, i64)> = insert
            .query_row(
                params![
                    extraction.hash.as_bytes().as_slice(),
                    extraction.extractor,
                    extraction.language.as_str(),
                    extraction.state.as_str(),
                    extraction.error_nodes,
                    count,
                    reference_count,
                    i64::from(extraction.import_names_complete),
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((id, content_id)) = ids {
            insert_symbols(connection, id, count, &extraction.symbols)?;
            insert_imports(connection, content_id, extraction)?;
            import_names::insert(connection, id, &extraction.import_names)?;
            symbol_bases::insert(connection, id, &extraction.symbols)?;
            reference_write::insert(connection, id, reference_count, &extraction.references)?;
        }
    }
    Ok(())
}

fn insert_symbols(
    connection: &Connection,
    id: i64,
    count: i64,
    symbols: &[ExtractedSymbol],
) -> Result<(), StoreError> {
    let mut insert = connection.prepare_cached(
        "INSERT INTO symbol (extraction_id, ordinal, parent_ordinal, kind, name, container,
                             start_byte, end_byte, name_start, name_end, extension_receiver, value_type, param_min, param_max,
                             type_arity)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
    )?;
    let mut written = 0;
    for (ordinal, symbol) in symbols.iter().enumerate() {
        written += insert.execute(params![
            id,
            i64::try_from(ordinal)?,
            symbol.parent,
            symbol.kind.as_str(),
            symbol.name,
            symbol.container,
            i64::try_from(symbol.range.start())?,
            i64::try_from(symbol.range.end())?,
            i64::try_from(symbol.name_range.start())?,
            i64::try_from(symbol.name_range.end())?,
            symbol.extension_receiver,
            symbol.value_type,
            symbol.param_min,
            symbol.param_max,
            symbol.type_arity,
        ])?;
    }
    if i64::try_from(written)? != count {
        return Err(StoreError::SymbolCount(id));
    }
    Ok(())
}

/// Binds strings as SQL values so SQLite handles JSON escaping for the allowlist.
pub(super) fn bound_json_array(
    connection: &Connection,
    values: &[&str],
) -> Result<String, StoreError> {
    let placeholders = "?,".repeat(values.len());
    let sql = format!("SELECT json_array({})", placeholders.trim_end_matches(','));
    Ok(connection.query_row(&sql, params_from_iter(values), |row| row.get(0))?)
}

pub(super) fn collect_garbage(
    connection: &Connection,
    current_extractor_ids: Option<&[&str]>,
) -> Result<(), StoreError> {
    connection.execute(
        "DELETE FROM content WHERE NOT EXISTS
         (SELECT 1 FROM file f WHERE f.content_hash = content.hash)",
        [],
    )?;
    // Future extractor bumps should batch deletion of retired extractions after
    // publication to bound the work of removing their derived facts.
    if let Some(ids) = current_extractor_ids {
        let extractors = bound_json_array(connection, ids)?;
        connection.execute(
            "DELETE FROM extraction WHERE extractor NOT IN (SELECT value FROM json_each(?1))",
            [extractors],
        )?;
    }
    Ok(())
}

/// Maximum stored imports per extraction; extra or duplicate imports mark it partial.
const MAX_IMPORTS: usize = 1024;

fn sanitize_imports(imports: Vec<ExtractedImport>) -> (Vec<ExtractedImport>, bool) {
    let total = imports.len();
    let mut seen = HashSet::new();
    let kept: Vec<ExtractedImport> = imports
        .into_iter()
        .filter(|import| {
            seen.insert((
                import.range.start(),
                import.range.end(),
                import.target.clone(),
            ))
        })
        .take(MAX_IMPORTS)
        .collect();
    let dropped = kept.len() != total;
    (kept, dropped)
}

fn insert_imports(
    connection: &Connection,
    content_id: i64,
    extraction: &CachedExtraction,
) -> Result<(), StoreError> {
    let mut insert = connection.prepare_cached(
        "INSERT INTO import_fact
         (file_hash, content_id, extractor, target, alias, start_byte, end_byte, certainty)
         VALUES (?1, ?7, ?2, ?3, ?4, ?5, ?6, 'explicit')
         ON CONFLICT DO NOTHING",
    )?;
    for import in &extraction.imports {
        insert.execute(params![
            extraction.hash.as_bytes().as_slice(),
            extraction.extractor,
            import.target,
            import.alias,
            i64::try_from(import.range.start())?,
            i64::try_from(import.range.end())?,
            content_id,
        ])?;
    }
    Ok(())
}
