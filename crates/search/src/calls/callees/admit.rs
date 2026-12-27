//! Compact admission and SCIP callee packing for `rhumbly callees`.

use super::{
    super::{
        CallSite, Callee, CandidateTarget, DefinitionCount, Root,
        cost::{CompactCalleesBudget, NAME_MATCH, callee_cost, target_cost},
        count,
        pack::Pack,
        semantic::callees::ScipCalleeSite,
        state::State,
    },
    Listed, charge,
};
use crate::TruncationReason;
use rhumbly_core::Certainty;

/// Admits one compact callee, dropping trailing targets until it fits without turning a linked
/// call into a name-only call or a targeted call into an empty-target call.
pub(super) fn admit_compact(
    pack: &mut Pack,
    budget: &mut CompactCalleesBudget,
    mut callee: Callee,
    results: &mut Vec<Callee>,
) {
    if !pack.admit(0) {
        return;
    }
    let had_target = !callee.targets.is_empty();
    let had_link = callee.targets.iter().any(|t| t.resolution != NAME_MATCH);
    let mut dropped = false;
    loop {
        let cost = budget.cost(&callee);
        if cost <= pack.remaining() {
            if pack.offer(cost) {
                if dropped {
                    pack.cut_target();
                }
                budget.record(&callee);
                results.push(callee);
            }
            return;
        }
        if callee.targets.pop().is_none() {
            pack.omit(1, TruncationReason::Budget);
            return;
        }
        dropped = true;
        let lost_all = had_target && callee.targets.is_empty();
        let lost_links = had_link && !callee.targets.iter().any(|t| t.resolution != NAME_MATCH);
        if lost_all || lost_links {
            pack.omit(1, TruncationReason::Budget);
            return;
        }
    }
}

pub(super) fn push_scip_callee(
    state: &mut State<'_, '_>,
    root: &Root,
    mut scip: ScipCalleeSite,
    compact_budget: Option<&mut CompactCalleesBudget>,
    results: &mut Vec<Callee>,
) {
    let total_count = scip.targets.len();
    let total = count(total_count, state.limits().count_cap, false);
    let target_cap = state.limits().target_cap;
    if let Some(compact) = compact_budget {
        if scip.targets.len() > target_cap {
            state.reasons.insert("target_cap");
            scip.targets.truncate(target_cap);
        }
        let callee = scip_callee(root, scip.site, scip.targets, total);
        admit_compact(&mut state.pack, compact, callee, results);
        return;
    }
    let format = state.request.format;
    let needed = callee_cost(format, &scip.site, &root.1);
    if !state.pack.admit(needed) {
        return;
    }
    let budget = state.pack.remaining() - needed;
    let mut listed = Listed {
        targets: Vec::new(),
        cost: 0,
        excluded: 0,
        narrowed: 0,
        budget_cut: false,
    };
    for target in scip.targets {
        if listed.targets.len() == target_cap {
            state.reasons.insert("target_cap");
            break;
        }
        let cost = target_cost(format, &target);
        if listed.cost + cost > budget {
            listed.budget_cut = true;
            break;
        }
        listed.cost += cost;
        listed.targets.push(target);
    }
    if !charge(&mut state.pack, needed, &listed) {
        return;
    }
    results.push(scip_callee(root, scip.site, listed.targets, total));
}

fn scip_callee(
    root: &Root,
    site: CallSite,
    targets: Vec<CandidateTarget>,
    total: DefinitionCount,
) -> Callee {
    let unresolved = total.count == 0;
    Callee {
        definition: root.1.clone(),
        site,
        targets,
        total,
        unresolved,
        targets_excluded_stale: 0,
        targets_excluded_narrowing: 0,
        certainty: if unresolved {
            Certainty::Unresolved
        } else {
            Certainty::VerifiedStatic
        },
    }
}
