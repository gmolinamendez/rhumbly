use crate::{
    ExtractionState, StoreError,
    lookup::{PublishedPath, symbol_rows_query},
    symbols::{SymbolCandidate, SymbolQuery, bound_kinds},
};
use rhumbly_core::{
    ByteRange, Language, MAX_TYPE_ARITY, SymbolKind, split_arity, valid_value_type, with_arity,
};
use rusqlite::{Connection, Row, params, types::ValueRef};

/// A definition row before its content expands to published paths.
pub(crate) struct SymbolRow {
    pub(crate) kind: SymbolKind,
    pub(crate) name: String,
    pub(crate) container: Option<String>,
    pub(crate) range: Option<ByteRange>,
    pub(crate) name_range: Option<ByteRange>,
    pub(crate) extractor: String,
    pub(crate) language: String,
    pub(crate) extraction_id: i64,
    pub(crate) ordinal: u32,
    pub(crate) status: ExtractionState,
    pub(crate) extension_receiver: Option<String>,
    pub(crate) value_type: Option<String>,
    pub(crate) arity: Option<(u8, Option<u8>)>,
    pub(crate) type_arity: Option<u8>,
    /// Generic arity of the type that declares this member, read from its parent row. Unknown for
    /// enclosing-definition rows, which do not select it.
    pub(crate) owner_type_arity: Option<u8>,
}

// Shared positional prefix of symbol_rows_query and FILE_DEFINITIONS.
const KIND: usize = 0;
const NAME: usize = 1;
const CONTAINER: usize = 2;
const START_BYTE: usize = 3;
const NAME_START: usize = 5;
const EXTRACTOR: usize = 7;
const LANGUAGE: usize = 8;
const EXTRACTION_ID: usize = 9;
const ORDINAL: usize = 10;

pub(crate) fn decode_status(row: &Row<'_>) -> Result<ExtractionState, StoreError> {
    match row
        .get_ref("status")?
        .as_str()
        .map_err(rusqlite::Error::from)?
    {
        "ok" => Ok(ExtractionState::Ok),
        "partial" => Ok(ExtractionState::Partial),
        _ => Err(StoreError::InvalidExtractionStatus),
    }
}

pub(crate) fn decode_arity(row: &Row<'_>) -> rusqlite::Result<Option<(u8, Option<u8>)>> {
    let min = row.get_ref("param_min")?;
    let max = row.get_ref("param_max")?;
    Ok(decode_parameter_bounds(min, max))
}

/// A C# type's generic arity. A bad value is unknown, which keeps the type in every lookup.
pub(crate) fn decode_type_arity(row: &Row<'_>) -> rusqlite::Result<Option<u8>> {
    decode_arity_column(row, "type_arity")
}

/// The generic arity of a member's declaring type, decoded like [`decode_type_arity`].
pub(crate) fn decode_owner_type_arity(row: &Row<'_>) -> rusqlite::Result<Option<u8>> {
    decode_arity_column(row, "owner_type_arity")
}

fn decode_arity_column(row: &Row<'_>, column: &str) -> rusqlite::Result<Option<u8>> {
    Ok(row
        .get_ref(column)?
        .as_i64()
        .ok()
        .and_then(|arity| u8::try_from(arity).ok())
        .filter(|&arity| arity <= MAX_TYPE_ARITY))
}

fn decode_parameter_bounds(min: ValueRef<'_>, max: ValueRef<'_>) -> Option<(u8, Option<u8>)> {
    let min = u8::try_from(min.as_i64().ok()?).ok()?;
    let max = match max {
        ValueRef::Null => None,
        value => Some(u8::try_from(value.as_i64().ok()?).ok()?),
    };
    (max.is_none_or(|max| max >= min)).then_some((min, max))
}

/// A malformed optional type must not invalidate the definition that carries it. A malformed
/// arity suffix degrades to the bare name.
pub(crate) fn decode_value_type(row: &Row<'_>) -> Result<Option<String>, StoreError> {
    Ok(row
        .get_ref("value_type")?
        .as_str()
        .ok()
        .map(|name| {
            let (base, arity) = split_arity(name);
            with_arity(base, arity)
        })
        .filter(|name| valid_value_type(name) || rhumbly_core::awaited_value_type(name).is_some()))
}

impl SymbolRow {
    pub(crate) fn decode(row: &Row<'_>) -> Result<Self, StoreError> {
        Ok(Self {
            kind: row.get::<_, String>(KIND)?.parse()?,
            name: row.get(NAME)?,
            container: row.get(CONTAINER)?,
            range: decode_range(row, START_BYTE),
            name_range: decode_range(row, NAME_START),
            extractor: row.get(EXTRACTOR)?,
            language: row.get(LANGUAGE)?,
            extraction_id: row.get(EXTRACTION_ID)?,
            ordinal: row.get(ORDINAL)?,
            status: decode_status(row)?,
            extension_receiver: row.get("extension_receiver")?,
            value_type: decode_value_type(row)?,
            arity: decode_arity(row)?,
            type_arity: decode_type_arity(row)?,
            owner_type_arity: decode_owner_type_arity(row)?,
        })
    }

    pub(crate) fn at(&self, path: &PublishedPath) -> SymbolCandidate {
        SymbolCandidate {
            path: path.path.clone(),
            file_hash: path.hash,
            kind: self.kind,
            name: self.name.clone(),
            container: self.container.clone(),
            range: self.range,
            name_range: self.name_range,
            extractor: self.extractor.clone(),
            language: self.language.clone(),
        }
    }
}

/// Binds the shared definition row query and returns its rows without path expansion.
/// A row that fails to decode stays an `Err` so callers choose between failing and skipping.
pub(crate) fn symbol_rows(
    connection: &Connection,
    generation: crate::GenerationId,
    query: &SymbolQuery<'_>,
    extractors: &str,
    language: Option<Language>,
    limit: usize,
) -> Result<Vec<Result<SymbolRow, StoreError>>, StoreError> {
    let kinds = bound_kinds(connection, query)?;
    let mut statement = connection.prepare_cached(&symbol_rows_query())?;
    let mut rows = statement.query(params![
        query.name,
        query.ignore_case,
        extractors,
        kinds,
        language.map(Language::as_str),
        i64::try_from(limit)?,
        generation,
    ])?;
    let mut decoded = Vec::new();
    while let Some(row) = rows.next()? {
        decoded.push(SymbolRow::decode(row));
    }
    Ok(decoded)
}

pub(crate) fn decode_range(row: &Row<'_>, start_column: usize) -> Option<ByteRange> {
    let start = u64::try_from(row.get::<_, i64>(start_column).ok()?).ok()?;
    let end = u64::try_from(row.get::<_, i64>(start_column + 1).ok()?).ok()?;
    ByteRange::new(start, end).ok()
}

#[cfg(test)]
mod arity_tests {
    use super::*;

    #[test]
    fn invalid_arity_decodes_as_unknown() -> rusqlite::Result<()> {
        let database = rusqlite::Connection::open_in_memory()?;
        for (min, max) in [
            ("-1", "NULL"),
            ("256", "NULL"),
            ("'1'", "NULL"),
            ("1.5", "NULL"),
            ("NULL", "2"),
            ("2", "1"),
            ("2", "-1"),
            ("2", "256"),
            ("2", "'3'"),
            ("2", "3.5"),
        ] {
            let sql = format!("SELECT {min} AS param_min, {max} AS param_max");
            assert_eq!(database.query_row(&sql, [], decode_arity)?, None);
        }
        Ok(())
    }

    #[test]
    fn missing_arity_columns_are_column_errors() -> rusqlite::Result<()> {
        let database = rusqlite::Connection::open_in_memory()?;
        for (sql, missing) in [
            ("SELECT NULL AS param_max", "param_min"),
            ("SELECT NULL AS param_min", "param_max"),
        ] {
            let result = database.query_row(sql, [], decode_arity);
            assert!(
                matches!(result, Err(rusqlite::Error::InvalidColumnName(name)) if name == missing)
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod type_arity_tests {
    use super::*;

    #[test]
    fn invalid_type_arity_decodes_as_unknown_and_a_missing_column_is_an_error()
    -> rusqlite::Result<()> {
        let database = rusqlite::Connection::open_in_memory()?;
        for (value, expected) in [("0", Some(0)), ("63", Some(63))] {
            let sql = format!("SELECT {value} AS type_arity");
            assert_eq!(
                database.query_row(&sql, [], decode_type_arity)?,
                expected,
                "{value}"
            );
        }
        for value in ["-1", "64", "256", "'1'", "1.5", "X'31'", "NULL"] {
            let sql = format!("SELECT {value} AS type_arity");
            assert_eq!(
                database.query_row(&sql, [], decode_type_arity)?,
                None,
                "{value}"
            );
        }
        assert!(
            database
                .query_row("SELECT 1 AS other", [], decode_type_arity)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn a_malformed_value_type_suffix_degrades_to_the_bare_name() -> Result<(), StoreError> {
        let database = rusqlite::Connection::open_in_memory()?;
        for (stored, expected) in [
            ("Item`1", Some("Item`1")),
            ("Item", Some("Item")),
            ("Item`64", Some("Item")),
            ("Item`01", Some("Item")),
            ("Task`0", None),
            ("`1", None),
        ] {
            let decoded = database.query_row("SELECT ?1 AS value_type", [stored], |row| {
                Ok(decode_value_type(row))
            })??;
            assert_eq!(decoded.as_deref(), expected, "{stored}");
        }
        Ok(())
    }
}
