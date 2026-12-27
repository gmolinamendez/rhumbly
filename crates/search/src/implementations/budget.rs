//! Incremental compact byte-budget tracker for `rhumbly implementations` output (FR-04, FR-11).

use super::Implementation;
use crate::{BudgetFormat, MAX_LIMIT, budget::digits};
use rhumbly_core::Certainty;
use std::collections::{BTreeMap, BTreeSet};

const COUNT_DIGITS: usize = 5;
const ROOT_LINE_LEN: usize = "(root)\n".len();
const _: () = assert!(MAX_LIMIT < 100_000);

type SectionKey = (usize, &'static str, Certainty);

/// Splits a canonical relative path into its parent directory and file name.
pub fn split_directory(path: &str) -> (Option<&str>, &str) {
    match path.rsplit_once('/') {
        Some((dir, file)) => (Some(dir), file),
        None => (None, path),
    }
}

#[derive(Default)]
struct SectionState {
    count: usize,
    has_root: bool,
    directories: BTreeSet<String>,
}

/// Incremental byte-budget tracker for grouped compact `rhumbly implementations` output.
#[derive(Default)]
pub struct CompactImplementationsBudget {
    sections: BTreeMap<SectionKey, SectionState>,
}

impl CompactImplementationsBudget {
    /// Creates an empty tracker for compact `implementations` output.
    pub fn new() -> Self {
        Self::default()
    }

    /// Additional bytes required to admit `item`.
    pub fn cost(&self, item: &Implementation) -> usize {
        let hit = &item.definition;
        let key = (item.depth, hit.kind.as_str(), hit.provenance.certainty);
        let section = self.sections.get(&key);
        let heading = heading_cost(section, item);
        let (dir, file) = split_directory(hit.path.as_str());
        let dir_seen = section.is_some_and(|state| match dir {
            Some(name) => state.directories.contains(name),
            None => state.has_root,
        });
        let dir_cost = if dir_seen {
            0
        } else {
            dir.map_or(ROOT_LINE_LEN, |name| {
                BudgetFormat::Compact.text_len(name) + "/\n".len()
            })
        };
        let row_cost = "  ".len()
            + BudgetFormat::Compact.text_len(file)
            + ":".len()
            + digits(hit.line)
            + " ".len()
            + BudgetFormat::Compact.text_len(&hit.qualified_name)
            + "\n".len();
        heading + dir_cost + row_cost
    }

    /// Commits `item` after it has been admitted to the budget.
    pub fn record(&mut self, item: &Implementation) {
        let hit = &item.definition;
        let key = (item.depth, hit.kind.as_str(), hit.provenance.certainty);
        let section = self.sections.entry(key).or_default();
        section.count += 1;
        match split_directory(hit.path.as_str()).0 {
            Some(dir) => {
                section.directories.insert(dir.to_owned());
            }
            None => {
                section.has_root = true;
            }
        }
    }
}

fn heading_cost(section: Option<&SectionState>, item: &Implementation) -> usize {
    let hit = &item.definition;
    match section {
        None => {
            let kind_len = hit.kind.as_str().len().max(hit.kind.plural_str().len());
            COUNT_DIGITS
                + " ".len()
                + kind_len
                + " at depth ".len()
                + digits(item.depth as u64)
                + "  ".len()
                + hit.provenance.certainty.as_str().len()
                + "\n".len()
        }
        Some(state) => {
            let next_digits = digits((state.count + 1) as u64);
            let reserved = digits(state.count as u64).max(COUNT_DIGITS);
            next_digits.saturating_sub(reserved)
        }
    }
}
