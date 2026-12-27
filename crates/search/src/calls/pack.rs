use crate::TruncationReason;

/// Admits results while they fit the result limit and byte budget.
///
/// Truncation is recorded only through [`Pack::omit`], where a concrete row or target is dropped.
pub(super) struct Pack {
    budget: usize,
    limit: usize,
    hits: usize,
    pub(super) used: usize,
    pub(super) omitted: usize,
    /// Targets dropped from an admitted result.
    pub(super) cut_targets: usize,
    /// Queried definitions the budget has no room for, so their calls were never looked up.
    pub(super) cut_roots: usize,
    /// Results may exist that were never counted.
    pub(super) uncounted: bool,
    pub(super) reason: Option<TruncationReason>,
}

impl Pack {
    pub(super) fn new(limit: usize, budget: usize) -> Self {
        Self {
            budget,
            limit,
            hits: 0,
            used: 0,
            omitted: 0,
            cut_targets: 0,
            cut_roots: 0,
            uncounted: false,
            reason: None,
        }
    }

    /// Whether another result charged at least `minimum` bytes could still be admitted.
    pub(super) fn permits(&self, minimum: usize) -> bool {
        self.reason.is_none() && self.hits < self.limit && self.used + minimum <= self.budget
    }

    /// Records `count` dropped results and the first reason anything was dropped.
    pub(super) fn omit(&mut self, count: usize, reason: TruncationReason) {
        self.reason.get_or_insert(reason);
        self.omitted += count;
    }

    /// Counts dropped results whose reason is a separate cap rather than the budget or limit.
    pub(super) fn dropped(&mut self, count: usize) {
        self.omitted += count;
    }

    /// Admits a concrete row when it can fit; otherwise records it as omitted.
    pub(super) fn admit(&mut self, minimum: usize) -> bool {
        if self.permits(minimum) {
            return true;
        }
        let reason = if self.hits >= self.limit {
            TruncationReason::Limit
        } else {
            TruncationReason::Budget
        };
        self.omit(1, reason);
        false
    }

    /// Whether enough dropped results were counted to stop looking at more.
    pub(super) fn counted(&mut self, cap: usize) -> bool {
        let reached = self.reason.is_some() && self.omitted >= cap;
        self.uncounted |= reached;
        reached
    }

    /// Records that the budget dropped a target of an admitted result.
    pub(super) fn cut_target(&mut self) {
        self.reason.get_or_insert(TruncationReason::Budget);
        self.cut_targets += 1;
    }

    /// Returned and dropped results together.
    pub(super) fn total(&self) -> usize {
        self.hits + self.omitted
    }

    /// Reserves budget for a root definition. The caller chooses what to do with a refusal.
    pub(super) fn root(&mut self, cost: usize) -> bool {
        if self.reason.is_some() || self.used + cost > self.budget {
            self.reason.get_or_insert(TruncationReason::Budget);
            self.cut_roots += 1;
            self.uncounted = true;
            return false;
        }
        self.used += cost;
        true
    }

    /// Charges one result of `cost` bytes, or records it as omitted.
    pub(super) fn offer(&mut self, cost: usize) -> bool {
        if !self.admit(cost) {
            return false;
        }
        self.used += cost;
        self.hits += 1;
        true
    }

    /// Charges optional detail without changing result counts or truncation.
    pub(super) fn detail(&mut self, cost: usize) -> bool {
        if cost > self.remaining() {
            return false;
        }
        self.used += cost;
        true
    }

    pub(super) fn remaining(&self) -> usize {
        self.budget.saturating_sub(self.used)
    }
}
