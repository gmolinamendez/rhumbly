#![allow(clippy::expect_used)]

use super::tests::{definition, render_candidates, report, request, site};
use crate::output::OutputFormat;
use rhumbly_core::{ByteRange, Certainty, ReceiverKind, RelativePath, SymbolKind};
use rhumbly_search::{
    calls::{CallQuery, CallResults, Callee, CandidateTarget, DefinitionCount, Enclosing},
    symbols::SymbolHit,
};
use std::borrow::Cow;

pub(super) fn def(path: &str, line: u64, col: u64, name: &str) -> SymbolHit {
    let mut hit = definition();
    hit.path = RelativePath::new(path).expect("path");
    (hit.line, hit.column) = (line, col);
    hit.qualified_name = name.to_owned();
    hit.name = name.rsplit('.').next().unwrap_or(name).to_owned();
    let start = line * 100 + col;
    hit.byte_range = ByteRange::new(start, start + 10).expect("range");
    hit.name_range = hit.byte_range;
    hit
}

pub(super) fn link(
    h: SymbolHit,
    c: Certainty,
    res: &'static str,
    r: &'static str,
) -> CandidateTarget {
    CandidateTarget {
        definition: h,
        certainty: c,
        resolution: res,
        resolver: Cow::Borrowed(r),
    }
}

pub(super) fn nm(hit: SymbolHit) -> CandidateTarget {
    link(
        hit,
        Certainty::Candidate,
        "name_match",
        "rhumbly.namematch/1",
    )
}

pub(super) fn call(
    enclosing: &SymbolHit,
    line: u64,
    col: u64,
    name: &str,
    snippet: &str,
    targets: Vec<CandidateTarget>,
    total: usize,
) -> Callee {
    let mut s = site(ReceiverKind::Expression);
    s.path = enclosing.path.clone();
    (s.line, s.column) = (line, col);
    let start = line * 100 + col;
    s.range = ByteRange::new(start, start + 5).expect("range");
    s.name_range = s.range;
    s.name = name.to_owned();
    s.snippet = snippet.to_owned();
    s.enclosing = Some(Enclosing {
        kind: SymbolKind::Method,
        qualified_name: enclosing.qualified_name.clone(),
    });
    Callee {
        definition: enclosing.clone(),
        site: s,
        targets,
        total: DefinitionCount {
            count: total,
            at_least: false,
        },
        unresolved: total == 0,
        targets_excluded_stale: 0,
        targets_excluded_narrowing: 0,
        certainty: if total == 0 {
            Certainty::Unresolved
        } else {
            Certainty::Candidate
        },
    }
}

pub(super) fn compact(
    roots: Vec<SymbolHit>,
    calls: Vec<Callee>,
    all: bool,
    snippet: bool,
) -> String {
    let mut req = request(CallQuery::Callees);
    (req.all_candidates, req.snippet) = (all, snippet);
    render_candidates(
        OutputFormat::Compact,
        &req,
        &report(roots, CallResults::Callees(calls)),
        all,
    )
}

#[test]
fn links_group_by_target_file_repeat_same_line_and_mark_minority_evidence() {
    let root = def("src/pay/order.php", 332, 25, "OrderService.save");
    let flow = def("src/pay/order.php", 117, 5, "OrderService.flowReady");
    let recv = def("src/pay/order.php", 88, 5, "OrderService.receivers");
    let audit = def("src/pay/audit.php", 12, 5, "Audit.write");
    let own = |h| link(h, Certainty::Inferred, "own_type", "rhumbly.owntype/2");
    let rcv = |h| {
        link(
            h,
            Certainty::Inferred,
            "receiver_type",
            "rhumbly.receivertype/2",
        )
    };
    let calls = vec![
        call(
            &root,
            390,
            9,
            "flowReady",
            "$this->flowReady();",
            vec![own(flow.clone())],
            1,
        ),
        call(
            &root,
            412,
            9,
            "flowReady",
            "$this->flowReady();",
            vec![own(flow.clone())],
            1,
        ),
        call(
            &root,
            412,
            30,
            "flowReady",
            "$this->flowReady();",
            vec![own(flow)],
            1,
        ),
        call(
            &root,
            397,
            9,
            "receivers",
            "$this->receivers();",
            vec![own(recv)],
            1,
        ),
        call(
            &root,
            420,
            9,
            "write",
            "$audit->write();",
            vec![rcv(audit)],
            1,
        ),
    ];
    let out = compact(vec![root], calls, false, false);
    let expected = "\
definition src/pay/order.php:332:25 OrderService.save
5 calls to 3 definitions in 2 files  inferred own_type
(same file)
  OrderService.flowReady:117 at 390, 412, 412
  OrderService.receivers:88 at 397
src/pay/audit.php
  Audit.write:12 at 420  [inferred receiver_type]
";
    assert!(out.starts_with(expected), "got:\n{out}");
    assert!(out.contains("-- 5 results"), "{out}");
}

#[test]
fn links_precede_name_matches_and_only_name_matches_omit_links_heading() {
    let root = def("src/a.php", 10, 1, "Svc.run");
    let linked = def("src/b.php", 20, 1, "Svc.ok");
    let cand = def("src/c.php", 30, 1, "Other.query");
    let c_link = call(
        &root,
        12,
        5,
        "ok",
        "$this->ok();",
        vec![link(
            linked,
            Certainty::Inferred,
            "own_type",
            "rhumbly.owntype/2",
        )],
        1,
    );
    let make_nm = || {
        call(
            &root,
            14,
            5,
            "query",
            "$x->query();",
            vec![nm(cand.clone())],
            1,
        )
    };

    let both = compact(vec![root.clone()], vec![make_nm(), c_link], false, false);
    let links_at = both
        .find("1 call to 1 definition in 1 file")
        .expect("links");
    let nm_at = both
        .find("name only, not links: 1 call to 1 name")
        .expect("nm");
    assert!(
        links_at < nm_at && !both[..nm_at].contains("Other.query"),
        "{both}"
    );

    let only_nm = compact(vec![root.clone()], vec![make_nm()], false, false);
    assert!(!only_nm.contains("definition in"), "{only_nm}");
    assert!(
        only_nm.contains("  query at 14  candidates: Other.query src/c.php:30\n"),
        "{only_nm}"
    );
}

#[test]
fn section_three_reasons_and_section_four_unresolved_order_and_counts() {
    let root = def("src/run.php", 1, 1, "run");
    let s3 = |line, name, total, stale, narrowed| {
        let mut c = call(&root, line, 5, name, "call();", vec![], total);
        (c.targets_excluded_stale, c.targets_excluded_narrowing) = (stale, narrowed);
        c
    };
    let calls = vec![
        s3(10, "find", 3, 0, 3),
        s3(11, "load", 1, 1, 0),
        s3(12, "both", 3, 1, 2),
        s3(13, "bare", 1, 0, 0),
        call(&root, 14, 5, "isset", "isset($a);", vec![], 0),
        call(&root, 15, 5, "trim", "trim($a);", vec![], 0),
        call(&root, 16, 5, "isset", "isset($b);", vec![], 0),
        call(&root, 17, 5, "app", "app();", vec![], 0),
        call(&root, 18, 5, "isset", "isset($c);", vec![], 0),
    ];
    let out = compact(vec![root], calls, false, false);
    let expected_s3 = "\
no listed target, definitions of the name exist: 4 calls to 4 names
  find at 10  3 ruled out by the receiver
  load at 11  1 changed since the index
  both at 12  2 ruled out by the receiver, 1 changed since the index
  bare at 13
";
    assert!(out.contains(expected_s3), "got:\n{out}");
    assert!(out.contains("no callable target found in the index (5 calls): isset x3, trim, app\n"));
}

#[test]
fn multiple_roots_empty_root_and_orphan_definition_stay_separate() {
    let a = def("src/a.php", 10, 1, "A.go");
    let empty = def("src/empty.php", 1, 1, "Empty.go");
    let b = def("src/b.php", 20, 1, "B.go");
    let orphan = def("src/orphan.php", 30, 1, "Orphan.go");
    let calls = vec![
        call(&b, 22, 5, "beta", "beta();", vec![], 0),
        call(&a, 12, 5, "alpha", "alpha();", vec![], 0),
        call(&orphan, 32, 5, "gamma", "gamma();", vec![], 0),
    ];
    let out = compact(vec![a, empty, b], calls, false, false);
    let expected = "\
definition src/a.php:10:1 A.go
no callable target found in the index (1 call): alpha
definition src/empty.php:1:1 Empty.go
definition src/b.php:20:1 B.go
no callable target found in the index (1 call): beta
definition src/orphan.php:30:1 Orphan.go
no callable target found in the index (1 call): gamma
";
    assert!(out.starts_with(expected), "got:\n{out}");
}
