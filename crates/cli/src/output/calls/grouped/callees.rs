//! Grouped compact rendering for `rhumbly callees` (FR-04, FR-11).

mod sections;

use super::{
    Evidence, evidence, format_evidence,
    section::{CallEntry, DefId, Section, def_id, dominant_key, plural, write_call_entries},
};
use crate::output::{calls::compact::definition, escaped};
use rhumbly_search::{
    calls::{CallReport, CallResults, Callee},
    symbols::SymbolHit,
};
use std::{
    collections::{HashMap, HashSet},
    fmt::{self, Formatter, Write as _},
};

type LinkRowKey<'a> = ((&'a str, u64), Evidence<'a>, usize, bool, usize);

/// Renders grouped compact output for `rhumbly callees`, printing each definition before its calls.
pub(super) fn render(
    out: &mut Formatter<'_>,
    report: &CallReport,
    all_candidates: bool,
    snippet: bool,
) -> Result<usize, fmt::Error> {
    let CallResults::Callees(calls) = &report.results else {
        return Ok(0);
    };
    let mut buckets: Vec<(&SymbolHit, Vec<&Callee>)> = Vec::with_capacity(report.roots.len());
    let mut index: HashMap<DefId<'_>, usize> = HashMap::new();
    for root in &report.roots {
        let idx = buckets.len();
        index.entry(def_id(root)).or_insert(idx);
        buckets.push((root, Vec::new()));
    }
    for call in calls {
        let key = def_id(&call.definition);
        let idx = *index.entry(key).or_insert_with(|| {
            let idx = buckets.len();
            buckets.push((&call.definition, Vec::new()));
            idx
        });
        buckets[idx].1.push(call);
    }
    for (def, def_calls) in buckets {
        writeln!(out, "definition {}", definition(def))?;
        render_links(out, def, &def_calls, snippet)?;
        sections::render_name_matches(out, &def_calls, all_candidates, snippet)?;
        sections::render_no_targets(out, &def_calls, snippet)?;
        sections::render_unresolved(out, &def_calls, snippet)?;
    }
    Ok(calls.len())
}

fn render_links(
    out: &mut Formatter<'_>,
    caller: &SymbolHit,
    calls: &[&Callee],
    snippet: bool,
) -> fmt::Result {
    let mut section = Section::<LinkRowKey<'_>>::default();
    let mut distinct_defs: HashSet<DefId<'_>> = HashSet::new();
    for call in calls {
        let missing = expected_targets(call).saturating_sub(call.targets.len());
        let stale = call.targets_excluded_stale;
        let at_least = call.total.at_least;
        let suffix = link_suffix(missing, at_least, stale);
        for target in call.targets.iter().filter(|t| t.resolution != "name_match") {
            let tdef = &target.definition;
            distinct_defs.insert(def_id(tdef));
            let key = (
                (tdef.qualified_name.as_str(), tdef.line),
                evidence(target),
                missing,
                at_least,
                stale,
            );
            section.push(
                tdef.path.as_str(),
                key,
                None,
                (!suffix.is_empty()).then(|| suffix.clone()),
                None,
                CallEntry::from_site(&call.site),
            );
        }
    }
    let Some(dominant) = dominant_key(
        section
            .files
            .iter()
            .flat_map(|file| &file.rows)
            .map(|row| (row.key.1, row.calls.len())),
    ) else {
        return Ok(());
    };
    let total_calls = section.call_count();
    let total_defs = distinct_defs.len();
    let total_files = section.file_count();
    writeln!(
        out,
        "{total_calls} {} to {total_defs} {} in {total_files} {}  {}",
        plural(total_calls, "call", "calls"),
        plural(total_defs, "definition", "definitions"),
        plural(total_files, "file", "files"),
        format_evidence(dominant),
    )?;
    for file in &section.files {
        if file.path == caller.path.as_str() {
            writeln!(out, "(same file)")?;
        } else {
            writeln!(out, "{}", escaped(file.path))?;
        }
        for row in &file.rows {
            let (qname, line) = row.key.0;
            write!(out, "  {}:{line}", escaped(qname))?;
            let bracket = (row.key.1 != dominant).then(|| format_evidence(row.key.1));
            write_call_entries(
                out,
                &row.calls,
                " at ",
                row.suffix.as_deref().unwrap_or(""),
                bracket.as_deref(),
                snippet,
            )?;
        }
    }
    Ok(())
}

fn expected_targets(call: &Callee) -> usize {
    call.total
        .count
        .saturating_sub(call.targets_excluded_narrowing)
        .saturating_sub(call.targets_excluded_stale)
}

/// How many targets a row leaves out. A lower bound without a known rest may still hide some.
fn more_text(more: usize, at_least: bool) -> Option<String> {
    match (more, at_least) {
        (0, false) => None,
        (0, true) => Some("maybe more".to_owned()),
        (more, false) => Some(format!("+{more} more")),
        (more, true) => Some(format!("+at least {more} more")),
    }
}

fn link_suffix(missing: usize, at_least: bool, stale: usize) -> String {
    let mut out = String::new();
    if let Some(more) = more_text(missing, at_least) {
        let _ = write!(out, "  {more} {}", plural(missing, "target", "targets"));
    }
    if stale > 0 {
        let _ = write!(out, "  {stale} changed since the index");
    }
    out
}
