//! Bounded decoding of SCIP protobuf indexes, positions, and symbol strings.

mod position;
mod range;
pub mod symbol;
mod wire;

pub use position::{PositionEncoding, PositionError, Positions, byte_range};
use range::OccurrenceRange;
use thiserror::Error;
use wire::Wire;

/// Maximum SCIP index byte size accepted by [`decode`].
pub const MAX_INPUT: usize = 512 * 1024 * 1024;
const MAX_OCCURRENCES: usize = 2_000_000;
const MAX_SYMBOLS: usize = 2_000_000;
const MAX_RELATIONSHIPS: usize = 1_000_000;

#[derive(Clone, Copy)]
struct Limits {
    input: usize,
    documents: usize,
    total_occurrences: usize,
    total_symbols: usize,
    total_relationships: usize,
}

const LIMITS: Limits = Limits {
    input: MAX_INPUT,
    documents: 200_000,
    total_occurrences: 20_000_000,
    total_symbols: 20_000_000,
    total_relationships: 20_000_000,
};

/// Errors returned while decoding a SCIP protobuf payload.
#[derive(Debug, Error)]
pub enum ScipError {
    /// A structural or size bound was exceeded.
    #[error("SCIP {0} exceeds its limit")]
    Limit(&'static str),
    /// The protobuf wire encoding was invalid.
    #[error("malformed SCIP protobuf: {0}")]
    Malformed(&'static str),
    /// A string field contained invalid UTF-8.
    #[error("SCIP string is not UTF-8")]
    Utf8(#[from] std::str::Utf8Error),
}

/// Decoded SCIP index borrowing strings from the raw protobuf buffer.
#[derive(Debug, Default)]
pub struct Index<'a> {
    /// Index-level metadata.
    pub metadata: Metadata<'a>,
    /// Documents contained in the index.
    pub documents: Vec<Document<'a>>,
}

/// Index-level metadata from a SCIP header.
#[derive(Debug, Default)]
pub struct Metadata<'a> {
    /// Indexing tool name.
    pub tool_name: &'a str,
    /// Indexing tool version.
    pub tool_version: &'a str,
    /// URI of the indexed project root.
    pub project_root: &'a str,
    /// Raw `TextDocumentEncoding` wire value.
    pub text_document_encoding: u64,
}

/// Decoded SCIP document.
#[derive(Debug, Default)]
pub struct Document<'a> {
    /// Repository-relative document path.
    pub relative_path: &'a str,
    /// Symbol occurrences within this document.
    pub occurrences: Vec<Occurrence<'a>>,
    /// Symbol definitions and their relationships declared in this document.
    pub symbols: Vec<SymbolInformation<'a>>,
    /// Document language identifier.
    pub language: &'a str,
    /// Position encoding used by occurrences in this document.
    pub position_encoding: PositionEncoding,
}

/// Symbol occurrence within a SCIP document.
#[derive(Debug, Default)]
pub struct Occurrence<'a> {
    /// Start/end line-character coordinates (`[line, start, end]` or `[line, start, end_line, end]`).
    pub range: Option<Vec<u32>>,
    /// Enclosing range coordinates in the same format as `range`, when present and valid.
    pub enclosing_range: Option<Vec<u32>>,
    /// SCIP symbol string.
    pub symbol: &'a str,
    /// Bitmask of `SymbolRole` flags.
    pub symbol_roles: u64,
}

/// Symbol metadata and relationships recorded on a SCIP document.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SymbolInformation<'a> {
    /// SCIP symbol string.
    pub symbol: &'a str,
    /// Semantic relationships from this symbol to other symbols.
    pub relationships: Vec<Relationship<'a>>,
}

/// Directed relationship from a `SymbolInformation` to a target symbol.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Relationship<'a> {
    /// Target SCIP symbol string.
    pub symbol: &'a str,
    /// Target is referenced by this symbol.
    pub is_reference: bool,
    /// This symbol implements the target symbol.
    pub is_implementation: bool,
    /// Target is the type definition of this symbol.
    pub is_type_definition: bool,
}

/// Decodes a SCIP index. Strings borrow from the input.
pub fn decode(bytes: &[u8]) -> Result<Index<'_>, ScipError> {
    decode_within(bytes, LIMITS)
}

fn decode_within(bytes: &[u8], limits: Limits) -> Result<Index<'_>, ScipError> {
    if bytes.len() > limits.input {
        return Err(ScipError::Limit("input"));
    }
    let mut index = Index::default();
    let mut total_occurrences = 0usize;
    let mut total_symbols = 0usize;
    let mut total_relationships = 0usize;
    let mut wire = Wire::new(bytes);
    while let Some((number, field)) = wire.field()? {
        match number {
            1 => metadata(field.bytes()?, &mut index.metadata)?,
            2 => {
                if index.documents.len() == limits.documents {
                    return Err(ScipError::Limit("document count"));
                }
                let document = document(field.bytes()?)?;
                total_occurrences += document.occurrences.len();
                if total_occurrences > limits.total_occurrences {
                    return Err(ScipError::Limit("total occurrences"));
                }
                total_symbols += document.symbols.len();
                if total_symbols > limits.total_symbols {
                    return Err(ScipError::Limit("total symbols"));
                }
                total_relationships = total_relationships.saturating_add(
                    document
                        .symbols
                        .iter()
                        .map(|s| s.relationships.len())
                        .sum::<usize>(),
                );
                if total_relationships > limits.total_relationships {
                    return Err(ScipError::Limit("total relationships"));
                }
                index.documents.push(document);
            }
            _ => {}
        }
    }
    Ok(index)
}

fn metadata<'a>(bytes: &'a [u8], metadata: &mut Metadata<'a>) -> Result<(), ScipError> {
    let mut wire = Wire::new(bytes);
    while let Some((number, field)) = wire.field()? {
        match number {
            2 => {
                let mut tool = Wire::new(field.bytes()?);
                while let Some((number, field)) = tool.field()? {
                    match number {
                        1 => metadata.tool_name = field.string()?,
                        2 => metadata.tool_version = field.string()?,
                        _ => {}
                    }
                }
            }
            3 => metadata.project_root = field.string()?,
            4 => metadata.text_document_encoding = field.integer()?,
            _ => {}
        }
    }
    Ok(())
}

fn document(bytes: &[u8]) -> Result<Document<'_>, ScipError> {
    let mut document = Document::default();
    let mut wire = Wire::new(bytes);
    while let Some((number, field)) = wire.field()? {
        match number {
            1 => document.relative_path = field.string()?,
            2 => {
                if document.occurrences.len() == MAX_OCCURRENCES {
                    return Err(ScipError::Limit("occurrences per document"));
                }
                document.occurrences.push(occurrence(field.bytes()?)?);
            }
            3 => {
                if document.symbols.len() == MAX_SYMBOLS {
                    return Err(ScipError::Limit("symbols per document"));
                }
                document.symbols.push(symbol_information(field.bytes()?)?);
            }
            4 => document.language = field.string()?,
            6 => document.position_encoding = PositionEncoding::from_wire(field.integer()?),
            _ => {}
        }
    }
    Ok(document)
}

fn occurrence(bytes: &[u8]) -> Result<Occurrence<'_>, ScipError> {
    let mut occurrence = Occurrence::default();
    let mut range = OccurrenceRange::default();
    let mut enclosing_range = OccurrenceRange::default();
    let mut wire = Wire::new(bytes);
    while let Some((number, field)) = wire.field()? {
        match number {
            1 => range.extend_legacy(field)?,
            2 => occurrence.symbol = field.string()?,
            3 => occurrence.symbol_roles = field.integer()?,
            7 => enclosing_range.extend_legacy(field)?,
            // SCIP Occurrence typed range fields:
            // https://github.com/sourcegraph/scip/blob/main/scip.proto#L666
            // single_line_range = 8, multi_line_range = 9,
            // single_line_enclosing_range = 10, multi_line_enclosing_range = 11.
            8 => range.read_typed(field.bytes()?, 3)?,
            9 => range.read_typed(field.bytes()?, 4)?,
            10 => enclosing_range.read_typed(field.bytes()?, 3)?,
            11 => enclosing_range.read_typed(field.bytes()?, 4)?,
            _ => {}
        }
    }
    occurrence.range = range.finish();
    occurrence.enclosing_range = enclosing_range.finish();
    Ok(occurrence)
}

fn symbol_information(bytes: &[u8]) -> Result<SymbolInformation<'_>, ScipError> {
    let mut info = SymbolInformation::default();
    let mut wire = Wire::new(bytes);
    while let Some((number, field)) = wire.field()? {
        match number {
            1 => info.symbol = field.string()?,
            4 => {
                if info.relationships.len() == MAX_RELATIONSHIPS {
                    return Err(ScipError::Limit("relationships per symbol"));
                }
                info.relationships.push(relationship(field.bytes()?)?);
            }
            _ => {}
        }
    }
    Ok(info)
}

fn relationship(bytes: &[u8]) -> Result<Relationship<'_>, ScipError> {
    let mut rel = Relationship::default();
    let mut wire = Wire::new(bytes);
    while let Some((number, field)) = wire.field()? {
        match number {
            1 => rel.symbol = field.string()?,
            2 => rel.is_reference = field.integer()? != 0,
            3 => rel.is_implementation = field.integer()? != 0,
            4 => rel.is_type_definition = field.integer()? != 0,
            _ => {}
        }
    }
    Ok(rel)
}

#[cfg(test)]
mod tests;
