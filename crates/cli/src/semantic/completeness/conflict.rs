//! Declarations that already use the new name of a rename.

mod namespaces;

use crate::output::escaped;
use rhumbly_adapters::{ExtractLimits, extractor_for, lsp_live::byte_offset_to_utf16_position};
use rhumbly_core::{ByteRange, ExtractedSymbol, Language, RelativePath};
use rhumbly_workspace::{Workspace, open_regular_file};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, io::Read};

/// Edited files read to find the renamed declarations. An override can be in several.
const MAX_FILES: usize = 16;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Serialize)]
pub(super) struct Conflict {
    path: RelativePath,
    container: String,
    name: String,
    line: u64,
    overload_possible: bool,
}

/// Checks the container of every declaration that the preview renames.
pub(super) fn find(
    workspace: &Workspace,
    queried: &RelativePath,
    preview: &Value,
    name: &str,
) -> Option<Conflict> {
    let mut files = BTreeMap::<_, (&str, Vec<ByteRange>)>::new();
    for edit in preview["edits"].as_array().into_iter().flatten() {
        let (Some(path), Some(hash)) = (edit["path"].as_str(), edit["file_hash"].as_str()) else {
            continue;
        };
        let (Ok(path), Some(range)) = (RelativePath::new(path), byte_range(&edit["byte_range"]))
        else {
            continue;
        };
        // The queried file sorts first: its declaration is the one asked about.
        let entry = files.entry((path != *queried, path));
        entry.or_insert((hash, Vec::new())).1.push(range);
    }
    files
        .iter()
        .take(MAX_FILES)
        .find_map(|((_, path), (hash, edits))| {
            let source = read_edited(workspace, path, hash)?;
            in_file(path, &source, edits, name)
        })
}

fn byte_range(value: &Value) -> Option<ByteRange> {
    ByteRange::new(value["start"].as_u64()?, value["end"].as_u64()?).ok()
}

/// The text of the file, unless it changed since the preview.
fn read_edited(workspace: &Workspace, path: &RelativePath, hash: &str) -> Option<String> {
    let file = open_regular_file(&workspace.root, path).ok().flatten()?;
    let mut source = String::new();
    file.take(MAX_FILE_BYTES).read_to_string(&mut source).ok()?;
    (blake3::hash(source.as_bytes()).to_hex().as_str() == hash).then_some(source)
}

fn in_file(path: &RelativePath, source: &str, edits: &[ByteRange], name: &str) -> Option<Conflict> {
    let language = Language::for_path(path)?;
    let symbols = extractor_for(language)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .ok()?
        .symbols;
    let renamed = |symbol: &ExtractedSymbol| {
        let declared = symbol.name_range;
        edits.iter().any(|edit| {
            // An edit can replace the name or only a part of it.
            declared.start() <= edit.start() && edit.end() <= declared.end()
                || edit.start() <= declared.start() && declared.end() <= edit.end()
        })
    };
    let existing = symbols
        .iter()
        .filter(|symbol| renamed(symbol))
        .find_map(|declaration| {
            symbols.iter().find(|symbol| {
                !renamed(symbol)
                    && symbol.container == declaration.container
                    && namespaces::collide(language, declaration.kind, symbol, name)
            })
        })?;
    let start = usize::try_from(existing.name_range.start()).ok()?;
    let line = byte_offset_to_utf16_position(source, start)?.line;
    Some(Conflict {
        container: existing
            .container
            .clone()
            .unwrap_or_else(|| path.as_str().to_owned()),
        path: path.clone(),
        name: existing.name.clone(),
        line: u64::from(line) + 1,
        overload_possible: matches!(language, Language::CSharp | Language::TypeScript),
    })
}

pub(super) fn warning(conflict: &Value, queried: &str) -> String {
    let (Some(container), Some(name), Some(line), Some(path)) = (
        conflict["container"].as_str(),
        conflict["name"].as_str(),
        conflict["line"].as_u64(),
        conflict["path"].as_str(),
    ) else {
        return String::new();
    };
    let label = if conflict["overload_possible"] == true {
        "conflict to check"
    } else {
        "conflict"
    };
    let place = if path == queried || path == container {
        String::new()
    } else {
        format!(" of {}", escaped(path))
    };
    format!(
        "{label}: {} already declares {} at line {line}{place}\n",
        escaped(container),
        escaped(name)
    )
}
