use crate::{StoreError, extraction::valid_text};
use rhumbly_core::{
    ExtractedSymbol, GLOBAL_MARKER, Language, MAX_BASES_PER_TYPE, MAX_SYMBOL_BASES, MAX_TYPE_ARITY,
    SymbolKind, split_arity, split_global, valid_value_type, with_arity, with_global,
};
use rusqlite::{Connection, params};
use std::collections::HashSet;

pub(super) fn sanitize(symbols: &mut [ExtractedSymbol], language: Language) -> u32 {
    let mut remaining = MAX_SYMBOL_BASES;
    let mut skipped = 0u32;
    for symbol in symbols {
        let had_extension_receiver = symbol.extension_receiver.is_some();
        if let Some(hint) = &mut symbol.extension_receiver {
            *hint = normalized_hint(hint, language);
        }
        if symbol.kind != SymbolKind::Method
            || symbol
                .extension_receiver
                .as_deref()
                .is_some_and(|hint| !valid_name(hint))
        {
            symbol.extension_receiver = None;
        }
        let dropped_extension_receiver =
            had_extension_receiver && symbol.extension_receiver.is_none();
        sanitize_arity(symbol, language, dropped_extension_receiver);
        sanitize_type_arity(symbol, language);
        sanitize_value_type(symbol, language);
        skipped = skipped.saturating_add(sanitize_bases(symbol, language, &mut remaining));
    }
    skipped
}

fn sanitize_arity(symbol: &mut ExtractedSymbol, language: Language, dropped_extension: bool) {
    if !matches!(
        symbol.kind,
        SymbolKind::Method | SymbolKind::Function | SymbolKind::Constructor
    ) || language == Language::Rust
        || dropped_extension
        || symbol.param_min.is_none_or(|min| {
            u8::try_from(min).is_err() || symbol.param_max.is_some_and(|max| max < min)
        })
    {
        symbol.param_min = None;
        symbol.param_max = None;
    } else {
        symbol.param_max = symbol.param_max.filter(|&max| u8::try_from(max).is_ok());
    }
}

/// Only C# type declarations carry a generic arity; any other value is unknown.
fn sanitize_type_arity(symbol: &mut ExtractedSymbol, language: Language) {
    if language != Language::CSharp
        || !SymbolKind::CSHARP_TYPE_DECLARATIONS.contains(&symbol.kind)
        || symbol
            .type_arity
            .is_some_and(|arity| arity > u32::from(MAX_TYPE_ARITY))
    {
        symbol.type_arity = None;
    }
}

/// A hint keeps its generic arity suffix for C# only and its global-namespace marker for PHP
/// only. A malformed arity suffix, or either one on another language, makes the arity unknown;
/// the name itself is never dropped. A backslash in a C# or Rust hint is not a marker but
/// garbage, so the hint becomes empty, which every caller rejects as an invalid name. A malformed
/// PHP marker (`\A\B`) is stripped to the last segment, an ordinary short-name hint.
pub(super) fn normalized_hint(hint: &str, language: Language) -> String {
    if language != Language::Php && hint.contains(GLOBAL_MARKER) {
        return String::new();
    }
    let (name, global) = split_global(hint);
    let (base, arity) = split_arity(name);
    with_global(
        &with_arity(base, arity.filter(|_| language == Language::CSharp)),
        global,
    )
}

/// Value types describe members only. An invalid one is dropped without dropping the symbol.
fn sanitize_value_type(symbol: &mut ExtractedSymbol, language: Language) {
    let member = matches!(
        symbol.kind,
        SymbolKind::Field
            | SymbolKind::Property
            | SymbolKind::Method
            | SymbolKind::Function
            | SymbolKind::Constant
            | SymbolKind::Static
    );
    if let Some(name) = &mut symbol.value_type {
        *name = normalized_hint(name, language);
    }
    if !member
        || symbol.value_type.as_deref().is_some_and(|name| {
            !valid_value_type(name)
                && !(language == Language::CSharp
                    && rhumbly_core::awaited_value_type(name).is_some())
        })
    {
        symbol.value_type = None;
    }
}

/// A type with any invalid base name records no bases at all (and counts them as skipped), so
/// `["Good", "`"]` leaves none rather than only `Good`. Extractors never emit an invalid name;
/// this only bounds untrusted input.
fn sanitize_bases(symbol: &mut ExtractedSymbol, language: Language, remaining: &mut usize) -> u32 {
    let bases = &mut symbol.bases;
    for name in bases.iter_mut() {
        *name = normalized_hint(name, language);
    }
    if !allows_bases(symbol.kind)
        || bases.len() > MAX_BASES_PER_TYPE
        || bases.iter().any(|name| !valid_name(name))
    {
        let skipped = u32::try_from(bases.len()).unwrap_or(u32::MAX);
        *bases = Vec::new();
        return skipped;
    }
    if bases.len() > 1 {
        let mut seen = HashSet::new();
        bases.retain(|name| {
            seen.insert(if language == Language::Php {
                name.to_ascii_lowercase()
            } else {
                name.clone()
            })
        });
    }
    let retained = bases.len().min(*remaining);
    let skipped = bases.len() - retained;
    bases.truncate(retained);
    *remaining -= retained;
    u32::try_from(skipped).unwrap_or(u32::MAX)
}

fn allows_bases(kind: SymbolKind) -> bool {
    SymbolKind::BASE_TYPES.contains(&kind) || kind == SymbolKind::Impl
}

fn valid_name(name: &str) -> bool {
    valid_text(name, 1024) && !name.chars().any(char::is_control)
}

pub(super) fn insert(
    connection: &Connection,
    id: i64,
    symbols: &[ExtractedSymbol],
) -> Result<(), StoreError> {
    let expected = symbols
        .iter()
        .map(|symbol| symbol.bases.len())
        .sum::<usize>();
    if expected == 0 {
        return Ok(());
    }
    let mut insert = connection.prepare_cached(
        "INSERT INTO symbol_base (extraction_id, symbol_ordinal, position, name)
         VALUES (?1, ?2, ?3, ?4)",
    )?;
    let mut written = 0;
    for (ordinal, symbol) in symbols.iter().enumerate() {
        if !symbol.bases.is_empty() && !allows_bases(symbol.kind) {
            return Err(StoreError::SymbolBases(id));
        }
        for (position, name) in symbol.bases.iter().enumerate() {
            written += insert.execute(params![
                id,
                i64::try_from(ordinal)?,
                i64::try_from(position)?,
                name
            ])?;
        }
    }
    if written != expected {
        return Err(StoreError::SymbolBases(id));
    }
    Ok(())
}
