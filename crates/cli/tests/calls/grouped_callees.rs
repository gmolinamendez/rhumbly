use super::{
    grouped::{run_text, write},
    rhumbly, tempdir,
};
use serde_json::Value;
use std::fmt::Write as _;

fn body_bytes(compact: &str) -> usize {
    compact
        .lines()
        .filter(|l| {
            !["-- ", "showing ", "the budget does not fit "]
                .iter()
                .any(|p| l.starts_with(p))
        })
        .map(|l| l.len() + 1)
        .sum()
}

fn indexed(files: &[(&str, &str)]) -> tempfile::TempDir {
    let repo = tempdir().expect("tempdir");
    for (rel, body) in files {
        write(repo.path(), rel, body);
    }
    rhumbly(repo.path(), &["index"]).assert().success();
    repo
}

fn mixed_php_repo() -> tempfile::TempDir {
    let order = concat!(
        "<?php\nclass OrderService {\n",
        "    public function flowReady() {}\n",
        "    public function receivers() {}\n",
        "    public function save(Audit $audit, $db) {\n",
        "        $this->flowReady();\n",
        "        $this->flowReady();\n",
        "        $this->flowReady();\n",
        "        $this->receivers(); $this->receivers();\n",
        "        $audit->write('ok');\n",
        "        $db->queryScalar('select 1');\n",
        "        $this->onlyOther();\n",
        "        isset($a); isset($b); isset($c);\n",
        "        trim($a); trim($b);\n",
        "        app();\n",
        "    }\n}\n",
    );
    indexed(&[
        (
            "src/pay/audit.php",
            "<?php\nclass Audit { public function write($m) {} }\nclass Extra { public function onlyOther() {} }\n",
        ),
        (
            "src/pay/alert.php",
            "<?php\nclass AlertEngine { public function queryScalar($s) {} }\n",
        ),
        ("src/pay/order.php", order),
    ])
}

#[test]
fn php_callees_groups_all_four_sections_and_preserves_order() {
    let repo = mixed_php_repo();
    let out = run_text(repo.path(), &["callees", "OrderService.save"]);
    let expected = "\
definition src/pay/order.php:5:21 OrderService.save
6 calls to 3 definitions in 2 files  inferred own_type
(same file)
  OrderService.flowReady:3 at 6, 7, 8
  OrderService.receivers:4 at 9, 9
src/pay/audit.php
  Audit.write:2 at 10  [inferred receiver_type]
name only, not links: 1 call to 1 name
  queryScalar at 11  candidates: AlertEngine.queryScalar src/pay/alert.php:2
no listed target, definitions of the name exist: 1 call to 1 name
  onlyOther at 12  1 ruled out by the receiver
no callable target found in the index (6 calls): isset x3, trim x2, app
";
    assert!(
        out.starts_with(expected) && out.contains("-- 14 results"),
        "{out}"
    );
}

#[test]
fn nine_candidates_and_all_candidates_and_no_links_heading() {
    let repo = tempdir().expect("tempdir");
    let mut defs = String::from("<?php\n");
    for i in 0..9 {
        writeln!(defs, "class Bag{i} {{ public function count() {{}} }}").expect("def");
    }
    write(repo.path(), "src/bags.php", &defs);
    write(
        repo.path(),
        "src/run.php",
        "<?php\nfunction run($x) {\n    $x->count();\n}\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let compact = run_text(repo.path(), &["callees", "run"]);
    assert!(!compact.contains("definitions in"), "{compact}");
    assert!(
        compact.contains("name only, not links: 1 call to 1 name\n  count at 3  9 candidates\n"),
        "{compact}"
    );
    let all = run_text(repo.path(), &["callees", "run", "--all-candidates"]);
    assert!(
        all.contains("  count at 3\n") && !all.contains("(+6 more)"),
        "{all}"
    );
    assert_eq!(all.matches("    candidate: Bag").count(), 9, "{all}");
}

#[test]
fn stale_definitions_report_changed_since_the_index() {
    let repo = indexed(&[
        ("src/lib.rs", "pub fn load() {}\n"),
        ("src/app.rs", "pub fn entry() { load(); }\n"),
    ]);
    write(
        repo.path(),
        "src/lib.rs",
        "pub fn load() { /* changed */ }\n",
    );
    let out = run_text(repo.path(), &["callees", "entry"]);
    let want = "no listed target, definitions of the name exist: 1 call to 1 name\n  load at 1  1 changed since the index\n";
    assert!(out.contains(want), "{out}");
}

#[test]
fn two_definitions_with_same_name_keep_their_calls_separate() {
    let repo = indexed(&[
        (
            "src/a.php",
            "<?php\nclass A {\n    public function run() { alpha(); }\n}\n",
        ),
        (
            "src/b.php",
            "<?php\nclass B {\n    public function run() { beta(); }\n}\n",
        ),
    ]);
    let out = run_text(repo.path(), &["callees", "run"]);
    let (da, al) = (
        out.find("definition src/a.php:3:21 A.run\n"),
        out.find("): alpha\n"),
    );
    let (db, be) = (
        out.find("definition src/b.php:3:21 B.run\n"),
        out.find("): beta\n"),
    );
    assert!(da < al && al < db && db < be, "{out}");
}

#[test]
fn one_call_with_two_links_and_budget_cut_never_lists_as_name_only() {
    let repo = indexed(&[
        (
            "src/t1.php",
            "<?php\nclass Dup { public function ping() {} }\n",
        ),
        (
            "src/t2.php",
            "<?php\nclass Dup { public function ping() {} }\n",
        ),
        (
            "src/use.php",
            "<?php\nfunction go(Dup $d) {\n    $d->ping();\n}\n",
        ),
    ]);

    let full = run_text(repo.path(), &["callees", "go"]);
    assert!(full.contains("1 call to 2 definitions in 2 files") && !full.contains("name only"));

    let cut = (60..=300)
        .step_by(5)
        .map(|b| run_text(repo.path(), &["callees", "go", "--budget", &b.to_string()]))
        .find(|t| t.contains("1 call to 1 definition in 1 file"))
        .expect("budget cutting one of two links");
    assert!(
        !cut.contains("name only, not links:") && cut.contains("  +1 more target"),
        "{cut}"
    );
    assert!(
        cut.starts_with("showing 1 of 1 calls, not all with every target"),
        "{cut}"
    );
}

#[test]
fn snippet_prints_every_section_and_leaves_json_and_jsonl_unchanged() {
    let repo = mixed_php_repo();
    let (p, q) = (repo.path(), "OrderService.save");
    let out = run_text(p, &["callees", q, "--snippet"]);
    for want in [
        "  OrderService.flowReady:3\n    6:16          $this->flowReady();\n",
        "  queryScalar  candidates: AlertEngine.queryScalar src/pay/alert.php:2\n    11:14          $db->queryScalar('select 1');\n",
        "  onlyOther  1 ruled out by the receiver\n    12:16          $this->onlyOther();\n",
        "  isset\n    13:9          isset($a); isset($b); isset($c);\n",
    ] {
        assert!(out.contains(want), "missing {want:?}:\n{out}");
    }
    for fmt in ["json", "jsonl"] {
        let plain = run_text(p, &["callees", q, "--format", fmt]);
        let snip = run_text(p, &["callees", q, "--format", fmt, "--snippet"]);
        assert_eq!(plain, snip, "{fmt} changed with --snippet");
        let full = run_text(p, &["callees", q, "--format", fmt, "--budget", "65536"]);
        let parsed: Value = serde_json::from_str(&full).expect("json");
        assert_eq!(parsed["schema"], "rhumbly.callees.v1");
        assert_eq!(parsed["results"].as_array().expect("results").len(), 14);
    }
}

#[test]
fn budgets_from_20_to_3000_bound_bytes_without_half_rows() {
    let repo = mixed_php_repo();
    for extra in [&[][..], &["--snippet"][..], &["--all-candidates"][..]] {
        let mut base = vec!["callees", "OrderService.save"];
        base.extend_from_slice(extra);
        let full = run_text(repo.path(), &base);
        for budget in (20..=3_000).step_by(60) {
            let b = budget.to_string();
            let mut args = base.clone();
            args.extend(["--budget", &b]);
            let out = run_text(repo.path(), &args);
            assert!(
                body_bytes(&out) <= budget,
                "{extra:?} budget={budget}:\n{out}"
            );
            if out != full {
                let first = out.lines().next().expect("first line");
                assert!(
                    first.starts_with("showing ") || first.starts_with("the budget does not fit ")
                );
            }
            for line in out.lines().filter(|l| l.starts_with("  ")) {
                assert!(
                    !line.trim().is_empty()
                        && !line.ends_with(" called at")
                        && !line.ends_with(" candidates:")
                );
            }
        }
    }
}

#[test]
fn fifty_mixed_calls_with_sixty_char_paths_fit_within_two_kb() {
    let mut src =
        String::from("<?php\nclass Checkout {\n    public function run(Workflow $wf, $db) {\n");
    src.push_str(&"        $wf->check();\n".repeat(3));
    src.push_str(&"        $wf->commit();\n".repeat(2));
    src.push_str(&"        $db->scalar('1');\n".repeat(5));
    let names = [
        "isset",
        "trim",
        "empty",
        "is_array",
        "count",
        "strlen",
        "strtolower",
        "implode",
    ];
    for i in 0..40 {
        writeln!(src, "        {}($a);", names[i % 8]).expect("unresolved");
    }
    src.push_str("    }\n}\n");
    let repo = indexed(&[
        (
            "src/domain/billing/services/payment_order_workflow_service.php",
            "<?php\nclass Workflow { public function check() {} public function commit() {} }\n",
        ),
        (
            "src/domain/billing/queries/payment_order_reporting_queries.php",
            "<?php\nclass Q1 { public function scalar($s) {} }\nclass Q2 { public function scalar($s) {} }\n",
        ),
        (
            "src/domain/billing/handlers/payment_order_checkout_handler.php",
            &src,
        ),
    ]);
    let out = run_text(repo.path(), &["callees", "Checkout.run"]);
    assert!(
        out.contains("-- 50 results") && out.len() <= 2_048,
        "len={}:\n{out}",
        out.len()
    );
}
