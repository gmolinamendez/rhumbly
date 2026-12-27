//! Shared section, file, row, and heading helpers for grouped compact call output.

pub(super) use super::super::super::plural;
use super::super::super::{escaped, escaped_snippet};
use rhumbly_search::{calls::CallSite, symbols::SymbolHit};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::{self, Formatter},
};

pub(super) type DefId<'a> = (&'a str, u64, u64, &'a str);
pub(super) type SiteKey<'a> = (&'a str, u64, u64);

#[derive(Clone, Copy)]
pub(super) struct RenderOptions {
    pub(super) show_target: bool,
    pub(super) show_depth: bool,
    pub(super) all_candidates: bool,
    pub(super) snippet: bool,
}

pub(super) struct CallEntry<'a> {
    pub(super) path: &'a str,
    pub(super) line: u64,
    pub(super) column: u64,
    pub(super) range: (u64, u64),
    pub(super) snippet: &'a str,
}

impl<'a> CallEntry<'a> {
    pub(super) fn from_site(site: &'a CallSite) -> Self {
        Self {
            path: site.path.as_str(),
            line: site.line,
            column: site.column,
            range: (site.range.start(), site.range.end()),
            snippet: &site.snippet,
        }
    }
}

pub(super) struct RowBucket<'a, K> {
    pub(super) key: K,
    pub(super) caller: Option<&'a str>,
    pub(super) suffix: Option<String>,
    pub(super) depth: Option<usize>,
    pub(super) calls: Vec<CallEntry<'a>>,
}

pub(super) struct FileBucket<'a, K> {
    pub(super) path: &'a str,
    pub(super) rows: Vec<RowBucket<'a, K>>,
    row_index: BTreeMap<K, usize>,
}

pub(super) struct Section<'a, K> {
    pub(super) files: Vec<FileBucket<'a, K>>,
    file_index: HashMap<&'a str, usize>,
}

impl<K> Default for Section<'_, K> {
    fn default() -> Self {
        Self {
            files: Vec::new(),
            file_index: HashMap::new(),
        }
    }
}

impl<K> Section<'_, K> {
    pub(super) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Counts distinct call sites `(path, start, end)` in this section.
    pub(super) fn call_count(&self) -> usize {
        let mut distinct = HashSet::new();
        for file in &self.files {
            for row in &file.rows {
                for call in &row.calls {
                    distinct.insert((call.path, call.range.0, call.range.1));
                }
            }
        }
        distinct.len()
    }

    pub(super) fn file_count(&self) -> usize {
        self.files.len()
    }
}

impl<'a, K: Ord + Clone> Section<'a, K> {
    pub(super) fn push(
        &mut self,
        path: &'a str,
        key: K,
        caller: Option<&'a str>,
        suffix: Option<String>,
        depth: Option<usize>,
        call: CallEntry<'a>,
    ) {
        let file_idx = *self.file_index.entry(path).or_insert_with(|| {
            let idx = self.files.len();
            self.files.push(FileBucket {
                path,
                rows: Vec::new(),
                row_index: BTreeMap::new(),
            });
            idx
        });
        let file = &mut self.files[file_idx];
        let row_idx = *file.row_index.entry(key.clone()).or_insert_with(|| {
            let idx = file.rows.len();
            file.rows.push(RowBucket {
                key,
                caller,
                suffix,
                depth,
                calls: Vec::new(),
            });
            idx
        });
        file.rows[row_idx].calls.push(call);
    }
}

/// Writes the `tests: N calls in M files` heading, with optional trailing evidence.
pub(super) fn write_tests_heading(
    out: &mut Formatter<'_>,
    calls: usize,
    files: usize,
    evidence: Option<&str>,
) -> fmt::Result {
    write!(
        out,
        "tests: {calls} {} in {files} {}",
        plural(calls, "call", "calls"),
        plural(files, "file", "files"),
    )?;
    if let Some(evidence) = evidence {
        write!(out, "  {evidence}")?;
    }
    writeln!(out)
}

pub(super) fn render_split_section<K>(
    out: &mut Formatter<'_>,
    prod: &Section<'_, K>,
    tests: &Section<'_, K>,
    heading_evidence: &str,
    snippet: bool,
    bracket: impl Fn(&K) -> Option<String>,
) -> fmt::Result {
    let total_calls = prod.call_count() + tests.call_count();
    let total_files = prod.file_count() + tests.file_count();
    if !prod.is_empty() {
        writeln!(
            out,
            "{total_calls} {} in {total_files} {}  {heading_evidence}",
            plural(total_calls, "call", "calls"),
            plural(total_files, "file", "files"),
        )?;
        render_files(out, prod, snippet, &bracket)?;
        if !tests.is_empty() {
            write_tests_heading(out, tests.call_count(), tests.file_count(), None)?;
            render_files(out, tests, snippet, &bracket)?;
        }
    } else if !tests.is_empty() {
        write_tests_heading(out, total_calls, total_files, Some(heading_evidence))?;
        render_files(out, tests, snippet, &bracket)?;
    }
    Ok(())
}

pub(super) fn render_files<K>(
    out: &mut Formatter<'_>,
    section: &Section<'_, K>,
    snippet: bool,
    bracket: impl Fn(&K) -> Option<String>,
) -> fmt::Result {
    for file in &section.files {
        writeln!(out, "{}", escaped(file.path))?;
        for row in &file.rows {
            render_row(out, row, snippet, bracket(&row.key))?;
        }
    }
    Ok(())
}

fn render_row<K>(
    out: &mut Formatter<'_>,
    row: &RowBucket<'_, K>,
    snippet: bool,
    bracket: Option<String>,
) -> fmt::Result {
    let caller = row.caller.map_or_else(|| "(top level)".to_owned(), escaped);
    write!(out, "  {caller}")?;
    let mut suffix = row.suffix.clone().unwrap_or_default();
    if let Some(depth) = row.depth {
        use std::fmt::Write as _;
        let _ = write!(suffix, " depth {depth}");
    }
    write_call_entries(out, &row.calls, ": ", &suffix, bracket.as_deref(), snippet)
}

pub(super) fn write_call_entries(
    out: &mut Formatter<'_>,
    calls: &[CallEntry<'_>],
    sep: &str,
    suffix: &str,
    bracket: Option<&str>,
    snippet: bool,
) -> fmt::Result {
    let mut sorted: Vec<&CallEntry<'_>> = calls.iter().collect();
    sorted.sort_unstable_by_key(|entry| (entry.line, entry.column));
    if !snippet {
        out.write_str(sep)?;
        for (idx, call) in sorted.iter().enumerate() {
            if idx > 0 {
                out.write_str(", ")?;
            }
            write!(out, "{}", call.line)?;
        }
    }
    out.write_str(suffix)?;
    if let Some(evidence) = bracket {
        write!(out, "  [{evidence}]")?;
    }
    writeln!(out)?;
    if snippet {
        for call in sorted {
            writeln!(
                out,
                "    {}:{}  {}",
                call.line,
                call.column,
                escaped_snippet(call.snippet)
            )?;
        }
    }
    Ok(())
}

pub(super) fn dominant_key<K: Eq + Copy>(items: impl Iterator<Item = (K, usize)>) -> Option<K> {
    let mut counts: Vec<(K, usize)> = Vec::new();
    for (key, weight) in items {
        if let Some((_, count)) = counts.iter_mut().find(|(existing, _)| *existing == key) {
            *count += weight;
        } else {
            counts.push((key, weight));
        }
    }
    let mut best: Option<(K, usize)> = None;
    for (key, count) in counts {
        if best.is_none_or(|(_, best_count)| count > best_count) {
            best = Some((key, count));
        }
    }
    best.map(|(key, _)| key)
}

pub(super) fn def_id(hit: &SymbolHit) -> DefId<'_> {
    (
        hit.path.as_str(),
        hit.byte_range.start(),
        hit.byte_range.end(),
        hit.qualified_name.as_str(),
    )
}

pub(super) fn site_key(site: &CallSite) -> SiteKey<'_> {
    (site.path.as_str(), site.range.start(), site.range.end())
}

pub(super) fn format_target(hit: &SymbolHit) -> String {
    format!(
        "{} {}:{}",
        escaped(&hit.qualified_name),
        escaped(hit.path.as_str()),
        hit.line
    )
}
