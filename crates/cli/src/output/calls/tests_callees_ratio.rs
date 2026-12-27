#![allow(clippy::expect_used)]

use super::tests::{
    budget::{make_def, make_site, make_target, printed_body_bytes},
    render_candidates, report, request,
};
use crate::output::OutputFormat;
use rhumbly_core::Certainty;
use rhumbly_search::{
    BudgetFormat,
    calls::{
        CallQuery, CallResults, Callee, CompactCalleesBudget, DefinitionCount, definition_cost,
    },
    symbols::SymbolHit,
};

fn mixed_callee(
    i: usize,
    root: &SymbolHit,
    own: &SymbolHit,
    rcv: &SymbolHit,
    cands: &[SymbolHit],
) -> Callee {
    let pos = (10 + i as u64, 9, i as u64 * 20);
    let (name, snip, targets, total, unres, stale, nar) = if i < 12 {
        let (tgt, ev) = if i < 9 { (own, 0) } else { (rcv, 1) };
        (
            "work",
            "    $this->work();",
            vec![make_target(tgt.clone(), ev)],
            1,
            false,
            0,
            0,
        )
    } else if i < 22 {
        let name = if i < 17 { "queryScalar" } else { "count" };
        let list = cands.iter().map(|h| make_target(h.clone(), 4)).collect();
        (name, "    $db->count();", list, 6, false, 0, 0)
    } else if i < 27 {
        (
            "find",
            "    $this->find();",
            Vec::new(),
            3,
            false,
            usize::from(i == 26),
            2,
        )
    } else {
        let name = ["isset", "trim", "empty", "app", "implode"][(i - 27) % 5];
        (name, "    isset($a);", Vec::new(), 0, true, 0, 0)
    };
    Callee {
        definition: root.clone(),
        site: make_site(
            root.path.as_str(),
            name,
            pos,
            Some("Owner.run"),
            Certainty::Explicit,
            snip,
        ),
        targets,
        total: DefinitionCount {
            count: total,
            at_least: false,
        },
        unresolved: unres,
        targets_excluded_stale: stale,
        targets_excluded_narrowing: nar,
        certainty: if unres {
            Certainty::Unresolved
        } else {
            Certainty::Candidate
        },
    }
}

#[test]
fn fifty_mixed_callees_charge_is_at_most_twice_printed_bytes() {
    let (root, own, rcv) = (make_def(0, false), make_def(1, false), make_def(2, false));
    let cands: Vec<_> = (3..9).map(|i| make_def(i, false)).collect();
    for (all, snippet) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut budget = CompactCalleesBudget::new(all, snippet);
        let mut charged = definition_cost(BudgetFormat::Compact, &root);
        let callees: Vec<_> = (0..50)
            .map(|i| {
                let c = mixed_callee(i, &root, &own, &rcv, &cands);
                charged += budget.cost(&c);
                budget.record(&c);
                c
            })
            .collect();
        let mut req = request(CallQuery::Callees);
        (req.all_candidates, req.snippet) = (all, snippet);
        let rep = report(vec![root.clone()], CallResults::Callees(callees));
        let compact = render_candidates(OutputFormat::Compact, &req, &rep, all);
        let printed = printed_body_bytes(&compact);
        assert!(
            printed <= charged && charged <= 2 * printed,
            "all={all} snippet={snippet}: printed={printed} charged={charged}"
        );
    }
}
