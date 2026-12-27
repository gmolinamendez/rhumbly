#![allow(clippy::expect_used)]

use super::tests::{
    AWKWARD,
    budget::{make_def, make_site, make_target, printed_body_bytes},
    render_candidates, report, request,
};
use crate::output::OutputFormat;
use proptest::prelude::*;
use rhumbly_core::Certainty;
use rhumbly_search::{
    BudgetFormat,
    calls::{
        CallQuery, CallResults, Callee, CompactCalleesBudget, DefinitionCount, definition_cost,
    },
    symbols::SymbolHit,
};

#[derive(Clone, Debug)]
struct Spec {
    def_idx: usize,
    name_idx: usize,
    awk_name: bool,
    awk_snip: bool,
    line: u64,
    col: u64,
    slot: u64,
    targets: Vec<(usize, bool, u8)>,
    unresolved: bool,
    extra_total: usize,
    at_least: bool,
    stale: usize,
    narrowed: usize,
}

fn spec_strategy() -> impl Strategy<Value = Spec> {
    let num = prop_oneof![Just(0usize), 1usize..4, Just(usize::MAX)];
    (
        (0usize..3, 0usize..5, any::<bool>(), any::<bool>()),
        (prop_oneof![1u64..200, Just(u64::MAX)], 1u64..80, 0u64..25),
        prop::collection::vec((0usize..8, any::<bool>(), 0u8..5), 0..=6),
        (
            any::<bool>(),
            prop_oneof![0usize..8, Just(usize::MAX)],
            any::<bool>(),
            num.clone(),
            num,
        ),
    )
        .prop_map(|(a, b, targets, c)| Spec {
            def_idx: a.0,
            name_idx: a.1,
            awk_name: a.2,
            awk_snip: a.3,
            line: b.0,
            col: b.1,
            slot: b.2,
            targets,
            unresolved: c.0,
            extra_total: c.1,
            at_least: c.2,
            stale: c.3,
            narrowed: c.4,
        })
}

fn build_callee(spec: &Spec, roots: &[SymbolHit]) -> Callee {
    let def = &roots[spec.def_idx % roots.len()];
    let name = format!(
        "call_{}{}",
        spec.name_idx,
        if spec.awk_name { AWKWARD } else { "" }
    );
    let snip = if spec.awk_snip {
        format!("$this->call({AWKWARD}\n);")
    } else {
        "$this->call();".to_owned()
    };
    let s = make_site(
        def.path.as_str(),
        &name,
        (spec.line, spec.col, spec.slot * 16),
        Some("Owner.run"),
        Certainty::Explicit,
        &snip,
    );
    let targets: Vec<_> = if spec.unresolved {
        Vec::new()
    } else {
        spec.targets
            .iter()
            .map(|&(i, a, e)| make_target(make_def(i, a), e))
            .collect()
    };
    let count = if spec.unresolved {
        0
    } else {
        targets
            .len()
            .saturating_add(spec.stale)
            .saturating_add(spec.narrowed)
            .saturating_add(spec.extra_total)
    };
    Callee {
        definition: def.clone(),
        site: s,
        targets,
        total: DefinitionCount {
            count,
            at_least: spec.at_least,
        },
        unresolved: spec.unresolved,
        targets_excluded_stale: if spec.unresolved { 0 } else { spec.stale },
        targets_excluded_narrowing: if spec.unresolved { 0 } else { spec.narrowed },
        certainty: if spec.unresolved {
            Certainty::Unresolved
        } else {
            Certainty::Candidate
        },
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn compact_callees_budget_covers_printed_bytes_in_any_order(
        root_count in 1usize..=3,
        awk_roots in any::<bool>(),
        all_candidates in any::<bool>(),
        snippet in any::<bool>(),
        rotate in 0usize..16,
        reversed in any::<bool>(),
        specs in prop::collection::vec(spec_strategy(), 0..=24),
    ) {
        let roots: Vec<_> = (0..root_count).map(|i| make_def(i, awk_roots && i == 0)).collect();
        let mut callees: Vec<_> = specs.iter().map(|s| build_callee(s, &roots)).collect();
        if !callees.is_empty() {
            let shift = rotate % callees.len();
            callees.rotate_left(shift);
        }
        if reversed {
            callees.reverse();
        }
        let mut budget = CompactCalleesBudget::new(all_candidates, snippet);
        let mut charged: usize = roots.iter().map(|r| definition_cost(BudgetFormat::Compact, r)).sum();
        for c in &callees {
            charged += budget.cost(c);
            budget.record(c);
        }
        let mut req = request(CallQuery::Callees);
        (req.all_candidates, req.snippet) = (all_candidates, snippet);
        let rep = report(roots, CallResults::Callees(callees));
        let compact = render_candidates(OutputFormat::Compact, &req, &rep, all_candidates);
        let printed = printed_body_bytes(&compact);
        prop_assert!(
            printed <= charged,
            "all={all_candidates} snippet={snippet} printed={printed} > charged={charged}\n{compact}"
        );
    }
}
