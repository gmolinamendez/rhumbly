//! Shared language and structural extraction data.

use crate::{ByteRange, ExtractedReference, RelativePath, SymbolKind};
use std::{borrow::Cow, path::Path, str::FromStr};
use thiserror::Error;

/// Language understood by a structural extractor.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Language {
    /// Rust.
    Rust,
    /// C#.
    CSharp,
    /// PHP.
    Php,
    /// TypeScript.
    TypeScript,
    /// JavaScript.
    JavaScript,
    /// Python.
    Python,
    /// Go.
    Go,
}

impl Language {
    /// All supported structural languages.
    pub const ALL: [Self; 7] = [
        Self::Rust,
        Self::CSharp,
        Self::Php,
        Self::TypeScript,
        Self::JavaScript,
        Self::Python,
        Self::Go,
    ];

    /// Stable language label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::CSharp => "csharp",
            Self::Php => "php",
            Self::TypeScript => "typescript",
            Self::JavaScript => "javascript",
            Self::Python => "python",
            Self::Go => "go",
        }
    }

    /// Selects the extractor language by file extension.
    pub fn for_path(path: &RelativePath) -> Option<Language> {
        let extension = Path::new(path.as_str()).extension()?.to_str()?;
        match extension.to_ascii_lowercase().as_str() {
            "rs" => Some(Self::Rust),
            "cs" => Some(Self::CSharp),
            "php" | "phtml" => Some(Self::Php),
            "ts" | "tsx" | "mts" | "cts" => Some(Self::TypeScript),
            "js" | "jsx" | "mjs" | "cjs" => Some(Self::JavaScript),
            "py" | "pyi" => Some(Self::Python),
            "go" => Some(Self::Go),
            _ => None,
        }
    }
}

/// The requested language has no structural extractor.
#[derive(Debug, Error)]
#[error("expected one of rust, csharp, php, typescript, javascript, python, go")]
pub struct UnknownLanguage;

impl FromStr for Language {
    type Err = UnknownLanguage;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "ts" => return Ok(Self::TypeScript),
            "js" => return Ok(Self::JavaScript),
            "py" => return Ok(Self::Python),
            _ => {}
        }
        Self::ALL
            .into_iter()
            .find(|lang| lang.as_str() == value)
            .ok_or(UnknownLanguage)
    }
}

/// Selects the extractor language by file extension.
pub fn language_for_path(path: &RelativePath) -> Option<Language> {
    Language::for_path(path)
}

/// Collapses whitespace in the raw self type of a Rust implementation.
pub fn rust_impl_name(text: &str) -> Cow<'_, str> {
    if text.chars().any(char::is_whitespace) {
        Cow::Owned(text.split_whitespace().collect::<Vec<_>>().join(" "))
    } else {
        Cow::Borrowed(text)
    }
}

/// The outcome of an extraction that returned a syntax tree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExtractionStatus {
    /// All supported syntax was processed without error.
    Ok,
    /// Recovery, skipped names or a resource bound left coverage incomplete.
    Partial,
}

/// Maximum number of base names recorded for one type.
pub const MAX_BASES_PER_TYPE: usize = 64;

/// Maximum number of base names recorded for one extraction.
pub const MAX_SYMBOL_BASES: usize = 65_536;

/// Extension receiver recorded for a C# extension on `object` or on a type parameter of the
/// method itself: it applies to every receiver type.
pub const ANY_EXTENSION_RECEIVER: &str = "*";

/// Maximum number of import/export name bindings retained per extraction.
pub const MAX_IMPORT_NAMES: usize = 4096;

/// Extracted definitions and call sites in document order.
#[derive(Debug)]
pub struct Extraction {
    /// Whether extraction was complete.
    pub status: ExtractionStatus,
    /// Number of visited syntax errors and missing nodes.
    pub error_nodes: u32,
    /// Declarations or base names omitted due to invalid data or a resource cap.
    pub skipped_symbols: u32,
    /// Call sites skipped because of invalid data or a resource cap.
    pub skipped_references: u32,
    /// Dynamic call sites excluded from the syntactic reference set.
    pub dynamic_calls: u32,
    /// Call syntax whose callee has no spelled name, such as `(f)(1)`, `f()()` or `foo(...)`.
    pub unsupported_calls: u32,
    /// Syntactically declared definitions.
    pub symbols: Vec<ExtractedSymbol>,
    /// Explicit, syntactic call sites.
    pub references: Vec<ExtractedReference>,
    /// Explicit import specifiers.
    pub imports: Vec<ExtractedImport>,
    /// Names bound by imports or offered by exports. Import bindings are in source order.
    pub import_names: Vec<ExtractedImportName>,
    /// Whether every import and export of the file is represented in `import_names`.
    pub import_names_complete: bool,
}

/// One definition whose certainty is explicit from syntax.
#[derive(Debug)]
pub struct ExtractedSymbol {
    /// Definition kind.
    pub kind: SymbolKind,
    /// Source spelling of the name, with normalized whitespace for raw Rust impl types.
    pub name: String,
    /// Dot-separated enclosing declaration names.
    pub container: Option<String>,
    /// Entire definition node.
    pub range: ByteRange,
    /// Source range of the name.
    pub name_range: ByteRange,
    /// Ordinal of the enclosing symbol, if any.
    pub parent: Option<u32>,
    /// Written base, interface and trait names, normalized to their last segments.
    pub bases: Vec<String>,
    /// First parameter type of a syntactically declared C# extension method, or
    /// [`ANY_EXTENSION_RECEIVER`].
    pub extension_receiver: Option<String>,
    /// Normalized declared type of a field, property or constant, or return type of a method or
    /// function, when it names one plain type.
    pub value_type: Option<String>,
    /// Number of required parameters, including the receiver of an extension method.
    pub param_min: Option<u32>,
    /// Number of declared parameters. A known minimum with no maximum is unbounded.
    pub param_max: Option<u32>,
    /// Number of type parameters a C# type declares. Nested types count their own only.
    pub type_arity: Option<u32>,
}

/// A syntactic import with explicit certainty.
#[derive(Debug)]
pub struct ExtractedImport {
    /// Normalized module or path spelling.
    pub target: String,
    /// Explicit local alias, when present.
    pub alias: Option<String>,
    /// Source evidence for the import.
    pub range: ByteRange,
}

/// One name bound by an import or offered by an export in a single file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExtractedImportName {
    /// Name bound in this file, or `None` if not locally bound.
    pub local: Option<String>,
    /// Name under which this file offers the binding (`"*"` for `export * from`), or `None`.
    pub exported: Option<String>,
    /// Name in the imported module (`"*"` for the module itself), or local name for local exports.
    pub imported: String,
    /// Module specifier as written, or `None` for an export of a name declared in this file.
    pub module: Option<String>,
    /// Source range covering the specifier or declared name.
    pub range: ByteRange,
}
