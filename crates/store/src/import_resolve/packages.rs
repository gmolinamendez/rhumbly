//! Resolution of non-relative JS/TS specifiers via repository `package.json` manifests.

use super::{
    ImportLookup,
    module::{join_dir, normalize_relative, resolve_script_candidate, resolve_script_extensions},
    script_named::safe_specifier,
};
use rhumbly_core::RelativePath;

pub(super) fn resolve_via_package<L: ImportLookup>(
    lookup: &mut L,
    from_path: &RelativePath,
    specifier: &str,
) -> Result<Option<RelativePath>, L::Error> {
    let Some((pkg_name, subpath)) = split_package_specifier(specifier) else {
        return Ok(None);
    };
    let Some(pkg) = lookup.package_for(pkg_name)? else {
        return Ok(None);
    };
    if is_foreign_fixture(&pkg.dir, from_path.as_str()) {
        return Ok(None);
    }
    if let Some(sub) = subpath {
        return resolve_subpath(lookup, &pkg.dir, sub);
    }
    for entry in [
        pkg.source.as_deref(),
        pkg.types.as_deref(),
        pkg.module.as_deref(),
        pkg.main.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if !safe_specifier(entry) {
            continue;
        }
        let Some(norm) = normalize_relative(&pkg.dir, entry) else {
            continue;
        };
        if let Some(found) = resolve_script_candidate(&norm, false, &mut |p| lookup.file_exists(p))?
        {
            return Ok(Some(found));
        }
    }
    let src_index = join_dir(&pkg.dir, "src/index");
    if let Some(found) = resolve_script_extensions(&src_index, &mut |p| lookup.file_exists(p))? {
        return Ok(Some(found));
    }
    let root_index = join_dir(&pkg.dir, "index");
    resolve_script_extensions(&root_index, &mut |p| lookup.file_exists(p))
}

/// Folders whose packages often stand in for a dependency of the same name.
const FIXTURE_DIRS: &[&str] = &[
    "test",
    "tests",
    "__tests__",
    "fixture",
    "fixtures",
    "__fixtures__",
    "__mocks__",
    "testdata",
    "node_modules",
];

/// Whether the package lies in a fixture folder that does not also hold the importing file. The
/// folder of the package itself can have any name.
fn is_foreign_fixture(package_dir: &str, from_path: &str) -> bool {
    let mut end = 0;
    let parents = package_dir
        .rsplit_once('/')
        .map_or("", |(parents, _)| parents);
    parents.split('/').any(|segment| {
        end += segment.len();
        let folder = &package_dir[..end];
        end += 1;
        FIXTURE_DIRS.contains(&segment)
            && !from_path
                .strip_prefix(folder)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn resolve_subpath<L: ImportLookup>(
    lookup: &mut L,
    pkg_dir: &str,
    sub: &str,
) -> Result<Option<RelativePath>, L::Error> {
    if !valid_subpath(sub) {
        return Ok(None);
    }
    let direct = join_dir(pkg_dir, sub);
    if let Some(found) = resolve_script_candidate(&direct, false, &mut |p| lookup.file_exists(p))? {
        return Ok(Some(found));
    }
    let in_src = join_dir(&join_dir(pkg_dir, "src"), sub);
    resolve_script_candidate(&in_src, false, &mut |p| lookup.file_exists(p))
}

fn split_package_specifier(specifier: &str) -> Option<(&str, Option<&str>)> {
    if specifier.starts_with('@') {
        let mut parts = specifier.splitn(3, '/');
        let scope = parts.next()?;
        let name = parts.next()?;
        if scope.len() < 2 || name.is_empty() {
            return None;
        }
        let pkg = &specifier[..scope.len() + 1 + name.len()];
        return Some((pkg, parts.next().filter(|s| !s.is_empty())));
    }
    match specifier.split_once('/') {
        Some((pkg, sub)) if !pkg.is_empty() && !sub.is_empty() => Some((pkg, Some(sub))),
        Some(_) => None,
        None if !specifier.is_empty() => Some((specifier, None)),
        None => None,
    }
}

fn valid_subpath(sub: &str) -> bool {
    !sub.is_empty()
        && sub
            .split('/')
            .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}
