use super::{CitationTarget, KnowledgeKind, scan::Scan};
use crate::coverage_reason::note;
use rhumbly_core::{Certainty, Revision};
use rhumbly_store::{CallSnapshot, StoreError, SymbolQuery};
use std::{collections::HashMap, path::Path};

const MAX_LOOKUPS: usize = 128;
const MAX_TARGETS: usize = 16;

pub(super) fn link(run: &mut Scan<'_>, snapshot: &CallSnapshot<'_>) -> Result<(), StoreError> {
    let mut cache = HashMap::<String, Vec<CitationTarget>>::new();
    let revision = run.response.revision.as_ref();
    for result in &mut run.response.results {
        if result.item.kind != KnowledgeKind::Citation {
            continue;
        }
        if run.deadline.expired() {
            note(
                &mut run.response.partial_reasons,
                "deadline",
                Some(&result.path),
            );
            run.partial = true;
            break;
        }
        let name = normalize(&result.item.qualified_name);
        if let Some(targets) = cache.get(&name) {
            result.targets.clone_from(targets);
            continue;
        }
        if cache.len() == MAX_LOOKUPS {
            note(
                &mut run.response.partial_reasons,
                "lookup cap",
                Some(&result.path),
            );
            run.partial = true;
            continue;
        }
        let query = SymbolQuery {
            name: name.rsplit('.').next().unwrap_or(&name),
            ignore_case: false,
            kinds: &[],
        };
        let scan = match snapshot.definitions(&query, None, MAX_TARGETS) {
            Ok(scan) => scan,
            Err(StoreError::Interrupted) => {
                note(
                    &mut run.response.partial_reasons,
                    "deadline",
                    Some(&result.path),
                );
                run.partial = true;
                break;
            }
            Err(error) => return Err(error),
        };
        if scan.cap_hit || scan.invalid > 0 || scan.omitted_paths > 0 {
            note(
                &mut run.response.partial_reasons,
                "incomplete citation lookup",
                Some(&result.path),
            );
            run.partial = true;
        }
        for definition in scan.definitions {
            if run.deadline.expired() {
                note(
                    &mut run.response.partial_reasons,
                    "deadline",
                    Some(&result.path),
                );
                run.partial = true;
                break;
            }
            if let Some(target) = target(definition.symbol, &name, revision, &mut run.verified) {
                result.targets.push(target);
            }
        }
        cache.insert(name, result.targets.clone());
    }
    Ok(())
}

fn target(
    symbol: rhumbly_store::SymbolCandidate,
    citation: &str,
    revision: Option<&Revision>,
    verified: &mut crate::VerifiedFiles<&Path, &[rhumbly_store::FileRecord]>,
) -> Option<CitationTarget> {
    let qualified_name = symbol.container.as_ref().map_or_else(
        || symbol.name.clone(),
        |container| format!("{container}.{}", symbol.name),
    );
    if citation.contains('.') && normalize(&qualified_name) != citation {
        return None;
    }
    let byte_range = symbol.range?;
    let name_range = symbol.name_range?;
    let bytes = verified.bytes(&symbol.path, &symbol.file_hash)?;
    if byte_range.end() > bytes.len() as u64
        || name_range.start() < byte_range.start()
        || name_range.end() > byte_range.end()
        || !valid_name(bytes, name_range, &symbol.name)
    {
        return None;
    }
    Some(CitationTarget {
        path: symbol.path,
        file_hash: symbol.file_hash,
        byte_range,
        revision: revision.cloned(),
        qualified_name,
        extractor: symbol.extractor,
        certainty: Certainty::Candidate,
    })
}

fn normalize(name: &str) -> String {
    name.trim_start_matches('\\')
        .replace("::", ".")
        .replace('\\', ".")
}

fn valid_name(bytes: &[u8], range: rhumbly_core::ByteRange, name: &str) -> bool {
    bytes
        .get(range.start() as usize..range.end() as usize)
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .is_some_and(|text| {
            text == name
                || text.strip_prefix("r#") == Some(name)
                || text.strip_prefix('@') == Some(name)
        })
}
