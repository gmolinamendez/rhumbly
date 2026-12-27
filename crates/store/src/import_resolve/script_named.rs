//! Resolution of non-relative TypeScript and JavaScript module specifiers via `tsconfig.json` /
//! `jsconfig.json` paths, falling back to repository `package.json` packages.

use super::{
    ImportLookup, PathEntries,
    module::{join_dir, normalize_relative, parent_dir, resolve_script_candidate},
    packages::resolve_via_package,
};
use rhumbly_core::RelativePath;
use std::{cmp::Reverse, collections::BTreeSet, rc::Rc};

/// Maximum `extends` hops allowed from the nearest tsconfig.
const MAX_TSCONFIG_EXTENDS: usize = 8;

/// Resolves a non-relative JS/TS specifier: nearest tsconfig/jsconfig first, then repo packages.
pub(super) fn resolve_named_script<L: ImportLookup>(
    lookup: &mut L,
    from_path: &RelativePath,
    specifier: &str,
) -> Result<Option<RelativePath>, L::Error> {
    if !safe_specifier(specifier) {
        return Ok(None);
    }
    match resolve_via_tsconfig(lookup, from_path, specifier)? {
        Configured::File(found) => Ok(Some(found)),
        Configured::Unknown => Ok(None),
        Configured::NoMatch => resolve_via_package(lookup, from_path, specifier),
    }
}

enum Configured {
    File(RelativePath),
    NoMatch,
    /// The configuration cannot be read as the pinned generation has it.
    Unknown,
}

fn resolve_via_tsconfig<L: ImportLookup>(
    lookup: &mut L,
    from_path: &RelativePath,
    specifier: &str,
) -> Result<Configured, L::Error> {
    let Some(config_path) = nearest_tsconfig(lookup, from_path.as_str())? else {
        return Ok(Configured::NoMatch);
    };
    let Some(effective) = load_tsconfig_chain(lookup, config_path)? else {
        return Ok(Configured::Unknown);
    };
    if let Some((paths_dir, paths)) = effective.paths.as_ref()
        && let Some((targets, matched)) = best_path_match(paths, specifier)
    {
        let root = effective.base_url.as_deref().unwrap_or(paths_dir);
        for target in targets {
            let Some(expanded) = expand_target(target, matched) else {
                continue;
            };
            if !safe_specifier(&expanded) {
                continue;
            }
            let Some(base) = normalize_relative(root, &expanded) else {
                continue;
            };
            if let Some(found) =
                resolve_script_candidate(&base, false, &mut |p| lookup.file_exists(p))?
            {
                return Ok(Configured::File(found));
            }
        }
        // A pattern that matches takes the place of `baseUrl`, also without a file.
        return Ok(Configured::NoMatch);
    }
    if let Some(base_url) = effective.base_url.as_deref()
        && let Some(base) = normalize_relative(base_url, specifier)
        && let Some(found) = resolve_script_candidate(&base, false, &mut |p| lookup.file_exists(p))?
    {
        return Ok(Configured::File(found));
    }
    Ok(Configured::NoMatch)
}

fn nearest_tsconfig<L: ImportLookup>(
    lookup: &mut L,
    from_path: &str,
) -> Result<Option<String>, L::Error> {
    let mut dir = parent_dir(from_path);
    loop {
        for name in ["tsconfig.json", "jsconfig.json"] {
            let candidate = join_dir(dir, name);
            if lookup.file_exists(&candidate)? {
                return Ok(Some(candidate));
            }
        }
        if dir.is_empty() {
            return Ok(None);
        }
        dir = parent_dir(dir);
    }
}

struct EffectiveTsConfig {
    base_url: Option<String>,
    paths: Option<(String, Rc<PathEntries>)>,
}

fn load_tsconfig_chain<L: ImportLookup>(
    lookup: &mut L,
    start: String,
) -> Result<Option<EffectiveTsConfig>, L::Error> {
    let mut visited = BTreeSet::new();
    let mut current = start;
    let mut base_url = None;
    let mut paths = None;
    for depth in 0..=MAX_TSCONFIG_EXTENDS {
        if !visited.insert(current.clone()) {
            return Ok(None);
        }
        let Some(cfg) = lookup.tsconfig(&current)? else {
            return Ok(None);
        };
        let dir = parent_dir(&current);
        if base_url.is_none()
            && let Some(raw_base) = cfg.base_url.as_deref()
        {
            if !safe_specifier(raw_base) {
                return Ok(None);
            }
            let Some(norm) = normalize_relative(dir, raw_base) else {
                return Ok(None);
            };
            base_url = Some(norm);
        }
        if paths.is_none()
            && let Some(entries) = cfg.paths.as_ref()
        {
            paths = Some((dir.to_owned(), Rc::clone(entries)));
        }
        let Some(extends) = cfg.extends.as_deref().filter(|e| is_relative(e)) else {
            break;
        };
        if depth == MAX_TSCONFIG_EXTENDS {
            return Ok(None);
        }
        let Some(next) = resolve_extends_target(lookup, dir, extends)? else {
            return Ok(None);
        };
        current = next;
    }
    Ok(Some(EffectiveTsConfig { base_url, paths }))
}

fn resolve_extends_target<L: ImportLookup>(
    lookup: &mut L,
    dir: &str,
    extends: &str,
) -> Result<Option<String>, L::Error> {
    if !safe_specifier(extends) {
        return Ok(None);
    }
    let Some(norm) = normalize_relative(dir, extends).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    if lookup.file_exists(&norm)? {
        return Ok(Some(norm));
    }
    if !norm.ends_with(".json") {
        let with_ext = format!("{norm}.json");
        if lookup.file_exists(&with_ext)? {
            return Ok(Some(with_ext));
        }
    }
    Ok(None)
}

fn best_path_match<'a>(
    paths: &'a [(String, Vec<String>)],
    specifier: &'a str,
) -> Option<(&'a [String], Option<&'a str>)> {
    let mut best_star: Option<(usize, usize, &'a str, &'a [String], &'a str)> = None;
    for (pattern, targets) in paths {
        let Some((prefix, suffix)) = pattern.split_once('*') else {
            if pattern == specifier {
                return Some((targets.as_slice(), None));
            }
            continue;
        };
        if suffix.contains('*')
            || specifier.len() < prefix.len() + suffix.len()
            || !specifier.starts_with(prefix)
            || !specifier.ends_with(suffix)
        {
            continue;
        }
        let matched = &specifier[prefix.len()..specifier.len() - suffix.len()];
        let better = best_star.is_none_or(|(p, s, pat, _, _)| {
            (prefix.len(), suffix.len(), Reverse(pattern.as_str())) > (p, s, Reverse(pat))
        });
        if better {
            best_star = Some((prefix.len(), suffix.len(), pattern, targets, matched));
        }
    }
    best_star.map(|(_, _, _, targets, matched)| (targets, Some(matched)))
}

fn expand_target(target: &str, matched: Option<&str>) -> Option<String> {
    match (target.split_once('*'), matched) {
        (Some((pre, post)), Some(star)) if !post.contains('*') => {
            Some(format!("{pre}{star}{post}"))
        }
        (Some(_), _) => None,
        (None, _) => Some(target.to_owned()),
    }
}

fn is_relative(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../")
}

pub(super) fn safe_specifier(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('/')
        && !value.contains(['\0', '\\'])
        && value.as_bytes().get(1) != Some(&b':')
}
