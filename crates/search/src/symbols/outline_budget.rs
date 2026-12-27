//! Incremental compact byte-budget tracker for `rhumbly outline` output (FR-04, FR-11).

use super::SymbolHit;
use crate::{BudgetFormat, budget::digits};

const TOP_LEVEL_LINE_LEN: usize = "in (top level)\n".len();

/// Enclosing container of a definition, derived from its qualified name without `.name`.
pub fn outline_container(hit: &SymbolHit) -> Option<&str> {
    hit.qualified_name
        .strip_suffix(&hit.name)
        .and_then(|prefix| prefix.strip_suffix('.'))
}

/// Incremental byte-budget tracker for grouped compact `rhumbly outline` output.
#[derive(Default)]
pub struct CompactOutlineBudget {
    started: bool,
    container: Option<String>,
}

impl CompactOutlineBudget {
    /// Creates an empty tracker for compact `outline` output.
    pub fn new() -> Self {
        Self::default()
    }

    /// Additional bytes required to admit `hit`.
    pub fn cost(&self, hit: &SymbolHit) -> usize {
        let path_cost = if self.started {
            0
        } else {
            BudgetFormat::Compact.text_len(hit.path.as_str()) + 1
        };
        let next = outline_container(hit);
        let container_cost = if next == self.container.as_deref() {
            0
        } else {
            match next {
                Some(container) => "in ".len() + BudgetFormat::Compact.text_len(container) + 1,
                None => TOP_LEVEL_LINE_LEN,
            }
        };
        let signature_cost = if hit.signature.is_empty() {
            0
        } else {
            "  ".len() + BudgetFormat::Compact.text_len(&hit.signature)
        };
        let row_cost = digits(hit.line)
            + " ".len()
            + hit.kind.as_str().len()
            + " ".len()
            + BudgetFormat::Compact.text_len(&hit.name)
            + signature_cost
            + "\n".len();
        path_cost + container_cost + row_cost
    }

    /// Commits `hit` after it has been admitted to the budget.
    pub fn record(&mut self, hit: &SymbolHit) {
        self.started = true;
        self.container = outline_container(hit).map(str::to_owned);
    }
}
