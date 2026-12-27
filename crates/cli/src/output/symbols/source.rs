//! Source text below a definition: the bounded snippet or the numbered lines of the whole.

use super::{Notices, escaped};
use crate::output::escaped_snippet;
use rhumbly_search::symbols::{DefinitionSource, SymbolHit, source_lines};
use serde::Serialize;
use std::fmt::Write as _;

#[derive(Serialize)]
pub(super) struct SourceFields<'a> {
    text: &'a str,
    first_line: u64,
    last_line: u64,
    total_lines: usize,
    truncated: bool,
}

impl<'a> From<&'a DefinitionSource> for SourceFields<'a> {
    fn from(source: &'a DefinitionSource) -> Self {
        Self {
            text: &source.text,
            first_line: source.first_line,
            last_line: last_line(source, source.lines),
            total_lines: source.total_lines,
            truncated: source.truncated(),
        }
    }
}

pub(super) fn write_snippet(text: &mut String, hit: &SymbolHit) {
    let Some(snippet) = &hit.snippet else {
        return;
    };
    for line in source_lines(&snippet.text) {
        let _ = writeln!(text, "  {}", escaped_snippet(line));
    }
    if snippet.truncated {
        text.truncate(text.len() - 1);
        text.push_str("…\n");
    }
}

/// Numbered lines. Tabs stay, because they are indentation an edit has to match.
pub(super) fn write_source(text: &mut String, hit: &SymbolHit) {
    let Some(source) = &hit.source else {
        return;
    };
    for (line, number) in source_lines(&source.text).zip(source.first_line..) {
        let _ = write!(text, "{number}");
        for part in line.split('\t') {
            text.push('\t');
            text.push_str(&escaped(part));
        }
        text.push('\n');
    }
}

/// Says which source is cut and which is not shown byte for byte.
pub(super) fn notices(hits: &[SymbolHit], notices: &mut Notices) {
    for (hit, source) in sources(hits).filter(|(_, source)| source.truncated()) {
        notices.push(format!(
            "{} is cut: lines {}-{} of {}-{}",
            subject(hit),
            source.first_line,
            last_line(source, source.lines),
            source.first_line,
            last_line(source, source.total_lines),
        ));
    }
    let mut lossy = sources(hits).filter(|(_, source)| source.lossy);
    if let Some((hit, _)) = lossy.next() {
        let more = match lossy.count() {
            0 => String::new(),
            count => format!(" ({count} more like it)"),
        };
        notices.push(format!(
            "{} is not valid UTF-8, its invalid bytes are shown as U+FFFD{more}",
            subject(hit)
        ));
    }
}

fn subject(hit: &SymbolHit) -> String {
    format!(
        "the source of `{}` in {}",
        escaped(&hit.qualified_name),
        escaped(hit.path.as_str())
    )
}

fn sources(hits: &[SymbolHit]) -> impl Iterator<Item = (&SymbolHit, &DefinitionSource)> {
    hits.iter()
        .filter_map(|hit| Some((hit, hit.source.as_ref()?)))
}

fn last_line(source: &DefinitionSource, lines: usize) -> u64 {
    source
        .first_line
        .saturating_add((lines as u64).saturating_sub(1))
}
