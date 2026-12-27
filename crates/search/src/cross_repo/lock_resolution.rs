use super::{Ecosystem, FactKind, GroundedFact};
use crate::deadline::Deadline;
use rhumbly_core::Certainty;
use std::collections::BTreeMap;

pub(super) fn resolve(facts: &mut [GroundedFact], deadline: Deadline) -> bool {
    let mut locks = BTreeMap::<_, Vec<_>>::new();
    let mut npm_importers = BTreeMap::<_, Vec<_>>::new();
    let mut cargo_owners = BTreeMap::new();
    let mut cargo_projects = BTreeMap::new();
    let mut cargo_memberships = BTreeMap::new();
    for (index, item) in facts.iter().enumerate() {
        if deadline.expired() {
            return false;
        }
        if item.fact.ecosystem == Ecosystem::Cargo {
            if item.fact.kind == FactKind::Identity {
                cargo_projects.insert(&item.path, item);
            } else if item.fact.kind == FactKind::WorkspaceMember
                && let Some(target) = &item.target
            {
                cargo_memberships
                    .entry(target)
                    .or_insert_with(Vec::new)
                    .push(key(item).0);
            }
        }
        if item.fact.kind == FactKind::Locked && item.fact.version.is_some() {
            if item.fact.ecosystem == Ecosystem::Cargo && item.fact.source_present == Some(false) {
                let owner = (
                    key(item).0,
                    item.fact.name.as_str(),
                    item.fact.version.as_deref(),
                );
                cargo_owners
                    .entry(owner)
                    .or_insert_with(Vec::new)
                    .push(item);
            }
            if item.fact.ecosystem == Ecosystem::Npm
                && let Some(importer) = &item.fact.lock_context
            {
                let importer = importer.strip_prefix("./").unwrap_or(importer);
                let (parent, ecosystem, name) = key(item);
                let parent = match (parent, importer) {
                    (parent, ".") => parent.to_owned(),
                    ("", importer) => importer.to_owned(),
                    (parent, importer) => format!("{parent}/{importer}"),
                };
                npm_importers
                    .entry((parent, ecosystem, name))
                    .or_default()
                    .push(index);
            } else {
                locks.entry(key(item)).or_default().push(index);
            }
        }
    }
    let mut resolved = Vec::new();
    for (index, item) in facts.iter().enumerate() {
        if deadline.expired() {
            return false;
        }
        if item.fact.kind != FactKind::Dependency || item.fact.local_path.is_some() {
            continue;
        }
        let mut found = None;
        let mut lookup = key(item);
        let cargo_owner = cargo_projects.get(&item.path).and_then(|project| {
            for parent in std::iter::once(lookup.0).chain(
                cargo_memberships
                    .get(&item.path)
                    .into_iter()
                    .flatten()
                    .copied(),
            ) {
                let owner = (
                    parent,
                    project.fact.name.as_str(),
                    project.fact.version.as_deref(),
                );
                if let Some(entries) = cargo_owners.get(&owner) {
                    lookup.0 = parent;
                    if let [single] = entries.as_slice() {
                        return Some(*single);
                    }
                    return None;
                }
            }
            None
        });
        let candidates = locks.get(&lookup);
        let imports = npm_importers.get(&(lookup.0.to_owned(), lookup.1, lookup.2));
        for &candidate in candidates.into_iter().chain(imports).flatten() {
            if deadline.expired() {
                return false;
            }
            let lock = &facts[candidate];
            if !matches(item, lock)
                && !(item.fact.source.is_none()
                    && cargo_owner.is_some_and(|owner| cargo_edge(owner, lock)))
            {
                continue;
            }
            if found
                .is_some_and(|previous: usize| facts[previous].fact.version != lock.fact.version)
            {
                found = None;
                break;
            }
            found = Some(candidate);
        }
        resolved.push((index, found, candidates.is_some() || imports.is_some()));
    }
    for (index, found, has_candidate) in resolved {
        if let Some(found) = found {
            facts[index].resolution_certainty = Some(Certainty::Explicit);
            facts[index].resolved_version = facts[found].fact.version.clone();
            facts[index].resolved_from = Some(facts[found].path.clone());
        } else {
            facts[index].resolution_certainty = Some(Certainty::Unresolved);
            if has_candidate {
                facts[index].fact.certainty = Certainty::Unresolved;
            }
        }
    }
    true
}

fn key(item: &GroundedFact) -> (&str, Ecosystem, String) {
    let (mut parent, filename) = item
        .path
        .as_str()
        .rsplit_once('/')
        .unwrap_or(("", item.path.as_str()));
    if filename == "project.assets.json" {
        parent = parent
            .strip_suffix("/obj")
            .unwrap_or(if parent == "obj" { "" } else { parent });
    }
    let name = item.fact.package.as_deref().unwrap_or(&item.fact.name);
    let name = match item.fact.ecosystem {
        Ecosystem::Dotnet => name.to_ascii_lowercase(),
        Ecosystem::Python => name
            .split(['.', '_', '-'])
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_lowercase(),
        _ => name.to_owned(),
    };
    (parent, item.fact.ecosystem, name)
}

fn matches(item: &GroundedFact, lock: &GroundedFact) -> bool {
    let (Some(requirement), Some(version)) =
        (item.fact.version.as_deref(), lock.fact.version.as_deref())
    else {
        return false;
    };
    if item.fact.source.is_some() {
        return false;
    }
    if lock.path.as_str().ends_with("/project.assets.json")
        || lock.path.as_str() == "project.assets.json"
    {
        let Some(project_name) = lock.fact.lock_context.as_deref() else {
            return false;
        };
        if item
            .path
            .as_str()
            .rsplit('/')
            .next()
            .and_then(|name| name.strip_suffix(".csproj"))
            != Some(project_name)
        {
            return false;
        }
    }
    if lock.fact.lock_selector.as_deref() == Some(requirement)
        || item.fact.ecosystem == Ecosystem::Dotnet
            && lock
                .fact
                .lock_selector
                .as_deref()
                .is_some_and(|selector| dotnet_minimum(selector) == Some(requirement))
    {
        return true;
    }
    match item.fact.ecosystem {
        Ecosystem::Go => requirement == version && item.fact.lock_context.is_none(),
        Ecosystem::Cargo => {
            requirement.strip_prefix('=') == Some(version) && lock.fact.source_present == Some(true)
        }
        Ecosystem::Python => requirement.strip_prefix("==") == Some(version),
        Ecosystem::Composer => {
            requirement == version || requirement.strip_prefix('=') == Some(version)
        }
        Ecosystem::Dotnet => {
            requirement
                .strip_prefix('[')
                .and_then(|tail| tail.strip_suffix(']'))
                == Some(version)
        }
        _ => false,
    }
}

fn cargo_edge(owner: &GroundedFact, lock: &GroundedFact) -> bool {
    if lock.fact.source_present != Some(true) {
        return false;
    }
    owner.fact.lock_edges.iter().any(|edge| {
        let mut parts = edge.split_ascii_whitespace();
        parts.next() == Some(lock.fact.name.as_str())
            && parts
                .next()
                .is_none_or(|version| Some(version) == lock.fact.version.as_deref())
            && parts.next().is_none_or(|source| {
                source
                    .strip_prefix('(')
                    .and_then(|rest| rest.strip_suffix(')'))
                    == lock.fact.source.as_deref()
            })
            && parts.next().is_none()
    })
}

fn dotnet_minimum(selector: &str) -> Option<&str> {
    let (minimum, maximum) = selector
        .strip_prefix('[')?
        .strip_suffix(')')?
        .split_once(',')?;
    maximum.trim().is_empty().then_some(minimum.trim())
}
