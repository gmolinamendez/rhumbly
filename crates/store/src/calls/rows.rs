use crate::{
    ExtractionState, StoreError, SymbolCandidate,
    lookup::PublishedPath,
    symbols::{
        SymbolRow, decode_arity, decode_range, decode_status, decode_type_arity, decode_value_type,
    },
};
use rhumbly_core::{
    ByteRange, ContentHash, Language, MAX_IMPORT_NAMES, PathHead, PlainScope, ReceiverKind,
    ReceiverPath, ReferenceKind, RelativePath, split_arity,
};
use rusqlite::{Row, types::ValueRef};

/// A definition in the pinned generation with its extraction-local identity.
#[derive(Clone, Debug)]
pub struct CallDefinition {
    /// Definition metadata and source provenance.
    pub symbol: SymbolCandidate,
    /// Identifier of the extraction that produced the definition.
    pub extraction_id: i64,
    /// Definition identity within the extraction.
    pub ordinal: u32,
    /// Completeness of the source extraction.
    pub status: ExtractionState,
    /// Short receiver type for C# extension methods, when declared.
    pub extension_receiver: Option<String>,
    /// Declared type of a member value, when available.
    pub value_type: Option<String>,
    /// Number of required parameters, when known.
    pub param_min: Option<u8>,
    /// Number of declared parameters. A known minimum with no maximum is unbounded.
    pub param_max: Option<u8>,
    /// Number of type parameters of a C# type, when known.
    pub type_arity: Option<u8>,
    /// Number of type parameters of the C# type that declares this member, when known.
    pub owner_type_arity: Option<u8>,
}

impl SymbolRow {
    pub(super) fn call_definition(&self, path: &PublishedPath) -> CallDefinition {
        CallDefinition {
            symbol: self.at(path),
            extraction_id: self.extraction_id,
            ordinal: self.ordinal,
            status: self.status,
            extension_receiver: self.extension_receiver.clone(),
            value_type: self.value_type.clone(),
            param_min: self.arity.map(|(min, _)| min),
            param_max: self.arity.and_then(|(_, max)| max),
            type_arity: self.type_arity,
            owner_type_arity: self.owner_type_arity,
        }
    }
}

/// A syntactic reference stored within one extraction.
#[derive(Clone, Debug)]
pub struct StoredReference {
    /// Syntactic role of the reference.
    pub kind: ReferenceKind,
    /// Syntactic form of the callee receiver.
    pub receiver: ReceiverKind,
    /// Syntactic type hint for an expression receiver.
    pub receiver_type: Option<String>,
    /// Encoded receiver chain or static type head.
    pub receiver_path: Option<String>,
    /// Full name of the PHP class written before `::`, segments joined by `\`. For an
    /// expression, the class that its static chain starts from.
    pub receiver_class: Option<String>,
    /// Lexical scope established during extraction for a plain call (`ReceiverKind::None`).
    pub plain_scope: Option<PlainScope>,
    /// Ordinal of the stored `import_name` row proven for this call's callee or receiver.
    pub import_ordinal: Option<u32>,
    /// Number of syntactic arguments, when known.
    pub argument_count: Option<u8>,
    /// Unqualified callee spelling.
    pub name: String,
    /// Plain qualifier with dot-separated segments, when available.
    pub qualifier: Option<String>,
    /// Ordinal of the innermost enclosing definition, if any.
    pub enclosing: Option<u32>,
    /// Whole call expression.
    pub range: ByteRange,
    /// Source range of the callee name.
    pub name_range: ByteRange,
}

impl StoredReference {
    /// The type name written or declared for an expression receiver, when nothing else has to be
    /// resolved to reach it.
    pub fn written_type(&self) -> Option<&str> {
        if let Some(name) = self.receiver_type.as_deref() {
            return Some(split_arity(name).0);
        }
        let path = ReceiverPath::parse(self.receiver_path.as_deref()?)?;
        (path.members.is_empty() && !matches!(path.head, PathHead::Instance(_) | PathHead::Unknown))
            .then_some(path.head.name())
    }
}

/// A syntactic call associated with a file in the pinned generation.
#[derive(Clone, Debug)]
pub struct CallReference {
    /// Published path of the call.
    pub path: RelativePath,
    /// Digest that grounds the ranges.
    pub file_hash: ContentHash,
    /// Versioned extractor label.
    pub extractor: String,
    /// Language recorded by the extractor.
    pub language: Language,
    /// Identifier of the extraction that produced the call.
    pub extraction_id: i64,
    /// Position of the call within its extraction.
    pub ordinal: u32,
    /// Source-derived call metadata.
    pub reference: StoredReference,
    /// Innermost enclosing definition, when the reference has one.
    pub enclosing: Option<CallDefinition>,
}

/// Calls matching a name, bounded before expansion to published paths.
#[derive(Debug, Default)]
pub struct ReferenceScan {
    /// Calls ordered by exact spelling, path bytes, start byte and ordinal.
    /// The order is global only within the examined rows.
    pub sites: Vec<CallReference>,
    /// Name-index rows read, including rows the case filter rejected.
    pub examined: usize,
    /// The row limit stopped the scan, or expansion produced more sites than the limit.
    pub cap_hit: bool,
    /// Extractions whose content has more published paths than one lookup expands.
    pub omitted_paths: usize,
    /// Stored rows skipped because they violate the call-site contract.
    pub invalid: usize,
}

/// Definitions matching a name, bounded before expansion to published paths.
#[derive(Debug, Default)]
pub struct DefinitionScan {
    /// Definitions ordered by exact spelling, path bytes, start byte and ordinal.
    /// The order is global only within the examined rows.
    pub definitions: Vec<CallDefinition>,
    /// The row limit stopped the scan, or expansion produced more definitions than the limit.
    pub cap_hit: bool,
    /// Extractions whose content has more published paths than one lookup expands.
    pub omitted_paths: usize,
    /// Stored rows skipped because they violate the definition contract.
    pub invalid: usize,
}

/// Calls of one extraction in ordinal order.
#[derive(Debug, Default)]
pub struct ExtractionScan {
    /// Decoded calls.
    pub references: Vec<StoredReference>,
    /// Stored rows skipped because they violate the call-site contract.
    pub invalid: usize,
}

// Shared prefix of REFERENCE_ROWS and by_extraction. The hint is last in both.
const KIND: usize = 0;
const RECEIVER: usize = 1;
const NAME: usize = 2;
const QUALIFIER: usize = 3;
const ENCLOSING_ORDINAL: usize = 4;
const START_BYTE: usize = 5;
const NAME_START: usize = 7;
const RECEIVER_TYPE: &str = "receiver_type";

// Additional columns of REFERENCE_ROWS, before the shared receiver_type suffix.
const EXTRACTOR: usize = 9;
const LANGUAGE: usize = 10;
const EXTRACTION_ID: usize = 11;
const ORDINAL: usize = 12;
const ENCLOSING_KIND: usize = 13;
const ENCLOSING_NAME: usize = 14;
const ENCLOSING_CONTAINER: usize = 15;
const ENCLOSING_START: usize = 16;
const ENCLOSING_NAME_START: usize = 18;

fn decode_argument_count(row: &Row<'_>) -> rusqlite::Result<Option<u8>> {
    let value = row.get_ref("argument_count")?;
    Ok(value
        .as_i64()
        .ok()
        .and_then(|count| u8::try_from(count).ok()))
}

fn decode_import_ordinal(row: &Row<'_>) -> rusqlite::Result<Option<u32>> {
    let value = row.get_ref("import_ordinal")?;
    Ok(value
        .as_i64()
        .ok()
        .and_then(|ordinal| u32::try_from(ordinal).ok())
        .filter(|&ordinal| (ordinal as usize) < MAX_IMPORT_NAMES))
}

pub(super) fn reference_select_columns() -> &'static str {
    "r.kind, r.receiver, r.name, r.qualifier, r.enclosing_ordinal,
     r.start_byte, r.end_byte, r.name_start, r.name_end,
     r.receiver_type, r.receiver_path, r.argument_count, r.receiver_class, r.plain_scope, r.import_ordinal"
}

pub(super) fn decode_reference(row: &Row<'_>) -> Result<StoredReference, StoreError> {
    Ok(StoredReference {
        kind: row.get::<_, String>(KIND)?.parse()?,
        receiver: row.get::<_, String>(RECEIVER)?.parse()?,
        name: row.get(NAME)?,
        qualifier: row.get(QUALIFIER)?,
        enclosing: row.get(ENCLOSING_ORDINAL)?,
        range: decode_range(row, START_BYTE).ok_or(StoreError::InvalidCallSite)?,
        name_range: decode_range(row, NAME_START).ok_or(StoreError::InvalidCallSite)?,
        receiver_type: row.get(RECEIVER_TYPE)?,
        argument_count: decode_argument_count(row)?,
        receiver_class: row.get("receiver_class")?,
        // An unknown value proves nothing. The call itself is intact.
        plain_scope: row
            .get::<_, Option<String>>("plain_scope")?
            .and_then(|value| value.parse().ok()),
        import_ordinal: decode_import_ordinal(row)?,
        receiver_path: match row.get_ref("receiver_path")? {
            ValueRef::Null => None,
            // Keep a malformed value distinguishable from an absent path. The resolver
            // can fall back to the direct hint without discarding the reference.
            value => Some(value.as_str().unwrap_or_default().to_owned()),
        },
    })
}

/// A call row with its enclosing definition, before its content expands to published paths.
pub(super) struct ReferenceRow {
    pub(super) reference: StoredReference,
    extractor: String,
    language: Language,
    pub(super) extraction_id: i64,
    ordinal: u32,
    enclosing: Option<SymbolRow>,
}

impl ReferenceRow {
    pub(super) fn decode(row: &Row<'_>) -> Result<Self, StoreError> {
        let reference = decode_reference(row)?;
        let extractor: String = row.get(EXTRACTOR)?;
        let language_label: String = row.get(LANGUAGE)?;
        let language = language_label
            .parse()
            .map_err(|_| StoreError::InvalidCallSite)?;
        let extraction_id = row.get(EXTRACTION_ID)?;
        let enclosing = match (
            reference.enclosing,
            row.get::<_, Option<String>>(ENCLOSING_KIND)?,
        ) {
            (None, _) => None,
            (Some(ordinal), Some(kind)) => Some(SymbolRow {
                kind: kind.parse()?,
                name: row.get(ENCLOSING_NAME)?,
                container: row.get(ENCLOSING_CONTAINER)?,
                range: decode_range(row, ENCLOSING_START),
                name_range: decode_range(row, ENCLOSING_NAME_START),
                extractor: extractor.clone(),
                language: language_label,
                extraction_id,
                ordinal,
                status: decode_status(row)?,
                extension_receiver: row.get("extension_receiver")?,
                value_type: decode_value_type(row)?,
                arity: decode_arity(row)?,
                type_arity: decode_type_arity(row)?,
                owner_type_arity: None,
            }),
            (Some(_), None) => return Err(StoreError::InvalidCallSite),
        };
        Ok(Self {
            reference,
            extractor,
            language,
            extraction_id,
            ordinal: row.get(ORDINAL)?,
            enclosing,
        })
    }

    pub(super) fn at(&self, path: &PublishedPath) -> CallReference {
        CallReference {
            path: path.path.clone(),
            file_hash: path.hash,
            extractor: self.extractor.clone(),
            language: self.language,
            extraction_id: self.extraction_id,
            ordinal: self.ordinal,
            reference: self.reference.clone(),
            enclosing: self
                .enclosing
                .as_ref()
                .map(|symbol| symbol.call_definition(path)),
        }
    }
}

#[cfg(test)]
mod argument_count_tests {
    use super::*;

    #[test]
    fn invalid_argument_count_decodes_as_unknown() -> rusqlite::Result<()> {
        let database = rusqlite::Connection::open_in_memory()?;
        for value in ["-1", "256", "'1'", "1.5", "X'31'", "NULL"] {
            let sql = format!("SELECT {value} AS argument_count");
            assert_eq!(database.query_row(&sql, [], decode_argument_count)?, None);
        }
        Ok(())
    }

    #[test]
    fn missing_argument_count_is_a_column_error() -> rusqlite::Result<()> {
        let database = rusqlite::Connection::open_in_memory()?;
        let result = database.query_row("SELECT NULL", [], decode_argument_count);
        assert!(
            matches!(result, Err(rusqlite::Error::InvalidColumnName(name)) if name == "argument_count")
        );
        Ok(())
    }
}
