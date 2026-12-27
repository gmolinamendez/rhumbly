//! Greedy packing of ranked units under the hard byte budget.
//!
//! Items are independent, so a unit that does not fit is skipped and later, smaller units may
//! still fit (unlike `rhumbly search`, where order is the contract). A large definition that does
//! not fit in full is retried as its signature. Every omitted unit is counted and the
//! highest-scored ones are listed with a handle. A unit whose bytes can no longer be read or
//! sliced is dropped and counted as skipped, never reported as a budget omission. The deadline
//! is checked between units.

use crate::{
    ContextItem, ItemProvenance, Omission, OmissionReason, Run, UnitKind, View,
    fusion::Scored,
    handle::Handle,
    views::{self, SIGNATURE_MAX},
};
use rhumbly_core::{ByteRange, Certainty};
use rhumbly_search::calls::output_len;

/// Omitted units listed individually.
pub const OMISSION_LIMIT: usize = 50;

/// Fixed bytes charged per item: the pretty-printed item with empty strings, maximum-width
/// numbers, 64-character digests and the widest labels, plus its separators. The CLI tests
/// serialize the worst case in all three formats and assert this covers it.
pub(crate) const ITEM_FIXED: usize = 800;
/// Fixed bytes charged per evidence entry beyond its strings.
pub(crate) const EVIDENCE_FIXED: usize = 240;

/// Packing result.
pub(crate) struct Packed {
    pub(crate) items: Vec<ContextItem>,
    pub(crate) omissions: Vec<Omission>,
    pub(crate) omitted_units: usize,
    pub(crate) omitted_by_reason: std::collections::BTreeMap<&'static str, usize>,
    pub(crate) used: usize,
    pub(crate) limit_hit: bool,
    pub(crate) budget_hit: bool,
}

/// Whether a unit became an item.
enum Admit {
    Item(Box<ContextItem>, usize),
    /// Built but larger than the remaining budget.
    Over,
    /// The file is stale or the range cannot be sliced; already counted as skipped.
    Unreadable,
}

/// Conservative bytes `item` occupies in json, jsonl and compact output. Every string is
/// charged its exact escaped length; numbers, digests and labels are charged at their widest.
pub fn item_cost(item: &ContextItem) -> usize {
    let evidence: usize = item
        .evidence
        .iter()
        .map(|entry| {
            EVIDENCE_FIXED
                + entry.term.as_deref().map_or(0, output_len)
                + entry.via.as_deref().map_or(0, output_len)
        })
        .sum();
    ITEM_FIXED
        + evidence
        + output_len(item.path.as_str())
        + output_len(&item.text)
        + output_len(&item.provenance.extractor)
        + item
            .symbol
            .as_ref()
            .map_or(0, |symbol| output_len(&symbol.qualified_name))
        + item.handle.as_deref().map_or(0, str::len)
}

/// Admits units in score order while they fit `limit` items and the byte budget.
pub(crate) fn pack(run: &mut Run<'_>, ranked: Vec<Scored>) -> Packed {
    let (limit, budget) = (run.request.limit, run.request.budget_bytes);
    let mut packed = Packed {
        items: Vec::new(),
        omissions: Vec::new(),
        omitted_units: 0,
        omitted_by_reason: Default::default(),
        used: 0,
        limit_hit: false,
        budget_hit: false,
    };
    let mut pending = ranked.into_iter();
    while let Some(scored) = pending.next() {
        if run.remaining().is_none() {
            let skipped = 1 + pending.len();
            packed.omitted_units += skipped;
            *packed.omitted_by_reason.entry("query_timeout").or_default() += skipped;
            break;
        }
        let handle = handle_of(run, &scored);
        let admitted = if packed.items.len() >= limit {
            packed.limit_hit = true;
            None
        } else {
            Some(admit(
                run,
                &scored,
                handle.as_deref(),
                budget - packed.used,
                packed.items.len() + 1,
            ))
        };
        match admitted {
            Some(Admit::Item(item, cost)) => {
                packed.used += cost;
                packed.items.push(*item);
            }
            Some(Admit::Unreadable) => {}
            Some(Admit::Over) => packed.omit(&scored, OmissionReason::Budget, handle),
            None => packed.omit(&scored, OmissionReason::Limit, handle),
        }
    }
    packed
}

impl Packed {
    /// Counts an omitted unit and lists it while fewer than [`OMISSION_LIMIT`] are listed.
    fn omit(&mut self, scored: &Scored, reason: OmissionReason, handle: Option<String>) {
        self.budget_hit |= reason == OmissionReason::Budget;
        self.omitted_units += 1;
        *self.omitted_by_reason.entry(reason.as_str()).or_default() += 1;
        if self.omissions.len() < OMISSION_LIMIT {
            self.omissions.push(Omission {
                path: scored.unit.path.clone(),
                byte_range: scored.unit.shape.range,
                score: scored.score,
                reason,
                handle,
            });
        }
    }
}

fn handle_of(run: &Run<'_>, scored: &Scored) -> Option<String> {
    Handle {
        generation: run.generation,
        path: scored.unit.path.clone(),
        range: scored.unit.shape.range,
        file_hash: scored.unit.hash,
    }
    .encode_bounded()
}

/// Builds the item for a unit when it fits `remaining` bytes, trying the signature view of a
/// large definition when the full view does not.
fn admit(
    run: &mut Run<'_>,
    scored: &Scored,
    handle: Option<&str>,
    remaining: usize,
    rank: usize,
) -> Admit {
    let shape = &scored.unit.shape;
    let degradable = shape.view == View::Full
        && shape.kind == UnitKind::Definition
        && shape.range.len() > u64::try_from(SIGNATURE_MAX).unwrap_or(u64::MAX);
    let modes: &[bool] = if degradable { &[false, true] } else { &[false] };
    for &signature in modes {
        let item = match build(run, scored, handle, signature, rank) {
            Some(item) => item,
            None if signature => continue,
            None => return Admit::Unreadable,
        };
        let cost = item_cost(&item);
        if cost <= remaining {
            return Admit::Item(Box::new(item), cost);
        }
    }
    Admit::Over
}

/// The item for a unit, showing its signature when `signature` is set and its shape otherwise.
/// `None` when the file is stale or the range cannot be sliced as UTF-8 text.
fn build(
    run: &mut Run<'_>,
    scored: &Scored,
    handle: Option<&str>,
    signature: bool,
    rank: usize,
) -> Option<ContextItem> {
    let unit = &scored.unit;
    let revision = run.revision.clone();
    let bytes = run.reader.bytes(&unit.path, &unit.hash)?;
    let (emit, view) = if signature {
        let range = views::signature_range(bytes, unit.shape.range);
        (range?, View::Signature)
    } else {
        (unit.shape.emit, unit.shape.view)
    };
    let Some((text, line)) = slice(bytes, emit) else {
        run.reader.skipped.invalid_index_entries += 1;
        return None;
    };
    Some(ContextItem {
        rank,
        path: unit.path.clone(),
        byte_range: emit,
        line,
        view,
        unit_kind: unit.shape.kind,
        symbol: unit.shape.symbol.clone(),
        text,
        score: scored.score,
        evidence: unit.evidence.clone(),
        provenance: ItemProvenance {
            revision,
            file_hash: unit.hash,
            extractor: unit.extractor.clone(),
            certainty: Certainty::Explicit,
        },
        handle: handle.map(str::to_owned),
    })
}

/// The UTF-8 text of `emit` and the one-based line it starts on.
fn slice(bytes: &[u8], emit: ByteRange) -> Option<(String, u64)> {
    let (start, end) = (
        usize::try_from(emit.start()).ok()?,
        usize::try_from(emit.end()).ok()?,
    );
    let text = std::str::from_utf8(bytes.get(start..end)?).ok()?.to_owned();
    let breaks = bytes[..start].iter().filter(|&&byte| byte == b'\n').count();
    Some((text, u64::try_from(breaks).ok()?.checked_add(1)?))
}

#[cfg(test)]
mod tests;
