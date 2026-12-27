use crate::{AdapterError, ExtractLimits, parse};
use rhumbly_core::Language;
use std::time::Instant;
use tree_sitter::{Node, Tree};

/// Maximum number of merged unparsed line ranges reported for a partial file.
pub const MAX_UNPARSED_RANGES: usize = 20;

/// Inclusive 1-based line range covered by syntax error or missing nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LineRange {
    /// First 1-based line in the range.
    pub start: u32,
    /// Last 1-based line in the range (inclusive).
    pub end: u32,
}

/// Merged unparsed line ranges produced by reparsing verified source bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnparsedLines {
    /// At most [`MAX_UNPARSED_RANGES`] non-touching 1-based inclusive line ranges.
    pub ranges: Vec<LineRange>,
    /// True when more than [`MAX_UNPARSED_RANGES`] non-touching ranges exist.
    pub truncated: bool,
}

/// Reparses `source` with the extraction parser and limits, returning merged 1-based
/// inclusive line ranges for all `ERROR` and `MISSING` nodes without recursion.
pub fn unparsed_lines(
    language: Language,
    source: &[u8],
    limits: &ExtractLimits,
) -> Result<UnparsedLines, AdapterError> {
    if source.len() > limits.max_input_bytes || u32::try_from(source.len()).is_err() {
        return Err(AdapterError::InputTooLarge);
    }
    let started = Instant::now();
    let tree = parse(language, source, started, limits.timeout)?;
    if !tree.root_node().has_error() {
        return Ok(UnparsedLines::default());
    }
    collect_ranges(&tree, source, limits, started)
}

fn collect_ranges(
    tree: &Tree,
    source: &[u8],
    limits: &ExtractLimits,
    started: Instant,
) -> Result<UnparsedLines, AdapterError> {
    let starts = line_starts(source);
    let mut cursor = tree.walk();
    let mut depth = 0usize;
    let mut ranges = Vec::new();
    let mut truncated = false;
    loop {
        if started.elapsed() >= limits.timeout {
            return Err(AdapterError::Timeout);
        }
        let node = cursor.node();
        if node.is_error() || node.is_missing() {
            if !push_range(&mut ranges, node_line_range(node, source, &starts)) {
                truncated = true;
                break;
            }
        } else if node.has_error() && depth < limits.max_depth && cursor.goto_first_child() {
            depth += 1;
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok(UnparsedLines { ranges, truncated });
            }
            depth -= 1;
        }
    }
    Ok(UnparsedLines { ranges, truncated })
}

fn line_starts(source: &[u8]) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, &byte) in source.iter().enumerate() {
        if byte == b'\n' {
            starts.push(index + 1);
        }
    }
    starts
}

fn line_of(starts: &[usize], offset: usize) -> u32 {
    let line = starts.partition_point(|&start| start <= offset);
    u32::try_from(line).unwrap_or(u32::MAX)
}

fn node_line_range(node: Node<'_>, source: &[u8], starts: &[usize]) -> LineRange {
    let start_byte = node.start_byte().min(source.len());
    let end_byte = node.end_byte().min(source.len());
    if start_byte < end_byte {
        return LineRange {
            start: line_of(starts, start_byte),
            end: line_of(starts, end_byte - 1),
        };
    }
    let anchor = if start_byte == source.len()
        && start_byte > 0
        && source.get(start_byte - 1) == Some(&b'\n')
    {
        start_byte - 1
    } else {
        start_byte
    };
    let line = line_of(starts, anchor);
    LineRange {
        start: line,
        end: line,
    }
}

fn push_range(ranges: &mut Vec<LineRange>, range: LineRange) -> bool {
    if let Some(last) = ranges.last_mut()
        && range.start <= last.end.saturating_add(1)
    {
        last.start = last.start.min(range.start);
        last.end = last.end.max(range.end);
        return true;
    }
    if ranges.len() == MAX_UNPARSED_RANGES {
        return false;
    }
    ranges.push(range);
    true
}
