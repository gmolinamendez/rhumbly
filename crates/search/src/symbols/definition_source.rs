//! Whole source of a definition, cut only between lines.

use crate::{BudgetFormat, budget::digits};
use rhumbly_core::ByteRange;

/// Keys, punctuation, indentation and 20-digit numbers around the text in either JSON format.
const JSON_KEY_BYTES: usize = 208;

/// Lines of a definition, read from the verified bytes of its file.
#[derive(Clone)]
pub struct DefinitionSource {
    /// Complete lines with their line endings. The first one starts with its indentation, or at
    /// the definition when other code precedes it.
    pub text: String,
    /// One-based file line of the first line.
    pub first_line: u64,
    /// Lines in `text`.
    pub lines: usize,
    /// Lines of the whole definition.
    pub total_lines: usize,
    /// Bytes the lines after `text` would add to the budget.
    pub missing_cost: usize,
    /// The file is not UTF-8, so U+FFFD stands for its invalid bytes.
    pub lossy: bool,
    /// Bytes the first of those lines would add.
    pub next_line_cost: usize,
}

impl DefinitionSource {
    /// `name_line` is the one-based line of the byte offset `name_start`.
    pub(super) fn read(
        range: ByteRange,
        (name_start, name_line): (u64, u64),
        file: &[u8],
    ) -> Option<Self> {
        let start = usize::try_from(range.start()).ok()?;
        let end = usize::try_from(range.end()).ok()?;
        let before_name = file.get(start..usize::try_from(name_start).ok()?)?;
        let lines_before_name = before_name.iter().filter(|&&byte| byte == b'\n').count();
        let bytes = file.get(line_indentation(file, start)..end)?;
        let text = String::from_utf8_lossy(bytes).into_owned();
        let lines = text.split_inclusive('\n').count();
        Some(Self {
            lossy: std::str::from_utf8(bytes).is_err(),
            text,
            first_line: name_line.checked_sub(u64::try_from(lines_before_name).ok()?)?,
            lines,
            total_lines: lines,
            missing_cost: 0,
            next_line_cost: 0,
        })
    }

    /// Whether lines are missing from the end.
    pub fn truncated(&self) -> bool {
        self.lines < self.total_lines
    }

    /// Bytes this source occupies in `format`. Without any line, what the first one would need.
    pub(super) fn cost(&self, format: BudgetFormat) -> usize {
        let first_line = if self.lines == 0 {
            self.next_line_cost
        } else {
            0
        };
        key_bytes(format) + self.shown_cost(format) + first_line
    }

    /// Bytes the source would occupy without a cut.
    pub(super) fn whole_cost(&self, format: BudgetFormat) -> usize {
        key_bytes(format) + self.shown_cost(format) + self.missing_cost
    }

    fn shown_cost(&self, format: BudgetFormat) -> usize {
        self.line_costs(format).map(|(_, cost)| cost).sum()
    }

    /// Drops the lines that do not fit `budget`.
    pub(super) fn cut_to(&mut self, format: BudgetFormat, budget: usize) {
        let mut left = budget.saturating_sub(key_bytes(format));
        let (mut end, mut lines, mut missing, mut next_line_cost) = (0, 0, 0, 0);
        for (line, cost) in self.line_costs(format) {
            if missing == 0 && cost <= left {
                left -= cost;
                end += line.len();
                lines += 1;
            } else {
                if missing == 0 {
                    next_line_cost = cost;
                }
                missing += cost;
            }
        }
        if missing > 0 {
            self.text.truncate(end);
            self.text.shrink_to_fit();
            self.lines = lines;
            self.missing_cost += missing;
            self.next_line_cost = next_line_cost;
        }
    }

    fn line_costs(&self, format: BudgetFormat) -> impl Iterator<Item = (&str, usize)> {
        self.text
            .split_inclusive('\n')
            .zip(self.first_line..)
            .map(move |(line, number)| {
                let cost = match format {
                    // `number<tab>line<newline>`
                    BudgetFormat::Compact => {
                        digits(number) + format.snippet_len(without_ending(line)) + 2
                    }
                    BudgetFormat::Json | BudgetFormat::Jsonl => format.text_len(line),
                };
                (line, cost)
            })
    }
}

/// Rough bytes of the source and signature of a definition whose file was not read. Half its size
/// stands for line numbers or escapes.
pub(super) fn estimated_cost(format: BudgetFormat, range: Option<ByteRange>) -> usize {
    const LABEL_BYTES: usize = 64;
    let bytes = range
        .and_then(|range| usize::try_from(range.end() - range.start()).ok())
        .unwrap_or(0);
    key_bytes(format) + LABEL_BYTES + bytes + bytes / 2
}

/// Lines of source text without their endings, as compact output prints them.
pub fn source_lines(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive('\n').map(without_ending)
}

fn without_ending(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

fn key_bytes(format: BudgetFormat) -> usize {
    match format {
        BudgetFormat::Compact => 0,
        BudgetFormat::Json | BudgetFormat::Jsonl => JSON_KEY_BYTES,
    }
}

/// Where the line of `start` begins if only spaces and tabs precede it there, otherwise `start`.
fn line_indentation(file: &[u8], start: usize) -> usize {
    let blank = file[..start]
        .iter()
        .rev()
        .take_while(|&&byte| matches!(byte, b' ' | b'\t'))
        .count();
    let line = start - blank;
    if line == 0 || file[line - 1] == b'\n' {
        line
    } else {
        start
    }
}
