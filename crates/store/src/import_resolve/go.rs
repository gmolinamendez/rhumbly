//! Pure Go module (`go.mod`) resolution for repository package imports.

use super::{
    ImportLookup, find_ordinal,
    module::{join_dir, parent_dir},
    valid_text,
};
use rhumbly_core::{ReceiverKind, RelativePath};

/// One parsed `go.mod` in the pinned generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoModule {
    /// Directory containing `go.mod` (`""` for the repository root).
    pub dir: String,
    /// Value of the `module` directive.
    pub module_path: String,
}

/// All `go.mod` files of the pinned generation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GoModules {
    /// Verified, validly parsed `go.mod` modules.
    pub modules: Vec<GoModule>,
    /// Directories of every `go.mod` present in the generation (even if stale/invalid), used to
    /// prevent an outer module from reaching into a nested module's subtree.
    pub all_mod_dirs: Vec<String>,
}

/// Resolved repository Go package folder and the local package identifier used by the call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedGoImport {
    pub target_dir: String,
    pub local_pkg: String,
}

/// Whether `path` is a non-`_test.go` Go file directly inside `dir`.
pub fn is_go_package_file(path: &RelativePath, dir: &str) -> bool {
    let text = path.as_str();
    !text.ends_with("_test.go") && parent_dir(text) == dir
}

/// Resolves a Go call's `import_ordinal` to a repository package directory via `go.mod` files.
///
/// Does not use `import_names_complete`. Returns `None` for standard library imports, external
/// dependencies, missing/invalid `go.mod`, ambiguous module paths, or folders owned by a nested
/// `go.mod`.
pub fn resolve_go_import_call<L: ImportLookup>(
    lookup: &mut L,
    call_path: &RelativePath,
    receiver: ReceiverKind,
    import_ordinal: u32,
) -> Result<Option<ResolvedGoImport>, L::Error> {
    if receiver != ReceiverKind::Expression {
        return Ok(None);
    }
    let Some(caller_imports) = lookup.import_names(call_path)? else {
        return Ok(None);
    };
    let Some(row) = find_ordinal(&caller_imports.rows, import_ordinal) else {
        return Ok(None);
    };
    let (Some(local_pkg), Some(import_path)) = (row.local.as_deref(), row.module.as_deref()) else {
        return Ok(None);
    };
    if row.imported != "*" || !valid_text(local_pkg) || !valid_text(import_path) {
        return Ok(None);
    }
    let Some(go_modules) = lookup.go_modules()? else {
        return Ok(None);
    };
    let Some(target_dir) = resolve_module_dir(&go_modules, import_path) else {
        return Ok(None);
    };
    Ok(Some(ResolvedGoImport {
        target_dir,
        local_pkg: local_pkg.to_owned(),
    }))
}

fn resolve_module_dir(go_modules: &GoModules, import_path: &str) -> Option<String> {
    let mut best: Option<(&GoModule, &str)> = None;
    let mut tied = false;
    for module in &go_modules.modules {
        let rest = if import_path == module.module_path {
            ""
        } else if let Some(rest) = import_path.strip_prefix(&module.module_path)
            && let Some(sub) = rest.strip_prefix('/')
        {
            sub
        } else {
            continue;
        };
        match best {
            None => best = Some((module, rest)),
            Some((current, _)) if module.module_path.len() > current.module_path.len() => {
                best = Some((module, rest));
                tied = false;
            }
            Some((current, _)) if module.module_path.len() == current.module_path.len() => {
                tied = true;
            }
            Some(_) => {}
        }
    }
    if tied {
        return None;
    }
    let (module, rest) = best?;
    if !rest.is_empty() && !valid_rest_path(rest) {
        return None;
    }
    let target_dir = join_dir(&module.dir, rest);
    // A folder below another go.mod belongs to that nested module, not an outer one.
    let owned_by_nested = go_modules
        .all_mod_dirs
        .iter()
        .any(|other| other.len() > module.dir.len() && is_dir_within(&target_dir, other));
    (!owned_by_nested).then_some(target_dir)
}

fn valid_rest_path(rest: &str) -> bool {
    !rest.contains(['\0', '\\'])
        && rest
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

fn is_dir_within(dir: &str, ancestor: &str) -> bool {
    if ancestor.is_empty() {
        return true;
    }
    dir == ancestor
        || dir
            .strip_prefix(ancestor)
            .is_some_and(|rest| rest.starts_with('/'))
}
