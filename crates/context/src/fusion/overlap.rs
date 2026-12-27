//! Merging of units whose shown bytes overlap, so no byte is emitted twice.

use super::{MAX_UNION_BYTES, carries_symbol, score};
use crate::{UnitKind, View, units::Unit};
use rhumbly_core::ByteRange;
use std::cmp::Ordering;

/// Collapses overlapping units.
///
/// File units never absorb a grounded definition selected by symbol or lexical search: the file unit is dropped and
/// its evidence moves to the definitions it contained. A nested unit folds into its container.
/// Partially overlapping windows and file heads merge into one union window when it fits the
/// window bound; any other partial overlap folds into the higher-scored unit. Folding keeps
/// the best contribution of every list. Large definitions show only a signature, so they do
/// not swallow the units inside their bodies.
pub(super) fn merge(units: Vec<Unit>, task_mentions_test: bool) -> Vec<Unit> {
    let mut units = release_symbol_units(units);
    units.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then(a.shape.emit.start().cmp(&b.shape.emit.start()))
            .then(b.shape.emit.end().cmp(&a.shape.emit.end()))
    });
    let mut kept: Vec<Unit> = Vec::new();
    for unit in units {
        match kept.last_mut() {
            Some(last)
                if last.path == unit.path && unit.shape.emit.start() < last.shape.emit.end() =>
            {
                fold(last, unit, task_mentions_test);
            }
            _ => kept.push(unit),
        }
    }
    kept
}

/// Drops file units that contain a protected definition, moving their evidence inward.
fn release_symbol_units(mut units: Vec<Unit>) -> Vec<Unit> {
    let carriers: Vec<usize> = (0..units.len())
        .filter(|&index| carries_symbol(&units[index]))
        .collect();
    let mut dropped = vec![false; units.len()];
    for index in 0..units.len() {
        if units[index].shape.kind != UnitKind::File {
            continue;
        }
        let file = units[index].clone();
        let inside: Vec<usize> = carriers
            .iter()
            .copied()
            .filter(|&other| contains(&file, &units[other]))
            .collect();
        for &other in &inside {
            units[other].absorb(&file.evidence);
        }
        dropped[index] = !inside.is_empty();
    }
    let mut flags = dropped.into_iter();
    units.retain(|_| !flags.next().unwrap_or(false));
    units
}

fn contains(outer: &Unit, inner: &Unit) -> bool {
    outer.path == inner.path
        && outer.shape.range.start() <= inner.shape.emit.start()
        && inner.shape.emit.end() <= outer.shape.range.end()
}

/// Folds `unit`, which starts inside `last`, into one unit.
fn fold(last: &mut Unit, unit: Unit, task_mentions_test: bool) {
    if unit.shape.emit.end() <= last.shape.emit.end() {
        last.absorb(&unit.evidence);
    } else if let Some(union) = window_union(last, &unit) {
        last.shape.range = union;
        last.shape.emit = union;
        last.shape.view = View::Window;
        last.shape.kind = UnitKind::Window;
        last.absorb(&unit.evidence);
    } else if score(last, task_mentions_test).total_cmp(&score(&unit, task_mentions_test))
        == Ordering::Less
    {
        let mut winner = unit;
        winner.absorb(&last.evidence);
        *last = winner;
    } else {
        last.absorb(&unit.evidence);
    }
}

/// The union of two windows or file heads, when it stays within the window bound.
fn window_union(first: &Unit, second: &Unit) -> Option<ByteRange> {
    let is_window = |unit: &Unit| matches!(unit.shape.view, View::Window | View::FileHead);
    if !is_window(first) || !is_window(second) {
        return None;
    }
    let (start, end) = (first.shape.emit.start(), second.shape.emit.end());
    let hull = ByteRange::new(start, end).ok()?;
    (usize::try_from(hull.len()).ok()? <= MAX_UNION_BYTES).then_some(hull)
}
