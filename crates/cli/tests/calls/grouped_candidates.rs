use super::{
    grouped::{body_bytes, php_repo, run_text, write},
    grouped_size::sized_repo,
    rhumbly, tempdir,
};
use rhumbly_search::{
    BudgetFormat,
    calls::{CallLimits, CallQuery, CallRequest, find_calls},
};
use std::{fmt::Write as _, time::Duration};

fn php_multi_def_repo(defs: usize, calls: usize) -> tempfile::TempDir {
    let repo = tempdir().expect("tempdir");
    let mut classes = String::from("<?php\n");
    for idx in 0..defs {
        writeln!(
            classes,
            "class Stock{idx} {{ public function post($n) {{}} }}"
        )
        .expect("write class");
    }
    write(repo.path(), "src/Stock.php", &classes);
    let mut caller = String::from("<?php\nfunction run($q) {\n");
    for _ in 0..calls {
        caller.push_str("    $q->post(1);\n");
    }
    caller.push_str("}\n");
    write(repo.path(), "src/Run.php", &caller);
    rhumbly(repo.path(), &["index"]).assert().success();
    repo
}

#[test]
fn php_multi_def_name_only_has_no_target_and_tight_charge() {
    for defs in [2usize, 4] {
        let repo = php_multi_def_repo(defs, 60);
        let full = run_text(repo.path(), &["callers", "post", "--limit", "1000"]);
        assert!(!full.contains(" -> "), "no arrow in name-only:\n{full}");
        assert!(
            !full.contains("candidate"),
            "no target/candidates at depth 1:\n{full}"
        );
        assert!(
            full.contains(&format!(
                "name only, not links: 60 calls in 1 file, {defs} definitions share the name\n"
            )),
            "{full}"
        );
        assert!(!full.contains("showing "), "should not be cut:\n{full}");

        let printed = body_bytes(&full);
        let req = CallRequest {
            query: "post".to_owned(),
            operation: CallQuery::Callers { depth: 1 },
            language: None,
            ignore_case: false,
            limit: 1000,
            budget_bytes: 32_768,
            format: BudgetFormat::Compact,
            all_candidates: false,
            snippet: false,
            strict: false,
            timeout: Duration::from_secs(10),
            limits: CallLimits::default(),
        };
        let report = find_calls(repo.path(), &req).expect("find_calls");
        assert!(
            printed <= report.budget_used,
            "defs={defs}: printed {printed} > budget_used {}",
            report.budget_used
        );
        assert!(
            report.budget_used <= 2 * printed,
            "defs={defs}: budget_used {} > 2 * printed ({printed})",
            report.budget_used
        );

        let by_limit = run_text(repo.path(), &["callers", "post", "--limit", "50"]);
        assert!(
            !by_limit.contains(" -> ") && !by_limit.contains("candidate"),
            "limit-cut depth-1 row must have no target:\n{by_limit}"
        );
        assert!(by_limit.starts_with("showing 50 of "), "{by_limit}");

        let by_budget = run_text(
            repo.path(),
            &["callers", "post", "--limit", "1000", "--budget", "250"],
        );
        assert!(
            !by_budget.contains(" -> ") && !by_budget.contains("candidate"),
            "budget-cut depth-1 row must have no target:\n{by_budget}"
        );
        assert!(body_bytes(&by_budget) <= 250, "{by_budget}");
        assert!(by_budget.starts_with("showing "), "{by_budget}");
    }
}

#[test]
fn complete_report_fitting_twice_printed_budget_is_not_cut() {
    let php4 = php_multi_def_repo(4, 60);
    let sized = sized_repo(50, 24);
    let mixed = php_repo();
    let cases: &[(&std::path::Path, &[&str])] = &[
        (php4.path(), &["callers", "post", "--limit", "1000"]),
        (sized.path(), &["callers", "Stock.post", "--limit", "60"]),
        (mixed.path(), &["callers", "Stock.post"]),
        (mixed.path(), &["callers", "Stock.post", "--snippet"]),
        (mixed.path(), &["refs", "post"]),
        (mixed.path(), &["refs", "post", "--snippet"]),
    ];
    for (repo, args) in cases {
        let full = run_text(repo, args);
        assert!(!full.contains("showing "), "{args:?}:\n{full}");
        let printed = body_bytes(&full);
        let budget = (2 * printed).max(256).to_string();
        let mut bounded = args.to_vec();
        bounded.extend(["--budget", &budget]);
        let rerun = run_text(repo, &bounded);
        assert!(
            !rerun.contains("showing "),
            "{args:?} cut at 2x printed ({budget} bytes for {printed} printed):\n{rerun}"
        );
    }
}

#[test]
fn two_overloads_called_on_one_line_count_as_two_calls() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "src/stock.php",
        "<?php\nclass StockA { public function post() {} }\nclass StockB { public function post() {} }\n",
    );
    write(
        repo.path(),
        "src/use.php",
        "<?php\nfunction go($x) {\n    $x->post(); $x->post();\n}\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    for extra in [&[][..], &["--all-candidates"][..]] {
        let mut args = vec!["callers", "post"];
        args.extend_from_slice(extra);
        let out = run_text(repo.path(), &args);
        assert!(
            out.contains("name only, not links: 2 calls in 1 file, 2 definitions share the name\n"),
            "{args:?}:\n{out}"
        );
        assert!(out.contains("-- 4 results"), "{args:?}:\n{out}");
    }
}

#[test]
fn depth_two_with_name_only_first_hop_prints_note_and_candidates() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "src/stock.php",
        "<?php\nclass StockA { public function post() {} }\nclass StockB { public function post() {} }\n",
    );
    write(
        repo.path(),
        "src/mid.php",
        "<?php\nclass Mid {\n    public function step($x) { $x->post(); }\n}\n",
    );
    write(
        repo.path(),
        "src/top.php",
        "<?php\nclass Top {\n    public function linked(Mid $m, $x) { $m->step($x); }\n    public function loose($m, $x) { $m->step($x); }\n}\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let out = run_text(repo.path(), &["callers", "StockA.post", "--depth", "2"]);
    let note = "note: a row at depth 2 or more is only as certain as the row it continues\n";
    let note_at = out.find(note).expect("depth certainty note");
    let first_heading = out
        .find("1 call in 1 file  inferred receiver_type\n")
        .expect("links heading");
    assert!(note_at < first_heading, "{out}");
    assert!(
        out.contains("  Top.linked: 3 -> Mid.step src/mid.php:3 depth 2\n"),
        "{out}"
    );
    let nm_at = out
        .find("name only, not links:")
        .expect("name-only section");
    let nm_section = &out[nm_at..];
    assert!(
        !nm_section.contains(" -> "),
        "never -> in name-only section:\n{out}"
    );
    assert!(
        nm_section.contains("  Mid.step: 3 depth 1\n"),
        "depth-1 name-only row must omit target/candidates:\n{out}"
    );
    assert!(
        nm_section.contains("  Top.loose: 4 candidates: Mid.step src/mid.php:3 depth 2\n"),
        "depth-2 name-only row must list candidates:\n{out}"
    );
}

#[test]
fn a_name_only_call_is_listed_once_with_the_candidates_of_every_depth() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "a.php",
        "<?php\nclass A { function post() {} }\nclass B { function run($a) { $a->post(); } }\nclass C { function run($b) { $b->run(1); } }\nclass D { function go($c) { $c->run(2); } }\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();
    let out = run_text(repo.path(), &["callers", "post", "--depth", "3"]);
    let rows: Vec<&str> = out.lines().filter(|line| line.starts_with("  ")).collect();
    assert_eq!(
        rows,
        [
            "  B.run: 3 depth 1",
            "  C.run: 4 candidates: B.run a.php:3, C.run a.php:4 depth 2",
            "  D.go: 5 candidates: B.run a.php:3, C.run a.php:4 depth 2",
        ],
        "{out}"
    );
    assert!(
        out.contains("name only, not links: 3 calls in 1 file"),
        "{out}"
    );

    let budget = (2 * body_bytes(&out)).to_string();
    let bounded = run_text(
        repo.path(),
        &["callers", "post", "--depth", "3", "--budget", &budget],
    );
    assert!(!bounded.contains("showing "), "{bounded}");
}

#[test]
fn a_first_level_call_names_a_candidate_that_was_not_queried() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "a.php",
        "<?php\nclass A { function post($n) {} }\nclass B { function post($q) { $q->post(1); } }\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();
    let deep = run_text(repo.path(), &["callers", "A.post", "--depth", "3"]);
    assert!(
        deep.contains("  B.post: 3 candidates: A.post a.php:2, B.post a.php:3 depth 1\n"),
        "{deep}"
    );
    assert_eq!(deep.matches("  B.post: 3").count(), 1, "{deep}");
}

#[test]
fn all_candidates_prints_one_row_per_candidate() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "src/stock.php",
        "<?php\nclass StockA { public function post() {} }\nclass StockB { public function post() {} }\n",
    );
    write(
        repo.path(),
        "src/use.php",
        "<?php\nfunction go($x) {\n    $x->post();\n}\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let out = run_text(repo.path(), &["callers", "post", "--all-candidates"]);
    assert!(
        out.contains("name only, not links: 1 call in 1 file, 2 definitions share the name\n"),
        "{out}"
    );
    assert!(
        out.contains("  go: 3 candidate: StockA.post src/stock.php:2\n"),
        "{out}"
    );
    assert!(
        out.contains("  go: 3 candidate: StockB.post src/stock.php:3\n"),
        "{out}"
    );
    assert!(!out.contains(" -> "), "{out}");
}

#[test]
fn snippet_flag_prints_one_line_per_call_for_callers_and_refs() {
    let repo = php_repo();
    let callers = run_text(repo.path(), &["callers", "Stock.post", "--snippet"]);
    assert!(
        callers.contains(
            "  SaleController.store\n    4:17          $stock->post();\n    5:17          $stock->post();\n    6:17          $stock->post();\n"
        ),
        "expected per-call snippet lines:\n{callers}"
    );

    let refs = run_text(repo.path(), &["refs", "post", "--snippet"]);
    assert!(
        refs.contains("  SaleController.store\n    4:17          $stock->post();\n"),
        "expected per-call snippet lines in refs:\n{refs}"
    );

    for cmd in ["callers", "refs"] {
        let query = if cmd == "callers" {
            "Stock.post"
        } else {
            "post"
        };
        for format in ["json", "jsonl"] {
            let plain = run_text(repo.path(), &[cmd, query, "--format", format]);
            let with_snippet =
                run_text(repo.path(), &[cmd, query, "--format", format, "--snippet"]);
            assert_eq!(plain, with_snippet, "{cmd} {format} changed with --snippet");
        }
    }
}

#[test]
fn small_budget_bounds_bytes_with_showing_notice_and_no_half_row() {
    let repo = php_repo();
    for (cmd, query, budget) in [("callers", "Stock.post", 260), ("refs", "post", 180)] {
        let budget_str = budget.to_string();
        let out = run_text(repo.path(), &[cmd, query, "--budget", &budget_str]);
        let first = out.lines().next().expect("first line");
        assert!(
            first.starts_with("showing ")
                && !first.starts_with("showing 0 of ")
                && first.contains(" of "),
            "{cmd}: {out}"
        );
        let bytes = body_bytes(&out);
        assert!(
            bytes <= budget,
            "{cmd}: printed {bytes} > budget {budget}\n{out}"
        );
        let rows: Vec<&str> = out.lines().filter(|line| line.starts_with("  ")).collect();
        assert!(!rows.is_empty(), "{cmd} should show grouped rows:\n{out}");
        for line in rows {
            assert!(line.contains(": "), "half row in {cmd}: {line:?}\n{out}");
        }
    }
}
