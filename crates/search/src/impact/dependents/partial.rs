use super::{Definition, ImpactError, ImpactReport, Node, Root, paths::node_from_definition};
use crate::calls::CallLimits;
use crate::deadline::Deadline;
use crate::impact::symbols::is_type;
use crate::impact::{Change, Evidence};
use rhumbly_core::Language;
use rhumbly_store::{CallDefinition, CallSnapshot, PartialTypeQuery, StoreError};
use std::collections::BTreeSet;

pub(super) fn expand(
    snapshot: &CallSnapshot<'_>,
    deadline: Deadline,
    roots: &mut Vec<Root>,
    output: &mut ImpactReport,
) -> Result<(), ImpactError> {
    let cap = CallLimits::default().node_cap;
    let excluded_paths: Vec<String> = output
        .changed_files
        .iter()
        .map(|file| file.path.as_str().to_owned())
        .collect();
    let changed: Vec<_> = output
        .changed_symbols
        .iter()
        .filter(|symbol| symbol.kind != Change::Added && is_type(symbol.definition.symbol_kind))
        .cloned()
        .collect();
    let revision = snapshot
        .generation
        .revision
        .as_ref()
        .map_or("worktree", |revision| revision.as_str());
    let mut seen: BTreeSet<Node> = roots
        .iter()
        .map(|root| node_from_definition(&root.fact))
        .collect();
    for cause in changed {
        if deadline.expired() {
            output.truncate("query_timeout");
            break;
        }
        if roots.len() >= cap {
            output.truncate("node_cap");
            break;
        }
        let definition = &cause.definition;
        let Some(container) = declared_container(&definition.qualified_name, &definition.name)
        else {
            continue;
        };
        let Ok(language) = definition.language.parse::<Language>() else {
            continue;
        };
        let room = cap - roots.len();
        let excluded: Vec<&str> = excluded_paths.iter().map(String::as_str).collect();
        let scan = match snapshot.partial_type_members(
            language,
            PartialTypeQuery {
                qualified_name: &definition.qualified_name,
                name: &definition.name,
                container,
                kind: definition.symbol_kind,
            },
            &excluded,
            room,
        ) {
            Ok(scan) => scan,
            Err(StoreError::Interrupted) => {
                output.truncate("query_timeout");
                break;
            }
            Err(error) => return Err(error.into()),
        };
        if scan.cap_hit || scan.invalid > 0 {
            output.truncate("partial_type_members");
        }
        for row in scan.definitions {
            let Some(fact) = member_fact(&row, definition.language, revision) else {
                output.truncate("partial_type_members");
                continue;
            };
            let key = node_from_definition(&fact);
            if !seen.insert(key) {
                continue;
            }
            if roots.len() >= cap {
                output.truncate("node_cap");
                break;
            }
            roots.push(Root {
                cause: cause.clone(),
                row,
                fact,
            });
        }
    }
    Ok(())
}

fn declared_container<'a>(qualified: &'a str, name: &str) -> Option<Option<&'a str>> {
    if name.is_empty() {
        return None;
    }
    if qualified == name {
        return Some(None);
    }
    container_suffix(qualified, name).map(Some)
}

fn container_suffix<'a>(qualified: &'a str, name: &str) -> Option<&'a str> {
    let prefix = qualified.strip_suffix(name)?;
    let container = prefix.strip_suffix('.')?;
    (!container.is_empty()).then_some(container)
}

fn member_fact(row: &CallDefinition, language: &'static str, revision: &str) -> Option<Definition> {
    let symbol = &row.symbol;
    let range = symbol.range?;
    let qualified_name = match &symbol.container {
        Some(container) => format!("{container}.{}", symbol.name),
        None => symbol.name.clone(),
    };
    Some(Definition {
        path: symbol.path.clone(),
        name: symbol.name.clone(),
        qualified_name,
        symbol_kind: symbol.kind,
        language,
        provenance: Evidence::new(revision, symbol.file_hash, range, &symbol.extractor),
    })
}
