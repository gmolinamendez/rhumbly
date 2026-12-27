//! Sections 2, 3 and 4 of grouped compact `rhumbly callees` output.

use super::{
    super::section::{CallEntry, SiteKey, format_target, plural, site_key, write_call_entries},
    expected_targets, more_text,
};
use crate::output::escaped;
use rhumbly_search::{
    calls::{CANDIDATE_SAMPLE, Callee},
    symbols::SymbolHit,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet, btree_map::Entry},
    fmt::{self, Formatter, Write as _},
};

type TargetId<'a> = (&'a str, u64, &'a str);
type NmRowKey<'a> = (&'a str, Vec<TargetId<'a>>, usize, bool, usize);

struct NmRow<'a> {
    name: &'a str,
    shown: Vec<&'a SymbolHit>,
    more: usize,
    at_least: bool,
    stale: usize,
    calls: Vec<CallEntry<'a>>,
}

/// The name-only row of one call, or none when the call has a link or no name match.
fn name_match_row<'a>(call: &'a Callee, all_candidates: bool) -> Option<NmRow<'a>> {
    let (shown, links): (Vec<_>, Vec<_>) = call
        .targets
        .iter()
        .partition(|target| target.resolution == "name_match");
    if shown.is_empty() || !all_candidates && !links.is_empty() {
        return None;
    }
    let listed = all_candidates || expected_targets(call) <= CANDIDATE_SAMPLE;
    let shown: Vec<&SymbolHit> = shown
        .into_iter()
        .filter(|_| listed)
        .map(|target| &target.definition)
        .collect();
    Some(NmRow {
        name: call.site.name.as_str(),
        more: expected_targets(call).saturating_sub(links.len() + shown.len()),
        shown,
        at_least: call.total.at_least,
        stale: call.targets_excluded_stale,
        calls: vec![CallEntry::from_site(&call.site)],
    })
}

fn name_match_key<'a>(row: &NmRow<'a>) -> NmRowKey<'a> {
    let shown = row
        .shown
        .iter()
        .map(|hit| (hit.path.as_str(), hit.line, hit.qualified_name.as_str()))
        .collect();
    (row.name, shown, row.more, row.at_least, row.stale)
}

pub(super) fn render_name_matches(
    out: &mut Formatter<'_>,
    calls: &[&Callee],
    all_candidates: bool,
    snippet: bool,
) -> fmt::Result {
    let mut rows: Vec<NmRow<'_>> = Vec::new();
    let mut index: BTreeMap<NmRowKey<'_>, usize> = BTreeMap::new();
    let mut distinct_calls: HashSet<SiteKey<'_>> = HashSet::new();
    for call in calls {
        let Some(mut row) = name_match_row(call, all_candidates) else {
            continue;
        };
        distinct_calls.insert(site_key(&call.site));
        match index.entry(name_match_key(&row)) {
            Entry::Occupied(entry) => rows[*entry.get()].calls.append(&mut row.calls),
            Entry::Vacant(entry) => {
                entry.insert(rows.len());
                rows.push(row);
            }
        }
    }
    if rows.is_empty() {
        return Ok(());
    }
    let names = rows
        .iter()
        .map(|row| row.name)
        .collect::<HashSet<_>>()
        .len();
    writeln!(
        out,
        "name only, not links: {} {} to {names} {}",
        distinct_calls.len(),
        plural(distinct_calls.len(), "call", "calls"),
        plural(names, "name", "names"),
    )?;
    for row in &rows {
        render_nm_row(out, row, all_candidates, snippet)?;
    }
    Ok(())
}

fn render_nm_row(
    out: &mut Formatter<'_>,
    row: &NmRow<'_>,
    all_candidates: bool,
    snippet: bool,
) -> fmt::Result {
    write!(out, "  {}", escaped(row.name))?;
    if all_candidates {
        let suffix = stale_suffix(row.stale);
        write_call_entries(out, &row.calls, " at ", &suffix, None, snippet)?;
        for hit in &row.shown {
            writeln!(out, "    candidate: {}", format_target(hit))?;
        }
        if let Some(more) = more_text(row.more, row.at_least) {
            writeln!(out, "    {more}")?;
        }
        return Ok(());
    }
    let mut suffix = if row.shown.is_empty() {
        let at_least = if row.at_least { "at least " } else { "" };
        format!("  {at_least}{} candidates", row.more)
    } else {
        let sample: Vec<String> = row.shown.iter().map(|hit| format_target(hit)).collect();
        format!("  candidates: {}", sample.join(", "))
    };
    if !row.shown.is_empty()
        && let Some(more) = more_text(row.more, row.at_least)
    {
        let _ = write!(suffix, " ({more})");
    }
    if row.stale > 0 {
        let _ = write!(suffix, "  {} changed since the index", row.stale);
    }
    write_call_entries(out, &row.calls, " at ", &suffix, None, snippet)
}

pub(super) fn render_no_targets(
    out: &mut Formatter<'_>,
    calls: &[&Callee],
    snippet: bool,
) -> fmt::Result {
    let mut rows: Vec<(&str, usize, usize, Vec<CallEntry<'_>>)> = Vec::new();
    let mut index: BTreeMap<(&str, usize, usize), usize> = BTreeMap::new();
    let mut distinct_calls: HashSet<SiteKey<'_>> = HashSet::new();
    let mut distinct_names: HashSet<&str> = HashSet::new();
    for call in calls {
        if call.unresolved || !call.targets.is_empty() {
            continue;
        }
        distinct_calls.insert(site_key(&call.site));
        distinct_names.insert(call.site.name.as_str());
        let key = (
            call.site.name.as_str(),
            call.targets_excluded_narrowing,
            call.targets_excluded_stale,
        );
        let idx = *index.entry(key).or_insert_with(|| {
            let idx = rows.len();
            rows.push((key.0, key.1, key.2, Vec::new()));
            idx
        });
        rows[idx].3.push(CallEntry::from_site(&call.site));
    }
    if rows.is_empty() {
        return Ok(());
    }
    writeln!(
        out,
        "no listed target, definitions of the name exist: {} {} to {} {}",
        distinct_calls.len(),
        plural(distinct_calls.len(), "call", "calls"),
        distinct_names.len(),
        plural(distinct_names.len(), "name", "names"),
    )?;
    for (name, narrowed, stale, entries) in &rows {
        write!(out, "  {}", escaped(name))?;
        let suffix = no_target_suffix(*narrowed, *stale);
        write_call_entries(out, entries, " at ", &suffix, None, snippet)?;
    }
    Ok(())
}

pub(super) fn render_unresolved(
    out: &mut Formatter<'_>,
    calls: &[&Callee],
    snippet: bool,
) -> fmt::Result {
    let mut rows: Vec<(&str, Vec<CallEntry<'_>>)> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    let mut distinct_calls: HashSet<SiteKey<'_>> = HashSet::new();
    for call in calls {
        if !call.unresolved || !call.targets.is_empty() {
            continue;
        }
        distinct_calls.insert(site_key(&call.site));
        let idx = *index.entry(call.site.name.as_str()).or_insert_with(|| {
            let idx = rows.len();
            rows.push((call.site.name.as_str(), Vec::new()));
            idx
        });
        rows[idx].1.push(CallEntry::from_site(&call.site));
    }
    if rows.is_empty() {
        return Ok(());
    }
    write!(
        out,
        "no callable target found in the index ({} {}):",
        distinct_calls.len(),
        plural(distinct_calls.len(), "call", "calls"),
    )?;
    if snippet {
        writeln!(out)?;
        for (name, entries) in &rows {
            write!(out, "  {}", escaped(name))?;
            write_call_entries(out, entries, "", "", None, true)?;
        }
        return Ok(());
    }
    out.write_str(" ")?;
    for (idx, (name, entries)) in rows.iter().enumerate() {
        if idx > 0 {
            out.write_str(", ")?;
        }
        out.write_str(&escaped(name))?;
        if entries.len() >= 2 {
            write!(out, " x{}", entries.len())?;
        }
    }
    writeln!(out)
}

fn stale_suffix(stale: usize) -> String {
    if stale > 0 {
        format!("  {stale} changed since the index")
    } else {
        String::new()
    }
}

fn no_target_suffix(narrowed: usize, stale: usize) -> String {
    match (narrowed, stale) {
        (0, 0) => String::new(),
        (n, 0) => format!("  {n} ruled out by the receiver"),
        (0, s) => format!("  {s} changed since the index"),
        (n, s) => format!("  {n} ruled out by the receiver, {s} changed since the index"),
    }
}
