use crate::{SearchHit, Truncation, TruncationReason};
use rhumbly_core::needs_terminal_escape;

/// Output format whose rendered bytes a budget is charged for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetFormat {
    /// Terminal text.
    Compact,
    /// Indented JSON.
    Json,
    /// JSON on a single line.
    Jsonl,
}

impl BudgetFormat {
    /// Exact bytes `text` occupies once this format has escaped it.
    pub fn text_len(self, text: &str) -> usize {
        text.chars()
            .map(|character| match self {
                Self::Compact if needs_terminal_escape(character) => {
                    character.escape_unicode().count()
                }
                Self::Compact => character.len_utf8(),
                Self::Json | Self::Jsonl => json_len(character),
            })
            .sum()
    }

    /// Exact bytes of source text, whose tabs compact output prints as spaces.
    pub(crate) fn snippet_len(self, text: &str) -> usize {
        match self {
            Self::Compact => {
                text.split('\t')
                    .map(|part| self.text_len(part) + 1)
                    .sum::<usize>()
                    - 1
            }
            Self::Json | Self::Jsonl => self.text_len(text),
        }
    }
}

fn json_len(character: char) -> usize {
    match character {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        control if control < ' ' => 6,
        other => other.len_utf8(),
    }
}

/// Decimal digits of a number in compact output.
pub(crate) fn digits(number: u64) -> usize {
    number
        .checked_ilog10()
        .map_or(1, |power| power as usize + 1)
}

/// Matches counted past a closed budget within one file before that file's scan stops.
pub(crate) const FILE_MATCH_CAP: usize = 100_000;

/// Fixed bytes of a pretty-printed search result inside the envelope: every key, 64-character
/// digests, the longest labels, and seven-digit numbers, because indexed files are at most 8 MiB.
const JSON_RESULT_BYTES: usize = 520;
/// The same result on a single line, with its separator.
const JSONL_RESULT_BYTES: usize = 360;

/// Upper bound on the bytes one search result occupies in `format`.
pub fn result_cost(format: BudgetFormat, hit: &SearchHit) -> usize {
    let snippet = hit.snippet.as_ref().map_or("", |snippet| &snippet.text);
    let text = format.text_len(hit.path.as_str()) + format.snippet_len(snippet);
    let fixed = match format {
        BudgetFormat::Json => JSON_RESULT_BYTES,
        BudgetFormat::Jsonl => JSONL_RESULT_BYTES,
        // `path:line:column: snippet`, or the path alone, and the newline.
        BudgetFormat::Compact => {
            return text
                + hit.line.map_or(0, |line| digits(line) + 1)
                + hit.column.map_or(0, |column| digits(column) + 3)
                + 1;
        }
    };
    fixed + text + format.text_len(hit.provenance.extractor)
}

/// Admits results in order while they fit the byte budget and result limit.
pub(crate) struct Collector<Hit = SearchHit> {
    format: BudgetFormat,
    limit: usize,
    budget: usize,
    used: usize,
    omitted: usize,
    file_omitted: usize,
    cap_tripped: bool,
    first_rejected_cost: Option<usize>,
    reason: Option<TruncationReason>,
    hits: Vec<Hit>,
}

/// What the collector admitted.
pub(crate) struct Collected<Hit> {
    pub(crate) hits: Vec<Hit>,
    pub(crate) used: usize,
    pub(crate) truncation: Truncation,
    pub(crate) first_rejected_cost: Option<usize>,
}

impl<Hit> Collector<Hit> {
    pub(crate) fn new(format: BudgetFormat, limit: usize, budget: usize) -> Self {
        Self {
            format,
            limit,
            budget,
            used: 0,
            omitted: 0,
            file_omitted: 0,
            cap_tripped: false,
            first_rejected_cost: None,
            reason: None,
            hits: Vec::new(),
        }
    }

    /// Format the results are charged for.
    pub(crate) fn format(&self) -> BudgetFormat {
        self.format
    }

    /// Whether later results can no longer be admitted.
    pub(crate) fn is_closed(&self) -> bool {
        self.reason.is_some()
    }

    /// Stops before visiting the next candidate once the requested result count is reached.
    pub(crate) fn stop_at_limit(&mut self) -> bool {
        if self.hits.len() == self.limit {
            self.reason = Some(TruncationReason::Limit);
            true
        } else {
            false
        }
    }

    /// Stops when the next candidate cannot fit even at its minimum charged cost.
    pub(crate) fn stop_at_budget(&mut self, minimum_cost: usize) -> bool {
        if self.used + minimum_cost <= self.budget {
            return false;
        }
        self.reason = Some(TruncationReason::Budget);
        if self.hits.is_empty() {
            self.first_rejected_cost = Some(minimum_cost);
        }
        true
    }

    /// Bytes the budget still admits.
    pub(crate) fn remaining(&self) -> usize {
        self.budget - self.used
    }

    /// Closes the collector after a result that was cut to the budget.
    pub(crate) fn exhaust_budget(&mut self) {
        self.reason.get_or_insert(TruncationReason::Budget);
    }

    /// Closes the collector at the query deadline, marking the omitted count a lower bound.
    pub(crate) fn time_out(&mut self) {
        self.reason.get_or_insert(TruncationReason::QueryTimeout);
        self.cap_tripped = true;
    }

    /// Closes a bounded search when some candidates could not be enumerated.
    pub(crate) fn cap_candidates(&mut self) {
        self.reason.get_or_insert(TruncationReason::CandidateCap);
        self.cap_tripped = true;
    }

    /// The count may exclude matches after early termination within a file.
    pub(crate) fn mark_lower_bound(&mut self) {
        self.cap_tripped = true;
    }

    /// Starts counting omitted matches for the next file.
    pub(crate) fn begin_file(&mut self) {
        self.file_omitted = 0;
    }

    /// Whether the current file's omitted-match cap was reached.
    pub(crate) fn should_stop(&self) -> bool {
        self.file_omitted >= FILE_MATCH_CAP
    }

    /// Counts a match without building its result.
    pub(crate) fn omit(&mut self) {
        self.omitted += 1;
        self.file_omitted += 1;
        self.cap_tripped |= self.should_stop();
    }

    /// Admits the hit if its conservative byte cost fits the remaining budget.
    pub(crate) fn offer_costed(&mut self, hit: Hit, cost: usize) -> Option<&Hit> {
        if self.reason.is_none() {
            if self.hits.len() >= self.limit {
                self.reason = Some(TruncationReason::Limit);
            } else if self.used + cost > self.budget {
                self.reason = Some(TruncationReason::Budget);
                if self.hits.is_empty() {
                    self.first_rejected_cost = Some(cost);
                }
            }
        }
        if self.reason.is_some() {
            self.omit();
            return None;
        }
        self.used += cost;
        self.hits.push(hit);
        self.hits.last()
    }

    /// Returns the admitted results; `unexamined_files` marks the omitted count a lower bound.
    pub(crate) fn finish(self, unexamined_files: usize) -> Collected<Hit> {
        Collected {
            truncation: Truncation {
                reason: self.reason,
                omitted_results: self.omitted,
                omitted_is_lower_bound: self.cap_tripped || unexamined_files > 0,
            },
            hits: self.hits,
            used: self.used,
            first_rejected_cost: self.first_rejected_cost,
        }
    }
}

impl Collector<SearchHit> {
    /// Admits a search hit at its cost in the output format.
    pub(crate) fn offer(&mut self, hit: SearchHit) {
        let cost = result_cost(self.format, &hit);
        self.offer_costed(hit, cost);
    }
}
