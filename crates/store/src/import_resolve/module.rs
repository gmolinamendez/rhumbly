use super::{ImportLookup, script_named::resolve_named_script};
use rhumbly_core::{Language, RelativePath};
use std::collections::BTreeSet;

const SCRIPT_EXTENSIONS: &[&str] = &[
    ".ts", ".tsx", ".d.ts", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs",
];

/// Resolves a module specifier written in `from_path` to one published file of the generation.
pub(super) fn resolve_module<L: ImportLookup>(
    language: Language,
    from_path: &RelativePath,
    specifier: &str,
    lookup: &mut L,
) -> Result<Option<RelativePath>, L::Error> {
    match language {
        Language::TypeScript | Language::JavaScript => {
            if is_relative_script(specifier) {
                resolve_script(from_path.as_str(), specifier, &mut |p| {
                    lookup.file_exists(p)
                })
            } else {
                resolve_named_script(lookup, from_path, specifier)
            }
        }
        Language::Python => resolve_python(from_path.as_str(), specifier, &mut |p| {
            lookup.file_exists(p)
        }),
        _ => Ok(None),
    }
}

fn is_relative_script(specifier: &str) -> bool {
    matches!(specifier, "." | "..") || specifier.starts_with("./") || specifier.starts_with("../")
}

/// Resolves a Python submodule `name` inside `package_dir` (`{dir}/{name}.py` or
/// `{dir}/{name}/__init__.py`), returning `None` if absent or ambiguous.
pub(super) fn resolve_python_child<E>(
    package_dir: &str,
    name: &str,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<RelativePath>, E> {
    if !valid_python_segment(name) {
        return Ok(None);
    }
    let base = join_dir(package_dir, name);
    unique_python_file(&base, exists)
}

/// Resolves a Python submodule `module.name` (or `.name`) when `module` itself had no file
/// (PEP 420 namespace package).
pub(super) fn resolve_python_namespace_child<E>(
    from_path: &RelativePath,
    specifier: &str,
    name: &str,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<RelativePath>, E> {
    if !valid_python_segment(name) || specifier.is_empty() {
        return Ok(None);
    }
    let combined = if specifier.ends_with('.') {
        format!("{specifier}{name}")
    } else {
        format!("{specifier}.{name}")
    };
    resolve_python(from_path.as_str(), &combined, exists)
}

pub(super) fn is_python_init(path: &RelativePath) -> bool {
    let text = path.as_str();
    text == "__init__.py" || text.ends_with("/__init__.py")
}

pub(super) fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn resolve_script<E>(
    from_path: &str,
    specifier: &str,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<RelativePath>, E> {
    if !is_relative_script(specifier) || specifier.contains(['\0', '\\']) {
        return Ok(None);
    }
    let dir_only = matches!(specifier, "." | "..")
        || specifier.ends_with('/')
        || specifier.ends_with("/.")
        || specifier.ends_with("/..");
    let Some(base) = normalize_relative(parent_dir(from_path), specifier) else {
        return Ok(None);
    };
    resolve_script_candidate(&base, dir_only, exists)
}

pub(super) fn resolve_script_candidate<E>(
    base: &str,
    dir_only: bool,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<RelativePath>, E> {
    if !dir_only && !base.is_empty() {
        if let Some(found) = try_script_written(base, exists)? {
            return Ok(filter_declaration(found));
        }
        if let Some(found) = resolve_script_extensions(base, exists)? {
            return Ok(Some(found));
        }
    }
    let index_base = join_dir(base, "index");
    resolve_script_extensions(&index_base, exists)
}

pub(super) fn resolve_script_extensions<E>(
    base: &str,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<RelativePath>, E> {
    for ext in SCRIPT_EXTENSIONS {
        let candidate = format!("{base}{ext}");
        if exists(&candidate)? {
            return Ok(filter_declaration(candidate));
        }
    }
    Ok(None)
}

fn try_script_written<E>(
    base: &str,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<String>, E> {
    if let Some((stem, counterparts)) = js_counterparts(base) {
        for ext in counterparts {
            let candidate = format!("{stem}{ext}");
            if exists(&candidate)? {
                return Ok(Some(candidate));
            }
        }
    }
    if exists(base)? {
        return Ok(Some(base.to_owned()));
    }
    Ok(None)
}

fn js_counterparts(base: &str) -> Option<(&str, &'static [&'static str])> {
    base.strip_suffix(".js")
        .map(|stem| (stem, &[".ts", ".tsx"][..]))
        .or_else(|| base.strip_suffix(".jsx").map(|s| (s, &[".tsx", ".ts"][..])))
        .or_else(|| base.strip_suffix(".mjs").map(|s| (s, &[".mts"][..])))
        .or_else(|| base.strip_suffix(".cjs").map(|s| (s, &[".cts"][..])))
}

fn filter_declaration(candidate: String) -> Option<RelativePath> {
    (!candidate.ends_with(".d.ts")
        && !candidate.ends_with(".d.mts")
        && !candidate.ends_with(".d.cts"))
    .then(|| RelativePath::new(candidate).ok())
    .flatten()
}

pub(super) fn normalize_relative(folder: &str, specifier: &str) -> Option<String> {
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for segment in specifier.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn resolve_python<E>(
    from_path: &str,
    specifier: &str,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<RelativePath>, E> {
    if specifier.is_empty()
        || specifier.contains(['/', '\\', '\0'])
        || specifier.chars().any(char::is_whitespace)
    {
        return Ok(None);
    }
    let rest = specifier.trim_start_matches('.');
    let dots = specifier.len() - rest.len();
    if !rest.is_empty() && !rest.split('.').all(valid_python_segment) {
        return Ok(None);
    }
    if dots > 0 {
        return resolve_python_relative(from_path, dots, rest, exists);
    }
    resolve_python_absolute(from_path, rest, exists)
}

fn resolve_python_relative<E>(
    from_path: &str,
    dots: usize,
    rest: &str,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<RelativePath>, E> {
    let mut folder = parent_dir(from_path);
    for _ in 1..dots {
        if folder.is_empty() {
            return Ok(None);
        }
        folder = parent_dir(folder);
    }
    if rest.is_empty() {
        let candidate = join_dir(folder, "__init__.py");
        return Ok(exists(&candidate)?
            .then(|| RelativePath::new(candidate).ok())
            .flatten());
    }
    let base = join_dir(folder, &rest.replace('.', "/"));
    unique_python_file(&base, exists)
}

fn resolve_python_absolute<E>(
    from_path: &str,
    module: &str,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<RelativePath>, E> {
    let rel = module.replace('.', "/");
    let mut roots = vec!["", "src"];
    let top = topmost_non_package(from_path, exists)?;
    if let Some(dir) = top.as_deref()
        && !dir.is_empty()
        && dir != "src"
    {
        roots.push(dir);
    }
    let mut found = BTreeSet::new();
    for root in roots {
        let base = join_dir(root, &rel);
        for candidate in [format!("{base}.py"), format!("{base}/__init__.py")] {
            if exists(&candidate)? {
                found.insert(candidate);
            }
        }
    }
    if found.len() == 1 {
        return Ok(found
            .into_iter()
            .next()
            .and_then(|p| RelativePath::new(p).ok()));
    }
    Ok(None)
}

fn topmost_non_package<E>(
    from_path: &str,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<String>, E> {
    let mut folder = parent_dir(from_path);
    while !folder.is_empty() {
        let init = format!("{folder}/__init__.py");
        if exists(&init)? {
            folder = parent_dir(folder);
        } else {
            return Ok(Some(folder.to_owned()));
        }
    }
    Ok(None)
}

fn unique_python_file<E>(
    base: &str,
    exists: &mut impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<RelativePath>, E> {
    let file = format!("{base}.py");
    let init = format!("{base}/__init__.py");
    let has_file = exists(&file)?;
    let has_init = exists(&init)?;
    match (has_file, has_init) {
        (true, false) => Ok(RelativePath::new(file).ok()),
        (false, true) => Ok(RelativePath::new(init).ok()),
        _ => Ok(None),
    }
}

fn valid_python_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !matches!(segment, "." | "..")
        && !segment.contains(['/', '\\', '.', '\0'])
        && !segment.chars().any(char::is_whitespace)
}

pub(super) fn join_dir(dir: &str, rel: &str) -> String {
    if dir.is_empty() {
        rel.to_owned()
    } else if rel.is_empty() {
        dir.to_owned()
    } else {
        format!("{dir}/{rel}")
    }
}
