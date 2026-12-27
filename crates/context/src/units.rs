//! Turns candidate seeds into deduplicated units over hash-verified file bytes.

use crate::{
    Anchor, ContextError, Evidence, ItemSymbol, Run, Seed,
    fusion::contribution,
    views::{self, Lines, Shape},
};
use rhumbly_core::{ByteRange, ContentHash, RelativePath, SymbolKind};
use rhumbly_search::calls::file_definitions;
use rhumbly_search::symbols::SymbolHit;
use std::collections::BTreeMap;

/// A range of one file, with every ranked list that selected it.
#[derive(Clone, Debug)]
pub(crate) struct Unit {
    pub(crate) path: RelativePath,
    pub(crate) hash: ContentHash,
    pub(crate) shape: Shape,
    pub(crate) extractor: String,
    pub(crate) evidence: Vec<Evidence>,
}

impl Unit {
    /// Adds evidence from lists this unit is not yet in; for a shared list keeps the best rank.
    pub(crate) fn absorb(&mut self, evidence: &[Evidence]) {
        for entry in evidence {
            match self
                .evidence
                .iter_mut()
                .find(|own| own.list_key() == entry.list_key())
            {
                Some(own) => {
                    if contribution(entry) > contribution(own) {
                        *own = entry.clone();
                    }
                }
                None => self.evidence.push(entry.clone()),
            }
        }
    }
}

type UnitMap = BTreeMap<(RelativePath, u64, u64), Unit>;

/// Resolves every seed to a unit. Seeds whose file is stale or unreadable are dropped, and
/// seeds that resolve to the same range share one unit. The deadline is checked between files;
/// at expiry the units resolved so far are kept.
pub(crate) fn resolve(run: &mut Run<'_>, seeds: Vec<Seed>) -> Result<Vec<Unit>, ContextError> {
    let mut by_path: BTreeMap<RelativePath, Vec<Seed>> = BTreeMap::new();
    for seed in seeds {
        by_path.entry(seed.path.clone()).or_default().push(seed);
    }
    let definitions = enclosing_definitions(run, &by_path)?;
    let mut units = UnitMap::new();
    for (path, group) in by_path {
        if run.remaining().is_none() {
            break;
        }
        let Some(hash) = group.first().map(|seed| seed.hash) else {
            continue;
        };
        let Some(bytes) = run.reader.bytes(&path, &hash) else {
            continue;
        };
        let known = definitions
            .get(&path)
            .map(Vec::as_slice)
            .unwrap_or_default();
        resolve_file(&path, group, bytes, known, &mut units);
    }
    Ok(units.into_values().collect())
}

fn resolve_file(
    path: &RelativePath,
    group: Vec<Seed>,
    bytes: &[u8],
    definitions: &[SymbolHit],
    units: &mut UnitMap,
) {
    let lines = Lines::new(bytes);
    for seed in group {
        let Some((shape, extractor)) = shape_of(&seed, bytes, &lines, definitions) else {
            continue;
        };
        let key = (path.clone(), shape.range.start(), shape.range.end());
        units
            .entry(key)
            .or_insert_with(|| Unit {
                path: path.clone(),
                hash: seed.hash,
                shape,
                extractor,
                evidence: Vec::new(),
            })
            .absorb(std::slice::from_ref(&seed.evidence));
    }
}

/// Grounded definitions of every file that has a span seed, in one pinned read.
fn enclosing_definitions(
    run: &mut Run<'_>,
    by_path: &BTreeMap<RelativePath, Vec<Seed>>,
) -> Result<BTreeMap<RelativePath, Vec<SymbolHit>>, ContextError> {
    let paths: Vec<RelativePath> = by_path
        .iter()
        .filter(|(_, seeds)| {
            seeds
                .iter()
                .any(|seed| matches!(seed.anchor, Anchor::Span(_)))
        })
        .map(|(path, _)| path.clone())
        .collect();
    let Some(timeout) = run.remaining().filter(|_| !paths.is_empty()) else {
        return Ok(BTreeMap::new());
    };
    let found = file_definitions(run.start, &paths, timeout)?;
    if !run.accept(found.generation)? {
        return Ok(BTreeMap::new());
    }
    run.absorb(&found.skipped);
    run.notes.timed_out |= found.timed_out;
    Ok(found.files)
}

fn shape_of(
    seed: &Seed,
    bytes: &[u8],
    lines: &Lines,
    definitions: &[SymbolHit],
) -> Option<(Shape, String)> {
    match &seed.anchor {
        Anchor::Definition(hit) => {
            let shape = views::definition(bytes, hit.byte_range, hit.kind, &hit.qualified_name)?;
            Some((shape, seed.extractor.clone()))
        }
        Anchor::File => Some((views::file(bytes, lines)?, seed.extractor.clone())),
        Anchor::Span(span) => span_shape(seed, *span, bytes, lines, definitions),
    }
}

/// A span becomes its enclosing definition when that is small, or when the span lies in the
/// signature of a large one. Otherwise it becomes a window labeled with the enclosing
/// definition, since a signature alone would hide the matched lines.
fn span_shape(
    seed: &Seed,
    span: ByteRange,
    bytes: &[u8],
    lines: &Lines,
    definitions: &[SymbolHit],
) -> Option<(Shape, String)> {
    let enclosing = innermost(definitions, span);
    let whole = enclosing.and_then(|hit| {
        let shape = views::definition(bytes, hit.byte_range, hit.kind, &hit.qualified_name)?;
        let shown = shape.emit;
        let in_view = shown.start() <= span.start() && span.end() <= shown.end();
        in_view.then(|| (shape, hit.provenance.extractor.clone()))
    });
    whole.or_else(|| {
        let label = enclosing.map(|hit| ItemSymbol {
            kind: hit.kind,
            qualified_name: hit.qualified_name.clone(),
        });
        let anchor = usize::try_from(span.start()).ok()?..usize::try_from(span.end()).ok()?;
        Some((
            views::window(bytes, lines, anchor, label)?,
            seed.extractor.clone(),
        ))
    })
}

/// The smallest definition containing `span`. Modules and namespaces wrap whole files, so a
/// match outside any other definition gets a window instead.
fn innermost(definitions: &[SymbolHit], span: ByteRange) -> Option<&SymbolHit> {
    definitions
        .iter()
        .filter(|hit| {
            !matches!(hit.kind, SymbolKind::Module | SymbolKind::Namespace)
                && hit.byte_range.start() <= span.start()
                && span.end() <= hit.byte_range.end()
        })
        .min_by_key(|hit| hit.byte_range.len())
}
