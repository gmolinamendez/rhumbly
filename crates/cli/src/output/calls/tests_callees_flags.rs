#![allow(clippy::expect_used)]

use super::{
    tests::{AWKWARD, render, report, request},
    tests_callees::{call, compact, def, link, nm},
};
use crate::output::{OutputFormat, escaped, escaped_snippet};
use rhumbly_core::Certainty;
use rhumbly_search::calls::{CallQuery, CallResults, DefinitionCount};
use std::borrow::Cow;

#[test]
fn nine_candidates_at_least_and_all_candidates_including_mixed_link_call() {
    let root = def("src/run.php", 1, 1, "run");
    let make_cands = || -> Vec<_> {
        (0..9)
            .map(|i| {
                nm(def(
                    &format!("src/c{i}.php"),
                    10 + i as u64,
                    1,
                    &format!("C{i}.count"),
                ))
            })
            .collect()
    };
    let make_exact = || call(&root, 5, 5, "count", "$x->count();", make_cands(), 9);
    let out = compact(vec![root.clone()], vec![make_exact()], false, false);
    assert!(out.contains("  count at 5  9 candidates\n"), "{out}");

    let mut cut = make_exact();
    cut.targets.truncate(1);
    cut.total.count = 3;
    let out_cut = compact(vec![root.clone()], vec![cut], false, false);
    assert!(
        out_cut.contains("  count at 5  candidates: C0.count src/c0.php:10 (+2 more)\n"),
        "{out_cut}"
    );

    let mut at_least = make_exact();
    at_least.total.at_least = true;
    let out_al = compact(vec![root.clone()], vec![at_least], false, false);
    assert!(
        out_al.contains("  count at 5  at least 9 candidates\n"),
        "{out_al}"
    );

    let mut all_shown = call(&root, 5, 5, "count", "$x->count();", make_cands(), 9);
    all_shown.targets.truncate(2);
    all_shown.total = DefinitionCount {
        count: 2,
        at_least: true,
    };
    let out_maybe = compact(vec![root.clone()], vec![all_shown], false, false);
    assert!(
        out_maybe.contains("C1.count src/c1.php:11 (maybe more)\n"),
        "{out_maybe}"
    );

    let mut mixed = vec![link(
        def("src/l.php", 2, 1, "L.go"),
        Certainty::Inferred,
        "own_type",
        "rhumbly.owntype/2",
    )];
    mixed.extend(make_cands().into_iter().take(4));
    let call_mixed = call(&root, 7, 5, "go", "$x->go();", mixed, 7);
    let out_all = compact(
        vec![root.clone()],
        vec![make_exact(), call_mixed],
        true,
        false,
    );
    for i in 0..9 {
        assert!(out_all.contains(&format!(
            "    candidate: C{i}.count src/c{i}.php:{}\n",
            10 + i
        )));
    }
    assert!(out_all.contains("  go at 7\n    candidate: C0.count src/c0.php:10\n"));
    assert!(out_all.contains("    +2 more\n"), "{out_all}");
}

#[test]
fn one_call_two_links_cut_target_suffix_and_stale_before_brackets() {
    let root = def("src/a.php", 1, 1, "Svc.run");
    let t1 = def("src/t1.php", 10, 1, "T1.m");
    let t2 = def("src/t2.php", 20, 1, "T2.m");
    let l1 = || {
        link(
            t1.clone(),
            Certainty::Inferred,
            "own_type",
            "rhumbly.owntype/2",
        )
    };
    let l2 = link(
        t2,
        Certainty::Inferred,
        "receiver_type",
        "rhumbly.receivertype/2",
    );

    let two = call(&root, 5, 5, "m", "$x->m();", vec![l1(), l2], 2);
    let out = compact(vec![root.clone()], vec![two], false, false);
    assert!(out.contains("1 call to 2 definitions in 2 files"), "{out}");

    let mut lower_bound = call(&root, 6, 5, "m", "$x->m();", vec![l1()], 1);
    lower_bound.total.at_least = true;
    let mut cut_lower_bound = call(&root, 7, 5, "m", "$x->m();", vec![l1()], 3);
    cut_lower_bound.total.at_least = true;
    let out = compact(
        vec![root.clone()],
        vec![lower_bound, cut_lower_bound],
        false,
        false,
    );
    assert!(out.contains("at 6  maybe more targets\n"), "{out}");
    assert!(out.contains("at 7  +at least 2 more targets\n"), "{out}");

    let whole = call(&root, 5, 5, "m", "$x->m();", vec![l1()], 1);
    let mut cut = call(&root, 8, 5, "m", "$x->m();", vec![l1()], 4);
    cut.targets_excluded_stale = 1;
    let out_cut = compact(vec![root], vec![whole, cut], false, false);
    assert!(out_cut.contains("  T1.m:10 at 5\n"), "{out_cut}");
    assert!(
        out_cut.contains("  T1.m:10 at 8  +2 more targets  1 changed since the index\n"),
        "{out_cut}"
    );
}

#[test]
fn snippet_mode_covers_all_four_sections_and_escaping() {
    let root = def("src/a.php", 1, 1, "Svc.run");
    let t1 = def("src/b\u{1}.php", 10, 1, &format!("T{AWKWARD}.ok"));
    let mut l1 = link(t1, Certainty::VerifiedStatic, "scip", "");
    l1.resolver = Cow::Owned(format!("res{AWKWARD}\n/1"));
    let mut s3 = call(&root, 7, 9, "find", "$x->find();", vec![], 2);
    s3.targets_excluded_narrowing = 2;
    let snip_ok = format!("$this->ok({AWKWARD}\n);");
    let bad = format!("bad{AWKWARD}");
    let calls = vec![
        call(&root, 5, 9, "ok", &snip_ok, vec![l1], 1),
        call(
            &root,
            6,
            9,
            "nm",
            "$x->nm();",
            vec![nm(def("src/c.php", 20, 1, "C.nm"))],
            1,
        ),
        s3,
        call(&root, 8, 9, &bad, "bad();", vec![], 0),
    ];
    let mut req = request(CallQuery::Callees);
    req.snippet = true;
    let rep = report(vec![root], CallResults::Callees(calls));
    let out = render(OutputFormat::Compact, &req, &rep);
    assert!(
        !out.contains('\u{1}') && !out.contains('\u{e0001}'),
        "{out}"
    );
    assert!(out.contains(&escaped("src/b\u{1}.php")), "{out}");
    assert!(
        out.contains(&escaped(&format!("res{AWKWARD}\n/1"))),
        "{out}"
    );
    assert!(out.contains(&format!("    5:9  {}\n", escaped_snippet(&snip_ok))));
    assert!(out.contains("  nm  candidates: C.nm src/c.php:20\n    6:9  $x->nm();\n"));
    assert!(out.contains("  find  2 ruled out by the receiver\n    7:9  $x->find();\n"));
    assert!(out.contains(&format!("  {}\n    8:9  bad();\n", escaped(&bad))));
}
