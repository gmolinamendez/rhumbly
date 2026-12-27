//! Pure module and export resolution for TypeScript, JavaScript and Python import calls.
//!
//! Shared by `rhumbly-search` and `rhumbly-graph` over [`ImportLookup`] so both transports apply
//! identical linking rules and bounds.

mod config_parse;
mod exports;
mod go;
mod jsonc;
mod module;
mod packages;
mod script_named;

pub use config_parse::{parse_go_mod, parse_package_json, parse_tsconfig};
pub use go::{GoModule, GoModules, ResolvedGoImport, is_go_package_file, resolve_go_import_call};

use crate::ImportNames;
use rhumbly_core::{ByteRange, Language, ReceiverKind, RelativePath, SymbolKind};
use std::{collections::BTreeMap, rc::Rc};

/// Maximum byte size of a configuration file read from disk during import resolution (1 MiB).
pub const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// Maximum configuration files read from disk per query during import resolution.
pub const MAX_CONFIG_READS: usize = 64;

/// Parsed subset of a `tsconfig.json` / `jsconfig.json` file.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TsConfig {
    pub extends: Option<String>,
    pub base_url: Option<String>,
    /// `None` when `compilerOptions.paths` was absent; `Some` when present (replaces parent).
    pub paths: Option<Rc<PathEntries>>,
}

/// Patterns of `compilerOptions.paths` with their targets, in file order.
pub type PathEntries = Vec<(String, Vec<String>)>;

/// Parsed subset of a repository `package.json` file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackageManifest {
    pub dir: String,
    pub source: Option<String>,
    pub types: Option<String>,
    pub module: Option<String>,
    pub main: Option<String>,
}

/// Resolved local target of an import-bound call: defining file and the local export row range.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedImport {
    pub path: RelativePath,
    pub export_range: ByteRange,
}

/// Maximum module hops from the calling file to the defining file.
pub const MAX_IMPORT_HOPS: usize = 8;

/// Maximum distinct files visited while resolving one call.
pub const MAX_IMPORT_FILES: usize = 64;

/// Maximum export-graph transitions per call, bounding diamond fan-out.
const MAX_IMPORT_STEPS: usize = 512;

/// Maximum export rows read while resolving one call.
const MAX_IMPORT_ROWS: usize = 65_536;

const MEMO_CAP: usize = 4_096;

/// Results of one query by calling file, import row, kind of receiver and called name.
#[derive(Default)]
pub struct ImportMemo(BTreeMap<(RelativePath, u32, bool, String), Option<ResolvedImport>>);

/// Read-only access to the pinned generation's file list and stored `import_name` rows.
pub trait ImportLookup {
    /// Error or lookup-interruption signal returned by the caller.
    type Error;

    /// Whether `path` exists as a published file in the pinned generation.
    fn file_exists(&mut self, path: &str) -> Result<bool, Self::Error>;

    /// Stored `import_name` rows for `path`, or `None` when absent or not extracted by a current
    /// extractor.
    fn import_names(&mut self, path: &RelativePath)
    -> Result<Option<Rc<ImportNames>>, Self::Error>;

    /// Parsed `tsconfig.json` / `jsconfig.json` (or extended config) at `path`, or `None` when
    /// absent, stale, oversized, unreadable, or invalid.
    fn tsconfig(&mut self, path: &str) -> Result<Option<Rc<TsConfig>>, Self::Error> {
        let _ = path;
        Ok(None)
    }

    /// Unique repository `package.json` whose `name` equals `name`, or `None` when absent,
    /// ambiguous, stale, oversized, unreadable, or over budget.
    fn package_for(&mut self, name: &str) -> Result<Option<Rc<PackageManifest>>, Self::Error> {
        let _ = name;
        Ok(None)
    }

    /// All `go.mod` modules of the pinned generation, or `None` when unavailable or over budget.
    fn go_modules(&mut self) -> Result<Option<Rc<GoModules>>, Self::Error> {
        Ok(None)
    }
}

/// Resolves like [`resolve_import_call`] and keeps the answer for the other calls of the file.
pub fn resolve_import_call_once<L: ImportLookup>(
    lookup: &mut L,
    memo: &mut ImportMemo,
    language: Language,
    call_path: &RelativePath,
    receiver: ReceiverKind,
    called_name: &str,
    import_ordinal: u32,
) -> Result<Option<ResolvedImport>, L::Error> {
    let member = receiver == ReceiverKind::Expression;
    let key = (
        call_path.clone(),
        import_ordinal,
        member,
        called_name.to_owned(),
    );
    if let Some(known) = memo.0.get(&key) {
        return Ok(known.clone());
    }
    let resolved = resolve_import_call(
        lookup,
        language,
        call_path,
        receiver,
        called_name,
        import_ordinal,
    )?;
    if memo.0.len() < MEMO_CAP {
        memo.0.insert(key, resolved.clone());
    }
    Ok(resolved)
}

/// Resolves a call bound to `import_ordinal` in `call_path` to the defining file when module
/// resolution and export traversal prove a unique local target whose name equals `called_name`.
fn resolve_import_call<L: ImportLookup>(
    lookup: &mut L,
    language: Language,
    call_path: &RelativePath,
    receiver: ReceiverKind,
    called_name: &str,
    import_ordinal: u32,
) -> Result<Option<ResolvedImport>, L::Error> {
    if !matches!(
        language,
        Language::TypeScript | Language::JavaScript | Language::Python
    ) {
        return Ok(None);
    }
    if !matches!(receiver, ReceiverKind::None | ReceiverKind::Expression) {
        return Ok(None);
    }
    let Some(caller_imports) = lookup.import_names(call_path)? else {
        return Ok(None);
    };
    let Some(row) = find_ordinal(&caller_imports.rows, import_ordinal) else {
        return Ok(None);
    };
    let Some(specifier) = row.module.as_deref() else {
        return Ok(None);
    };
    if !valid_text(specifier) || !valid_text(&row.imported) {
        return Ok(None);
    }
    exports::resolve(
        lookup,
        language,
        call_path,
        receiver,
        called_name,
        specifier,
        &row.imported,
    )
}

/// Picks the function whose name stands exactly where the export row says. A definition that only
/// shares the name, such as a function inside a callback, is never taken.
pub fn select_imported_definition<'a, T>(
    resolved: &ResolvedImport,
    called_name: &str,
    candidates: impl IntoIterator<Item = &'a T>,
    meta: impl Fn(
        &T,
    ) -> (
        &RelativePath,
        Option<&str>,
        &str,
        SymbolKind,
        Option<ByteRange>,
    ),
) -> Option<&'a T> {
    let mut exact = candidates.into_iter().filter(|candidate| {
        let (path, container, name, _, name_range) = meta(candidate);
        path == &resolved.path
            && container.is_none()
            && name == called_name
            && name_range == Some(resolved.export_range)
    });
    let target = exact.next()?;
    (exact.next().is_none() && meta(target).3 == SymbolKind::Function).then_some(target)
}

fn find_ordinal(
    rows: &[crate::StoredImportName],
    ordinal: u32,
) -> Option<&crate::StoredImportName> {
    if let Ok(index) = usize::try_from(ordinal)
        && let Some(row) = rows.get(index)
        && row.ordinal == ordinal
    {
        return Some(row);
    }
    rows.iter().find(|row| row.ordinal == ordinal)
}

fn valid_text(value: &str) -> bool {
    !value.is_empty() && value.len() <= 1024 && !value.contains('\0')
}
