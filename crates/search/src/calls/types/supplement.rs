use crate::symbols::SymbolProvenance;
use rhumbly_core::{ByteRange, Language, RelativePath};

/// Declarations of a queried method on base types matched by name. No link: their callers may
/// run the method.
#[derive(Debug, Default)]
pub struct BaseDeclarations {
    /// Qualified names, the nearest base type first.
    pub names: Vec<String>,
    /// Further declarations exist, or the search stopped before it saw every base type.
    pub more: bool,
}

/// One line with a whole-identifier occurrence. The range anchors the first retained match.
pub struct TextReference {
    pub path: RelativePath,
    pub language: Language,
    pub line: u64,
    pub column: u64,
    pub range: ByteRange,
    /// False when syntax could not classify the occurrence.
    pub syntax_filtered: bool,
    pub provenance: SymbolProvenance,
}
