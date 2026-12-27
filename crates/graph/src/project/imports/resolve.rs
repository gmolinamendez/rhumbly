use crate::{GraphBuilder, GraphError, NodeId, project::nodes::file_node_id};
use rhumbly_core::{Language, RelativePath};
use rhumbly_store::StoredImport;
use std::path::Path;

const SCRIPT_EXTENSIONS: &[&str] = &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

pub(super) fn local(
    import: &StoredImport,
    graph: &GraphBuilder,
) -> Result<Option<NodeId>, GraphError> {
    let target = import.target.as_str();
    let source = import.path.as_str();
    let folder = parent(source);
    let (base, extensions, directory_entry) = match import.language {
        Language::TypeScript | Language::JavaScript
            if target.starts_with("./") || target.starts_with("../") =>
        {
            (join(folder, target), SCRIPT_EXTENSIONS, "index")
        }
        Language::Php | Language::Go if target.starts_with("./") || target.starts_with("../") => {
            (join(folder, target), &[][..], "")
        }
        // PHP resolves bare includes through `include_path`; only the sibling file is evidence.
        Language::Php if is_php_file(target) => (join(folder, target), &[][..], ""),
        Language::Python => (python_path(folder, target), &["py", "pyi"][..], "__init__"),
        Language::Rust => return rust_file(source, target, &|path| lookup(path, graph)),
        _ => return Ok(None),
    };
    let Some(base) = base else {
        return Ok(None);
    };
    if let Some(id) = lookup(&base, graph)? {
        return Ok(Some(id));
    }
    if Path::new(&base).extension().is_some() {
        return Ok(None);
    }
    by_extension(&base, extensions, directory_entry, graph)
}

/// Whether the import names a module inside the repository, so an unresolved target must not
/// be reported as an external package.
pub(super) fn is_local_spelling(import: &StoredImport) -> bool {
    let target = import.target.as_str();
    match import.language {
        Language::Rust => ["crate::", "self::", "super::"]
            .iter()
            .any(|prefix| target.starts_with(prefix)),
        Language::Php => target.starts_with('.') || is_php_file(target),
        _ => target.starts_with('.'),
    }
}

fn is_php_file(target: &str) -> bool {
    target.ends_with(".php") || target.ends_with(".phtml")
}

fn lookup(path: &str, graph: &GraphBuilder) -> Result<Option<NodeId>, GraphError> {
    let Ok(path) = RelativePath::new(path) else {
        return Ok(None);
    };
    let id = file_node_id(&path)?;
    Ok(graph.contains_node(&id).then_some(id))
}

fn by_extension(
    base: &str,
    extensions: &[&str],
    directory_entry: &str,
    graph: &GraphBuilder,
) -> Result<Option<NodeId>, GraphError> {
    by_extension_with(base, extensions, directory_entry, &|path| {
        lookup(path, graph)
    })
}

fn by_extension_with<T>(
    base: &str,
    extensions: &[&str],
    directory_entry: &str,
    lookup: &impl Fn(&str) -> Result<Option<T>, GraphError>,
) -> Result<Option<T>, GraphError> {
    let mut match_id = None;
    for extension in extensions {
        for candidate in [
            format!("{base}.{extension}"),
            format!("{base}/{directory_entry}.{extension}"),
        ] {
            if let Some(id) = lookup(&candidate)? {
                if match_id.is_some() {
                    return Ok(None);
                }
                match_id = Some(id);
            }
        }
    }
    Ok(match_id)
}

fn python_path(folder: &str, target: &str) -> Option<String> {
    let module = target.trim_start_matches('.');
    let dots = target.len() - module.len();
    let module = module.replace('.', "/");
    if dots == 0 {
        return Some(module);
    }
    let mut base = folder;
    for _ in 1..dots {
        if base.is_empty() {
            return None;
        }
        base = parent(base);
    }
    join(base, &module)
}

fn rust_file<T>(
    source: &str,
    target: &str,
    lookup: &impl Fn(&str) -> Result<Option<T>, GraphError>,
) -> Result<Option<T>, GraphError> {
    let folder = parent(source);
    let stem = Path::new(source)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    let mut base = if matches!(stem, "lib" | "main" | "mod") {
        folder.to_owned()
    } else {
        join(folder, stem).unwrap_or_default()
    };
    let Some((prefix, mut module)) = target.split_once("::") else {
        return Ok(None);
    };
    match prefix {
        "self" => {}
        "super" => {
            base = parent(&base).to_owned();
            while let Some(rest) = module.strip_prefix("super::") {
                base = parent(&base).to_owned();
                module = rest;
            }
        }
        "crate" => {
            let Some(root) = rust_root(folder, lookup)? else {
                return Ok(None);
            };
            base = root.to_owned();
        }
        _ => return Ok(None),
    }
    let mut candidate = join(&base, &module.replace("::", "/"));
    while let Some(path) = candidate.filter(|path| path.len() > base.len()) {
        if let Some(id) = by_extension_with(&path, &["rs"], "mod", lookup)? {
            return Ok(Some(id));
        }
        candidate = path.rsplit_once('/').map(|(dir, _)| dir.to_owned());
    }
    Ok(None)
}

/// Cargo directories whose files are each their own crate root; `crate::` there never means
/// the enclosing library.
const SEPARATE_CRATE_DIRECTORIES: &[&str] = &["bin", "examples", "tests", "benches"];

fn rust_root<'a, T>(
    mut folder: &'a str,
    lookup: &impl Fn(&str) -> Result<Option<T>, GraphError>,
) -> Result<Option<&'a str>, GraphError> {
    loop {
        for name in ["lib.rs", "main.rs"] {
            if let Some(path) = join(folder, name)
                && lookup(&path)?.is_some()
            {
                return Ok(Some(folder));
            }
        }
        let name = folder.rsplit('/').next().unwrap_or(folder);
        if folder.is_empty() || SEPARATE_CRATE_DIRECTORIES.contains(&name) {
            return Ok(None);
        }
        folder = parent(folder);
    }
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn join(folder: &str, target: &str) -> Option<String> {
    if target.starts_with('/') {
        return None;
    }
    let mut parts: Vec<_> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// Resolves a Rust import spelling against the supplied workspace paths using the graph's local import rules.
pub fn rust_import_file(
    path: &RelativePath,
    target: &str,
    files: &[rhumbly_store::FileRecord],
) -> Option<RelativePath> {
    rust_file(path.as_str(), target, &|candidate| {
        let file = files
            .binary_search_by(|file| file.path.as_str().cmp(candidate))
            .ok()
            .map(|index| files[index].path.clone());
        Ok(file)
    })
    .ok()
    .flatten()
}
