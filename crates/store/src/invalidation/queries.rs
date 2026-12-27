use crate::{
    ExtractionState, GenerationId, PublishedGeneration, Store, StoreError,
    deadline::Watchdog,
    extraction::bound_json_array,
    lookup::LANGUAGE_PREDICATE,
    read::published,
    symbols::{decode_arity, decode_type_arity, decode_value_type},
};
use rhumbly_core::{Language, RelativePath};
use rusqlite::{Connection, Row, params};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub(super) type SymbolKey = (RelativePath, Language, u32);

pub(super) struct SymbolRead {
    pub symbols: Vec<super::FileSymbolFact>,
    pub index: BTreeMap<SymbolKey, usize>,
    pub truncated: bool,
}

fn bounded_limit(cap: usize) -> i64 {
    i64::try_from(cap).map_or(i64::MAX, |n| n.saturating_add(1))
}

fn check_deadline(started: Instant, timeout: Duration) -> Result<(), StoreError> {
    if started.elapsed() >= timeout {
        Err(StoreError::Interrupted)
    } else {
        Ok(())
    }
}

pub(super) fn read_bounded_paths(
    connection: &Connection,
    generation: GenerationId,
    max_files: usize,
) -> Result<(Vec<RelativePath>, bool), StoreError> {
    let limit = bounded_limit(max_files);
    let mut statement = connection.prepare_cached(
        "SELECT path FROM file WHERE generation_id = ?1 ORDER BY path COLLATE BINARY LIMIT ?2",
    )?;
    let mut rows = statement.query(params![generation, limit])?;
    let mut paths = Vec::new();
    while let Some(row) = rows.next()? {
        if paths.len() == max_files {
            return Ok((paths, true));
        }
        paths.push(RelativePath::new(row.get::<_, String>(0)?)?);
    }
    Ok((paths, false))
}

pub(super) fn read_extraction_states(
    connection: &Connection,
    generation: GenerationId,
    extractors: &str,
    max_facts: usize,
) -> Result<(Vec<super::FileExtractionState>, bool), StoreError> {
    let sql = format!(
        "SELECT f.path, e.language, e.status
         FROM file f
         CROSS JOIN content c ON c.hash = f.content_hash
         CROSS JOIN extraction e ON e.content_id = c.id
         WHERE f.generation_id = ?1
           AND e.extractor IN (SELECT value FROM json_each(?2))
           AND {LANGUAGE_PREDICATE}
         ORDER BY f.path COLLATE BINARY
         LIMIT ?3"
    );
    let mut statement = connection.prepare_cached(&sql)?;
    let mut rows = statement.query(params![generation, extractors, bounded_limit(max_facts)])?;
    let mut states = Vec::new();
    while let Some(row) = rows.next()? {
        if states.len() == max_facts {
            return Ok((states, true));
        }
        states.push(super::FileExtractionState {
            path: RelativePath::new(row.get::<_, String>(0)?)?,
            language: parse_language(row, 1)?,
            state: parse_state(row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?)?,
        });
    }
    Ok((states, false))
}

pub(super) fn read_symbols(
    connection: &Connection,
    generation: GenerationId,
    extractors: &str,
    max_facts: usize,
) -> Result<SymbolRead, StoreError> {
    let sql = format!(
        "SELECT f.path, e.language, e.status, s.ordinal, s.kind, s.name, s.container,
                s.extension_receiver, s.value_type, s.param_min, s.param_max, s.type_arity
         FROM file f
         CROSS JOIN content c ON c.hash = f.content_hash
         CROSS JOIN extraction e ON e.content_id = c.id
         CROSS JOIN symbol s ON s.extraction_id = e.id
         WHERE f.generation_id = ?1
           AND e.extractor IN (SELECT value FROM json_each(?2))
           AND e.status IN ('ok', 'partial')
           AND {LANGUAGE_PREDICATE}
         ORDER BY f.path COLLATE BINARY, s.ordinal
         LIMIT ?3"
    );
    let mut statement = connection.prepare_cached(&sql)?;
    let mut rows = statement.query(params![generation, extractors, bounded_limit(max_facts)])?;
    let mut symbols = Vec::new();
    let mut index = BTreeMap::new();
    while let Some(row) = rows.next()? {
        if symbols.len() == max_facts {
            return Ok(SymbolRead {
                symbols,
                index,
                truncated: true,
            });
        }
        let ordinal: u32 = row.get(3)?;
        let fact = decode_symbol_fact(row)?;
        let key = (fact.path.clone(), fact.language, ordinal);
        index.insert(key, symbols.len());
        symbols.push(fact);
    }
    Ok(SymbolRead {
        symbols,
        index,
        truncated: false,
    })
}

fn decode_symbol_fact(row: &Row<'_>) -> Result<super::FileSymbolFact, StoreError> {
    let arity = decode_arity(row)?;
    Ok(super::FileSymbolFact {
        path: RelativePath::new(row.get::<_, String>(0)?)?,
        language: parse_language(row, 1)?,
        state: parse_state(row.get_ref(2)?.as_str().map_err(rusqlite::Error::from)?)?,
        kind: row.get::<_, String>(4)?.parse()?,
        name: row.get(5)?,
        container: row.get(6)?,
        bases: Vec::new(),
        extension_receiver: row.get(7)?,
        value_type: decode_value_type(row)?,
        param_min: arity.map(|(min, _)| min),
        param_max: arity.and_then(|(_, max)| max),
        type_arity: decode_type_arity(row)?,
    })
}

pub(super) fn attach_bases(
    connection: &Connection,
    generation: GenerationId,
    extractors: &str,
    symbols: &mut [super::FileSymbolFact],
    index: &BTreeMap<SymbolKey, usize>,
    max_facts: usize,
) -> Result<bool, StoreError> {
    let sql = format!(
        "SELECT f.path, e.language, sb.symbol_ordinal, sb.name
         FROM file f
         CROSS JOIN content c ON c.hash = f.content_hash
         CROSS JOIN extraction e ON e.content_id = c.id
         CROSS JOIN symbol_base sb ON sb.extraction_id = e.id
         WHERE f.generation_id = ?1
           AND e.extractor IN (SELECT value FROM json_each(?2))
           AND e.status IN ('ok', 'partial')
           AND {LANGUAGE_PREDICATE}
         ORDER BY f.path COLLATE BINARY, sb.symbol_ordinal, sb.position
         LIMIT ?3"
    );
    let mut statement = connection.prepare_cached(&sql)?;
    let mut rows = statement.query(params![generation, extractors, bounded_limit(max_facts)])?;
    let mut bases_read = 0usize;
    while let Some(row) = rows.next()? {
        if bases_read == max_facts {
            return Ok(true);
        }
        bases_read += 1;
        let key = (
            RelativePath::new(row.get::<_, String>(0)?)?,
            parse_language(row, 1)?,
            row.get::<_, u32>(2)?,
        );
        if let Some(&slot) = index.get(&key) {
            symbols[slot].bases.push(row.get(3)?);
        }
    }
    Ok(false)
}

pub(super) fn read_references(
    connection: &Connection,
    generation: GenerationId,
    extractors: &str,
    max_facts: usize,
) -> Result<(Vec<super::FileReferenceFact>, bool), StoreError> {
    let sql = format!(
        "SELECT f.path, e.language, r.name, r.qualifier, r.receiver_type, r.receiver_path, r.receiver_class
         FROM file f
         CROSS JOIN content c ON c.hash = f.content_hash
         CROSS JOIN extraction e ON e.content_id = c.id
         CROSS JOIN reference r ON r.extraction_id = e.id
         WHERE f.generation_id = ?1
           AND e.extractor IN (SELECT value FROM json_each(?2))
           AND e.status IN ('ok', 'partial')
           AND {LANGUAGE_PREDICATE}
         ORDER BY f.path COLLATE BINARY, r.ordinal
         LIMIT ?3"
    );
    let mut statement = connection.prepare_cached(&sql)?;
    let mut rows = statement.query(params![generation, extractors, bounded_limit(max_facts)])?;
    let mut references = Vec::new();
    while let Some(row) = rows.next()? {
        if references.len() == max_facts {
            return Ok((references, true));
        }
        references.push(super::FileReferenceFact {
            path: RelativePath::new(row.get::<_, String>(0)?)?,
            language: parse_language(row, 1)?,
            name: row.get(2)?,
            qualifier: row.get(3)?,
            receiver_type: row.get(4)?,
            receiver_path: row.get(5)?,
            receiver_class: row.get(6)?,
        });
    }
    Ok((references, false))
}

fn parse_language(row: &Row<'_>, column: usize) -> Result<Language, StoreError> {
    row.get::<_, String>(column)?
        .parse()
        .map_err(|_| StoreError::InvalidCallSite)
}

fn parse_state(label: &str) -> Result<ExtractionState, StoreError> {
    match label {
        "ok" => Ok(ExtractionState::Ok),
        "partial" => Ok(ExtractionState::Partial),
        "failed" => Ok(ExtractionState::Failed),
        _ => Err(StoreError::InvalidExtractionStatus),
    }
}

pub(super) fn load_snapshot(
    store: &mut Store,
    generation: GenerationId,
    current_extractor_ids: &[&str],
    max_files: usize,
    max_facts: usize,
    timeout: Duration,
) -> Result<super::InvalidationSnapshotState, StoreError> {
    let started = Instant::now();
    let tx = store.connection.transaction()?;
    let Some(published_gen) = published(&tx)? else {
        return Ok(super::InvalidationSnapshotState::NotPublished);
    };
    if published_gen.id != generation {
        return Ok(super::InvalidationSnapshotState::GenerationMismatch {
            expected: generation,
            actual: published_gen.id,
        });
    }
    let watchdog = Watchdog::start(&tx, timeout.saturating_sub(started.elapsed()))?;
    let state = load_snapshot_within_tx(
        &tx,
        published_gen,
        current_extractor_ids,
        max_files,
        max_facts,
        started,
        timeout,
    );
    drop(watchdog);
    let state = state?;
    tx.commit()?;
    Ok(state)
}

fn load_snapshot_within_tx(
    tx: &rusqlite::Transaction<'_>,
    published_gen: PublishedGeneration,
    current_extractor_ids: &[&str],
    max_files: usize,
    max_facts: usize,
    started: Instant,
    timeout: Duration,
) -> Result<super::InvalidationSnapshotState, StoreError> {
    check_deadline(started, timeout)?;
    let (files, files_truncated) = read_bounded_paths(tx, published_gen.id, max_files)?;
    if files_truncated {
        return Ok(truncated_snapshot(published_gen, files, true, false));
    }
    finish_snapshot(
        tx,
        published_gen,
        files,
        current_extractor_ids,
        max_facts,
        started,
        timeout,
    )
}

fn finish_snapshot(
    tx: &rusqlite::Transaction<'_>,
    published_gen: PublishedGeneration,
    files: Vec<RelativePath>,
    current_extractor_ids: &[&str],
    max_facts: usize,
    started: Instant,
    timeout: Duration,
) -> Result<super::InvalidationSnapshotState, StoreError> {
    check_deadline(started, timeout)?;
    let extractors = bound_json_array(tx, current_extractor_ids)?;
    check_deadline(started, timeout)?;
    let (extraction_states, truncated) =
        read_extraction_states(tx, published_gen.id, &extractors, max_facts)?;
    if truncated {
        return Ok(truncated_snapshot(published_gen, files, false, true));
    }
    check_deadline(started, timeout)?;
    let SymbolRead {
        mut symbols,
        index,
        truncated,
    } = read_symbols(tx, published_gen.id, &extractors, max_facts)?;
    if truncated {
        return Ok(truncated_snapshot(published_gen, files, false, true));
    }
    check_deadline(started, timeout)?;
    if attach_bases(
        tx,
        published_gen.id,
        &extractors,
        &mut symbols,
        &index,
        max_facts,
    )? {
        return Ok(truncated_snapshot(published_gen, files, false, true));
    }
    check_deadline(started, timeout)?;
    let (references, truncated) = read_references(tx, published_gen.id, &extractors, max_facts)?;
    if truncated {
        return Ok(truncated_snapshot(published_gen, files, false, true));
    }
    Ok(super::InvalidationSnapshotState::Available(
        super::InvalidationSnapshot {
            generation: published_gen,
            files,
            files_truncated: false,
            facts_truncated: false,
            extraction_states,
            symbols,
            references,
        },
    ))
}

fn truncated_snapshot(
    generation: PublishedGeneration,
    files: Vec<RelativePath>,
    files_truncated: bool,
    facts_truncated: bool,
) -> super::InvalidationSnapshotState {
    super::InvalidationSnapshotState::Available(super::InvalidationSnapshot {
        generation,
        files,
        files_truncated,
        facts_truncated,
        extraction_states: Vec::new(),
        symbols: Vec::new(),
        references: Vec::new(),
    })
}
