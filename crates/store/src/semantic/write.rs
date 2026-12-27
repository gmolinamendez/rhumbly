use super::{SemanticEdgeInput, SemanticImportSummary, SemanticIndexInput, SemanticSymbolInput};
use crate::StoreError;
use rhumbly_core::ExtractionStatus;
use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, params};
use std::{
    collections::HashMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_EXTRACTOR_CHARS: usize = 128;
const MAX_SCIP_SYMBOL_CHARS: usize = 65_536;

pub(super) fn replace_semantic_index(
    connection: &mut Connection,
    input: &SemanticIndexInput,
) -> Result<SemanticImportSummary, StoreError> {
    validate_input(input)?;
    let imported_at_ms = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let skipped_count = i64::try_from(input.skipped_count)?;

    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Allocate before deleting the previous import so replacing the highest
    // row ID cannot reuse the identity seen by readers of an older snapshot.
    let index_id: i64 = tx.query_row(
        "SELECT coalesce(max(id), 0) + 1 FROM semantic_index",
        [],
        |row| row.get(0),
    )?;
    let replaced = delete_existing(&tx, &input.extractor)?;
    insert_index(&tx, index_id, input, imported_at_ms, skipped_count)?;
    let dictionary = build_dictionary(input);
    insert_symbol_names(&tx, index_id, &dictionary)?;
    let symbols = insert_symbols(&tx, index_id, &input.symbols, &dictionary)?;
    insert_edges(&tx, index_id, &input.edges, &dictionary)?;
    tx.commit()?;

    if replaced {
        reclaim_freelist_pages(connection)?;
    }

    Ok(SemanticImportSummary {
        index_id,
        symbol_names: dictionary.len(),
        symbols,
        edges: input.edges.len(),
        replaced,
    })
}

fn validate_input(input: &SemanticIndexInput) -> Result<(), StoreError> {
    if !valid_metadata_text(&input.extractor) {
        return Err(StoreError::InvalidSemanticInput("extractor"));
    }
    if input
        .tool_name
        .as_deref()
        .is_some_and(|name| !valid_metadata_text(name))
    {
        return Err(StoreError::InvalidSemanticInput("tool_name"));
    }
    if input
        .tool_version
        .as_deref()
        .is_some_and(|ver| !valid_metadata_text(ver))
    {
        return Err(StoreError::InvalidSemanticInput("tool_version"));
    }
    for symbol in &input.symbols {
        if !valid_text(&symbol.scip_symbol, MAX_SCIP_SYMBOL_CHARS) {
            return Err(StoreError::InvalidSemanticInput("scip_symbol"));
        }
        valid_span(symbol.start_byte, symbol.end_byte)?;
    }
    for edge in &input.edges {
        validate_edge(edge)?;
    }
    Ok(())
}

fn validate_edge(edge: &SemanticEdgeInput) -> Result<(), StoreError> {
    valid_span(edge.source_start, edge.source_end)?;
    if edge
        .source_symbol
        .as_deref()
        .is_some_and(|sym| !valid_text(sym, MAX_SCIP_SYMBOL_CHARS))
    {
        return Err(StoreError::InvalidSemanticInput("source_symbol"));
    }
    if !valid_text(&edge.target_symbol, MAX_SCIP_SYMBOL_CHARS) {
        return Err(StoreError::InvalidSemanticInput("target_symbol"));
    }
    match (edge.target_file_hash, edge.target_start, edge.target_end) {
        (None, None, None) => Ok(()),
        (Some(_), Some(start), Some(end)) => valid_span(start, end),
        _ => Err(StoreError::InvalidSemanticInput("target_location")),
    }
}

fn valid_metadata_text(value: &str) -> bool {
    valid_text(value, MAX_EXTRACTOR_CHARS) && !value.chars().any(char::is_control)
}

fn valid_text(value: &str, max_chars: usize) -> bool {
    let len = value.chars().count();
    (1..=max_chars).contains(&len)
}

fn valid_span(start: u64, end: u64) -> Result<(), StoreError> {
    if start >= end || i64::try_from(end).is_err() {
        return Err(StoreError::InvalidSemanticInput("byte_range"));
    }
    Ok(())
}

fn delete_existing(connection: &Connection, extractor: &str) -> Result<bool, StoreError> {
    let existing: Option<i64> = connection
        .query_row(
            "SELECT id FROM semantic_index WHERE extractor = ?1",
            [extractor],
            |row| row.get(0),
        )
        .optional()?;
    let Some(index_id) = existing else {
        return Ok(false);
    };
    // Delete child tables explicitly to avoid large implicit cascade stalls.
    connection.execute("DELETE FROM semantic_edge WHERE index_id = ?1", [index_id])?;
    connection.execute(
        "DELETE FROM semantic_symbol WHERE index_id = ?1",
        [index_id],
    )?;
    connection.execute(
        "DELETE FROM semantic_symbol_name WHERE index_id = ?1",
        [index_id],
    )?;
    connection.execute("DELETE FROM semantic_index WHERE id = ?1", [index_id])?;
    Ok(true)
}

fn insert_index(
    connection: &Connection,
    index_id: i64,
    input: &SemanticIndexInput,
    imported_at_ms: i64,
    skipped_count: i64,
) -> Result<(), StoreError> {
    let status = match input.status {
        ExtractionStatus::Ok => "ok",
        ExtractionStatus::Partial => "partial",
    };
    connection.execute(
        "INSERT INTO semantic_index
            (id, extractor, tool_name, tool_version, imported_at_ms, revision, status, skipped_count)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            index_id,
            input.extractor,
            input.tool_name,
            input.tool_version,
            imported_at_ms,
            input.revision.as_ref().map(|rev| rev.as_str()),
            status,
            skipped_count,
        ],
    )?;
    Ok(())
}

fn build_dictionary<'a>(input: &'a SemanticIndexInput) -> HashMap<&'a str, i64> {
    let mut dict = HashMap::new();
    let mut intern = |symbol: &'a str| {
        let next = i64::try_from(dict.len()).unwrap_or(i64::MAX);
        dict.entry(symbol).or_insert(next);
    };
    for symbol in &input.symbols {
        intern(&symbol.scip_symbol);
    }
    for edge in &input.edges {
        if let Some(source) = edge.source_symbol.as_deref() {
            intern(source);
        }
        intern(&edge.target_symbol);
    }
    dict
}

fn insert_symbol_names(
    connection: &Connection,
    index_id: i64,
    dictionary: &HashMap<&str, i64>,
) -> Result<(), StoreError> {
    let mut stmt = connection.prepare_cached(
        "INSERT INTO semantic_symbol_name (index_id, symbol_id, scip_symbol)
         VALUES (?1, ?2, ?3)",
    )?;
    for (scip_symbol, symbol_id) in dictionary {
        stmt.execute(params![index_id, symbol_id, scip_symbol])?;
    }
    Ok(())
}

fn insert_symbols(
    connection: &Connection,
    index_id: i64,
    symbols: &[SemanticSymbolInput],
    dictionary: &HashMap<&str, i64>,
) -> Result<usize, StoreError> {
    let mut stmt = connection.prepare_cached(
        "INSERT INTO semantic_symbol (index_id, symbol_id, file_hash, start_byte, end_byte)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (index_id, symbol_id, file_hash, start_byte, end_byte) DO NOTHING",
    )?;
    let mut inserted = 0usize;
    for symbol in symbols {
        let symbol_id = dictionary
            .get(symbol.scip_symbol.as_str())
            .copied()
            .ok_or(StoreError::InvalidSemanticInput("missing_symbol_id"))?;
        inserted += stmt.execute(params![
            index_id,
            symbol_id,
            symbol.file_hash.as_slice(),
            i64::try_from(symbol.start_byte)?,
            i64::try_from(symbol.end_byte)?,
        ])?;
    }
    Ok(inserted)
}

fn insert_edges(
    connection: &Connection,
    index_id: i64,
    edges: &[SemanticEdgeInput],
    dictionary: &HashMap<&str, i64>,
) -> Result<(), StoreError> {
    let mut stmt = connection.prepare_cached(
        "INSERT INTO semantic_edge (
            index_id, ordinal, source_file_hash, source_start, source_end,
            source_symbol_id, target_symbol_id, target_file_hash,
            target_start, target_end, kind, certainty
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for (ordinal, edge) in edges.iter().enumerate() {
        let source_symbol_id = edge
            .source_symbol
            .as_deref()
            .map(|sym| {
                dictionary
                    .get(sym)
                    .copied()
                    .ok_or(StoreError::InvalidSemanticInput("missing_source_symbol_id"))
            })
            .transpose()?;
        let target_symbol_id = dictionary
            .get(edge.target_symbol.as_str())
            .copied()
            .ok_or(StoreError::InvalidSemanticInput("missing_target_symbol_id"))?;
        stmt.execute(params![
            index_id,
            i64::try_from(ordinal)?,
            edge.source_file_hash.as_slice(),
            i64::try_from(edge.source_start)?,
            i64::try_from(edge.source_end)?,
            source_symbol_id,
            target_symbol_id,
            edge.target_file_hash.as_ref().map(|hash| hash.as_slice()),
            edge.target_start.map(i64::try_from).transpose()?,
            edge.target_end.map(i64::try_from).transpose()?,
            edge.kind.as_str(),
            edge.certainty.as_str(),
        ])?;
    }
    Ok(())
}

fn reclaim_freelist_pages(connection: &Connection) -> Result<(), StoreError> {
    connection.busy_timeout(Duration::ZERO)?;
    let result = vacuum_freelist_pages(connection);
    let restored = connection.busy_timeout(crate::open::BUSY_TIMEOUT);
    result?;
    restored?;
    Ok(())
}

fn vacuum_freelist_pages(connection: &Connection) -> Result<(), StoreError> {
    let mut stmt = match connection.prepare("PRAGMA incremental_vacuum(256);") {
        Ok(stmt) => stmt,
        Err(error) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut rows = match stmt.query([]) {
        Ok(rows) => rows,
        Err(error) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    loop {
        match rows.next() {
            Ok(Some(_)) => {}
            Ok(None) => return Ok(()),
            Err(error) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => {
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        }
    }
}
