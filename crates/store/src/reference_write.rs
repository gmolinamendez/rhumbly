use crate::{CachedExtraction, StoreError, extraction, symbol_bases};
use rhumbly_core::{
    ExtractedReference, ExtractedSymbol, Language, MAX_IMPORT_NAMES, MAX_REFERENCES, PlainScope,
    ReceiverKind, ReceiverPath, ReferenceKind, valid_class_name,
};
use rusqlite::{Connection, params};

pub(super) fn validate(
    mut references: Vec<ExtractedReference>,
    skipped_by_adapter: u32,
    symbols: &[ExtractedSymbol],
    import_remap: &[Option<u32>],
    import_name_count: usize,
    source_len: usize,
    language: Language,
) -> (Vec<ExtractedReference>, u32) {
    let total = references.len();
    references.retain(|reference| valid(reference, symbols, source_len));
    references.truncate(MAX_REFERENCES);
    for reference in &mut references {
        reference.argument_count = reference
            .argument_count
            .filter(|&count| language != Language::Rust && u8::try_from(count).is_ok());
        let expression = reference.receiver == ReceiverKind::Expression;
        if let Some(hint) = &mut reference.receiver_type {
            *hint = symbol_bases::normalized_hint(hint, language);
        }
        if !expression
            || reference.receiver_type.as_deref().is_some_and(|hint| {
                !extraction::valid_text(hint, 1024) || hint.chars().any(char::is_control)
            })
        {
            reference.receiver_type = None;
        }
        if let Some(path) = &mut reference.receiver_path {
            *path = normalized_path(path, language);
        }
        if !expression
            || reference
                .receiver_path
                .as_deref()
                .is_some_and(|path| ReceiverPath::parse(path).is_none())
        {
            reference.receiver_path = None;
        }
        reference.receiver_class = reference.receiver_class.take().filter(|name| {
            language == Language::Php
                && (reference.receiver == ReceiverKind::Path || reference.receiver_path.is_some())
                && valid_class_name(name)
        });
        reference.plain_scope = reference.plain_scope.filter(|&scope| {
            reference.kind == ReferenceKind::Call
                && reference.receiver == ReceiverKind::None
                && match scope {
                    PlainScope::File => language != Language::CSharp,
                    PlainScope::Package => language == Language::Go,
                }
        });
        let had_import_ordinal = reference.import_ordinal.is_some();
        reference.import_ordinal = reference.import_ordinal.and_then(|ordinal| {
            if reference.kind != ReferenceKind::Call
                || !matches!(
                    reference.receiver,
                    ReceiverKind::None | ReceiverKind::Expression
                )
                || reference.plain_scope.is_some()
            {
                return None;
            }
            let mapped = import_remap
                .get(usize::try_from(ordinal).ok()?)
                .copied()??;
            let idx = usize::try_from(mapped).ok()?;
            (idx < import_name_count && idx < MAX_IMPORT_NAMES).then_some(mapped)
        });
        // A Go qualified receiver type must never be stored without its package ordinal.
        if language == Language::Go && had_import_ordinal && reference.import_ordinal.is_none() {
            reference.receiver_type = None;
        }
    }
    let skipped = u32::try_from(total - references.len()).unwrap_or(u32::MAX);
    (references, skipped_by_adapter.saturating_add(skipped))
}

/// A path head is a type-name hint: a malformed arity suffix is stripped, and any suffix on a
/// language other than C#, so the arity is unknown instead of the whole path being lost.
fn normalized_path(path: &str, language: Language) -> String {
    if path == "@unknown" {
        return path.to_owned();
    }
    let (head, members) = path
        .split_once('.')
        .map_or((path, None), |(head, rest)| (head, Some(rest)));
    let (prefix, name) = ["@type:", "@scoped:", "@isa:"]
        .into_iter()
        .find_map(|prefix| head.strip_prefix(prefix).map(|name| (prefix, name)))
        .unwrap_or(("", head));
    let mut text = format!("{prefix}{}", symbol_bases::normalized_hint(name, language));
    if let Some(members) = members {
        text.push('.');
        text.push_str(members);
    }
    text
}

fn valid(reference: &ExtractedReference, symbols: &[ExtractedSymbol], source_len: usize) -> bool {
    let range = reference.range;
    let name = reference.name_range;
    !range.is_empty()
        && i64::try_from(range.end()).is_ok()
        && usize::try_from(range.end()).is_ok_and(|end| end <= source_len)
        && !name.is_empty()
        && range.start() <= name.start()
        && name.end() <= range.end()
        && extraction::valid_text(&reference.name, 1024)
        && reference.qualifier.as_deref().is_none_or(|qualifier| {
            reference.receiver == ReceiverKind::Path && extraction::valid_text(qualifier, 4096)
        })
        && reference.enclosing.is_none_or(|ordinal| {
            usize::try_from(ordinal)
                .ok()
                .and_then(|ordinal| symbols.get(ordinal))
                .is_some_and(|symbol| {
                    symbol.range.start() <= range.start() && range.end() <= symbol.range.end()
                })
        })
}

/// Incoming references above which the name index is rebuilt instead of maintained per row.
const INDEX_REBUILD_THRESHOLD: usize = 1_000_000;

pub(super) fn publish(
    connection: &Connection,
    extractions: &[CachedExtraction],
) -> Result<(), StoreError> {
    publish_with_threshold(connection, extractions, INDEX_REBUILD_THRESHOLD)
}

/// Inserts extractions, dropping and recreating the reference name index in the same
/// transaction when more than `rebuild_threshold` references arrive.
pub(super) fn publish_with_threshold(
    connection: &Connection,
    extractions: &[CachedExtraction],
    rebuild_threshold: usize,
) -> Result<(), StoreError> {
    let rebuild_index = extractions
        .iter()
        .map(|extraction| extraction.references().len())
        .sum::<usize>()
        > rebuild_threshold;
    // A rebuild shares the publish transaction and currently has no disk preflight.
    if rebuild_index {
        connection.execute_batch("DROP INDEX reference_by_name")?;
    }
    extraction::insert(connection, extractions)?;
    if rebuild_index {
        connection
            .execute_batch("CREATE INDEX reference_by_name ON reference (name COLLATE NOCASE)")?;
    }
    Ok(())
}

pub(super) fn insert(
    connection: &Connection,
    id: i64,
    count: i64,
    references: &[ExtractedReference],
) -> Result<(), StoreError> {
    if references.is_empty() {
        return Ok(());
    }
    let mut insert = connection.prepare_cached(
        "INSERT INTO reference (extraction_id, ordinal, kind, name, qualifier, receiver,
                                enclosing_ordinal, start_byte, end_byte, name_start, name_end,
                                receiver_type, receiver_path, argument_count,
                                receiver_class, plain_scope, import_ordinal)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
    )?;
    let mut written = 0;
    for (ordinal, reference) in references.iter().enumerate() {
        written += insert.execute(params![
            id,
            i64::try_from(ordinal)?,
            reference.kind.as_str(),
            reference.name,
            reference.qualifier,
            reference.receiver.as_str(),
            reference.enclosing,
            i64::try_from(reference.range.start())?,
            i64::try_from(reference.range.end())?,
            i64::try_from(reference.name_range.start())?,
            i64::try_from(reference.name_range.end())?,
            reference.receiver_type,
            reference.receiver_path,
            reference.argument_count,
            reference.receiver_class,
            reference.plain_scope.map(PlainScope::as_str),
            reference.import_ordinal,
        ])?;
    }
    if i64::try_from(written)? != count {
        return Err(StoreError::ReferenceCount(id));
    }
    Ok(())
}
