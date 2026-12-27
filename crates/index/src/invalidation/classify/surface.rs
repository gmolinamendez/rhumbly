use rhumbly_core::{ExtractedSymbol, Extraction, ExtractionStatus, SymbolKind};
use serde::Serialize;
use std::cmp::Ordering;

/// Position-independent declaration signature surface for one symbol.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SymbolSurface {
    /// Definition kind.
    pub kind: SymbolKind,
    /// Declared name.
    pub name: String,
    /// Enclosing container chain.
    pub container: Option<String>,
    /// Sorted declared base/interface/trait names.
    pub bases: Vec<String>,
    /// C# extension receiver type hint.
    pub extension_receiver: Option<String>,
    /// Declared member or return value type hint.
    pub value_type: Option<String>,
    /// Minimum parameter arity.
    pub param_min: Option<u32>,
    /// Maximum parameter arity (`None` if unbounded or unknown).
    pub param_max: Option<u32>,
    /// Generic type parameter arity.
    pub type_arity: Option<u32>,
}

impl Ord for SymbolSurface {
    fn cmp(&self, other: &Self) -> Ordering {
        (
            self.kind.as_str(),
            &self.name,
            &self.container,
            &self.bases,
            &self.extension_receiver,
            &self.value_type,
            self.param_min,
            self.param_max,
            self.type_arity,
        )
            .cmp(&(
                other.kind.as_str(),
                &other.name,
                &other.container,
                &other.bases,
                &other.extension_receiver,
                &other.value_type,
                other.param_min,
                other.param_max,
                other.type_arity,
            ))
    }
}

impl PartialOrd for SymbolSurface {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Structural symbol surface captured from a file extraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractionSnapshot {
    /// Completeness of the extraction (`Ok` or `Partial`).
    pub status: ExtractionStatus,
    /// Sorted declaration surfaces (independent of byte offsets).
    pub symbols: Vec<SymbolSurface>,
}

impl ExtractionSnapshot {
    /// Converts a core [`Extraction`] into a position-independent [`ExtractionSnapshot`].
    pub fn from_extraction(extraction: &Extraction) -> Self {
        Self::from_surfaces(
            extraction.status,
            symbol_surfaces_from_extraction(extraction),
        )
    }

    /// Builds a normalized [`ExtractionSnapshot`] from pre-extracted symbol surfaces.
    pub fn from_surfaces(status: ExtractionStatus, mut symbols: Vec<SymbolSurface>) -> Self {
        symbols.sort();
        Self { status, symbols }
    }
}

/// Before/after extraction snapshots for a modified or added source file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BeforeAfterExtraction {
    /// Extraction from the pinned generation before the change.
    pub before: Option<ExtractionSnapshot>,
    /// Extraction from the current workspace file after the change.
    pub after: Option<ExtractionSnapshot>,
}

impl BeforeAfterExtraction {
    /// Creates a pair from optional before/after [`Extraction`] values.
    pub fn new(before: Option<&Extraction>, after: Option<&Extraction>) -> Self {
        Self {
            before: before.map(ExtractionSnapshot::from_extraction),
            after: after.map(ExtractionSnapshot::from_extraction),
        }
    }

    /// Creates a pair carrying only the post-edit extraction (for store-backed `before` lookup).
    pub fn after_only(after: &Extraction) -> Self {
        Self {
            before: None,
            after: Some(ExtractionSnapshot::from_extraction(after)),
        }
    }

    /// Creates a pair from pre-built snapshots.
    pub fn from_snapshots(
        before: Option<ExtractionSnapshot>,
        after: Option<ExtractionSnapshot>,
    ) -> Self {
        Self { before, after }
    }
}

/// Extracts a sorted list of position-independent [`SymbolSurface`] values from an [`Extraction`].
pub fn symbol_surfaces_from_extraction(extraction: &Extraction) -> Vec<SymbolSurface> {
    let mut surfaces: Vec<SymbolSurface> =
        extraction.symbols.iter().map(surface_from_symbol).collect();
    surfaces.sort();
    surfaces
}

fn surface_from_symbol(symbol: &ExtractedSymbol) -> SymbolSurface {
    let mut bases = symbol.bases.clone();
    bases.sort();
    SymbolSurface {
        kind: symbol.kind,
        name: symbol.name.clone(),
        container: symbol.container.clone(),
        bases,
        extension_receiver: symbol.extension_receiver.clone(),
        value_type: symbol.value_type.clone(),
        param_min: symbol.param_min,
        param_max: symbol.param_max,
        type_arity: symbol.type_arity,
    }
}
