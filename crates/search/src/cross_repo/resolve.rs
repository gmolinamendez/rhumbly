use super::{Ecosystem, FactKind, GroundedFact};
use crate::deadline::Deadline;
use rhumbly_core::{Certainty, RelativePath};
use std::collections::BTreeMap;

type Identities = BTreeMap<(Ecosystem, RelativePath), Vec<String>>;

pub(super) fn resolve(facts: &mut [GroundedFact], deadline: Deadline) -> bool {
    let mut identities = Identities::new();
    for item in facts
        .iter()
        .filter(|item| item.fact.kind == FactKind::Identity)
    {
        if deadline.expired() {
            return false;
        }
        identities
            .entry((item.fact.ecosystem, item.path.clone()))
            .or_default()
            .push(item.fact.name.clone());
    }
    for item in facts {
        if deadline.expired() {
            return false;
        }
        if item.fact.certainty == Certainty::Unresolved
            && let Some(target) = resolve_target(item, &identities)
        {
            item.fact.certainty = Certainty::Explicit;
            item.target = Some(target);
        }
    }
    true
}

fn resolve_target(item: &GroundedFact, identities: &Identities) -> Option<RelativePath> {
    let reference = item.fact.local_path.as_deref()?;
    let reference = if item.fact.ecosystem == Ecosystem::Dotnet {
        reference.replace('\\', "/")
    } else {
        reference.to_owned()
    };
    let filename = match item.fact.ecosystem {
        Ecosystem::Cargo => Some("Cargo.toml"),
        Ecosystem::Composer => Some("composer.json"),
        Ecosystem::Npm => Some("package.json"),
        Ecosystem::Python => Some("pyproject.toml"),
        Ecosystem::Dotnet if reference.ends_with(".csproj") => None,
        _ => return None,
    };
    let path = manifest_path(&item.path, &reference, filename)?;
    let key = (item.fact.ecosystem, path);
    let names = identities.get(&key)?;
    if item.fact.kind == FactKind::Dependency && item.fact.ecosystem != Ecosystem::Dotnet {
        let expected = item.fact.package.as_ref().unwrap_or(&item.fact.name);
        if !names.contains(expected) {
            return None;
        }
    }
    Some(key.1)
}

fn manifest_path(
    source: &RelativePath,
    reference: &str,
    filename: Option<&str>,
) -> Option<RelativePath> {
    if reference.is_empty()
        || reference.starts_with('/')
        || reference.contains([':', '\\', '*', '?', '[', ']', '$', '\0'])
    {
        return None;
    }
    let mut parts: Vec<_> = source.as_str().split('/').collect();
    parts.pop();
    // A parent segment is safe only before entering another directory. An
    // intermediate directory could be a symlink and change where ".." leads.
    let mut entered = false;
    for part in reference.split('/') {
        match part {
            "" | "." => {}
            ".." if !entered => {
                parts.pop()?;
            }
            ".." => return None,
            part => {
                entered = true;
                parts.push(part);
            }
        }
    }
    parts.extend(filename);
    RelativePath::new(parts.join("/")).ok()
}
