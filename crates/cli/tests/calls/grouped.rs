use super::{rhumbly, tempdir};
use std::{fs, path::Path};

pub(super) fn write(repo: &Path, rel: &str, text: &str) {
    let path = repo.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, text).expect("write fixture");
}

pub(super) fn run_text(repo: &Path, args: &[&str]) -> String {
    let out = rhumbly(repo, args).assert().success();
    String::from_utf8(out.get_output().stdout.clone()).expect("utf-8 stdout")
}

pub(super) fn body_bytes(compact: &str) -> usize {
    let lines: Vec<&str> = compact
        .lines()
        .filter(|line| !line.starts_with("-- ") && !line.starts_with("showing "))
        .collect();
    lines.iter().map(|line| line.len() + 1).sum()
}

pub(super) fn php_repo() -> tempfile::TempDir {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "src/Stock.php",
        "<?php\nclass Stock {\n    public function post() {}\n    public function sync() {\n        $this->post();\n    }\n}\nclass OtherStock {\n    public function post() {}\n}\n",
    );
    write(
        repo.path(),
        "src/Sale.php",
        "<?php\nclass SaleController {\n    public function store(Stock $stock) {\n        $stock->post();\n        $stock->post();\n        $stock->post();\n    }\n    public function sameLine(Stock $stock) {\n        $stock->post(); $stock->post();\n    }\n}\n$top = new Stock();\n$top->post();\n",
    );
    write(
        repo.path(),
        "src/Other.php",
        "<?php\nclass Other {\n    public function go($unknown) {\n        $unknown->post();\n        $unknown->post();\n    }\n}\n",
    );
    write(
        repo.path(),
        "tests/SaleTest.php",
        "<?php\nclass SaleTest {\n    public function testPosts(Stock $stock) {\n        $stock->post();\n        $stock->post();\n    }\n}\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();
    repo
}

#[test]
fn three_calls_in_one_function_produce_one_row_with_three_lines() {
    let repo = php_repo();
    let out = run_text(repo.path(), &["callers", "Stock.post"]);
    assert!(
        out.contains("src/Sale.php\n  SaleController.store: 4, 5, 6\n"),
        "expected grouped row with three lines:\n{out}"
    );
}

#[test]
fn two_calls_on_same_line_list_that_line_twice() {
    let repo = php_repo();
    let out = run_text(repo.path(), &["callers", "Stock.post"]);
    assert!(
        out.contains("  SaleController.sameLine: 9, 9\n"),
        "expected same line listed twice:\n{out}"
    );
}

#[test]
fn production_files_precede_tests_section_with_counts() {
    let repo = php_repo();
    let out = run_text(repo.path(), &["callers", "Stock.post"]);
    let prod = out.find("src/Sale.php\n").expect("prod file");
    let tests_heading = out
        .find("tests: 2 calls in 1 file\n")
        .expect("tests heading with counts");
    let test_file = out.find("tests/SaleTest.php\n").expect("test file");
    assert!(prod < tests_heading && tests_heading < test_file, "{out}");
    assert!(
        out.contains("8 calls in 3 files  inferred receiver_type\n"),
        "expected links heading with dominant evidence:\n{out}"
    );
}

#[test]
fn only_test_callers_print_only_tests_section() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "src/stock.rs",
        "pub struct Stock;\nimpl Stock { pub fn post(&self) {} }\n",
    );
    write(
        repo.path(),
        "tests/sale_test.rs",
        "fn posts_twice(stock: &Stock) {\n    stock.post();\n    stock.post();\n}\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let out = run_text(repo.path(), &["callers", "Stock.post"]);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("definition "), "{out}");
    assert_eq!(
        lines[1], "tests: 2 calls in 1 file  inferred receiver_type",
        "{out}"
    );
    assert_eq!(lines[2], "tests/sale_test.rs", "{out}");
    assert_eq!(lines[3], "  posts_twice: 2, 3", "{out}");
}

#[test]
fn mixed_evidence_puts_common_in_heading_and_marks_minority() {
    let repo = php_repo();
    let out = run_text(repo.path(), &["callers", "Stock.post"]);
    assert!(out.contains("inferred receiver_type\n"), "{out}");
    assert!(
        out.contains("  Stock.sync: 5  [inferred own_type]\n"),
        "expected minority evidence bracketed:\n{out}"
    );
    assert!(
        !out.contains("SaleController.store: 4, 5, 6  ["),
        "dominant evidence should not be bracketed:\n{out}"
    );
}

#[test]
fn links_precede_name_matches_and_no_site_appears_in_both() {
    let repo = php_repo();
    let out = run_text(repo.path(), &["callers", "Stock.post"]);
    let links_at = out.find("inferred receiver_type\n").expect("links heading");
    let nm_at = out
        .find("name only, not links: 3 calls in 2 files, 2 definitions share the name\n")
        .expect("name-only heading");
    assert!(links_at < nm_at, "{out}");
    let nm_section = &out[nm_at..];
    assert!(
        nm_section.contains("src/Other.php\n  Other.go: 4, 5\n"),
        "{out}"
    );
    assert!(
        !nm_section.contains("SaleController.store"),
        "linked site must not repeat in name-only section:\n{out}"
    );
    let links_section = &out[..nm_at];
    assert!(
        !links_section.contains("Other.go"),
        "name match must never appear in or above links:\n{out}"
    );
}

#[test]
fn only_name_matches_print_no_links_heading() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "src/stock.php",
        "<?php\nclass Stock { public function post() {} }\nclass Other { public function post() {} }\n",
    );
    write(
        repo.path(),
        "src/use.php",
        "<?php\nfunction go($x) {\n    $x->post();\n}\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let out = run_text(repo.path(), &["callers", "Stock.post"]);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("definition "), "{out}");
    assert_eq!(
        lines[1], "name only, not links: 1 call in 1 file, 2 definitions share the name",
        "{out}"
    );
    assert_eq!(lines[2], "src/use.php", "{out}");
    assert_eq!(lines[3], "  go: 3", "{out}");
}

#[test]
fn top_level_calls_print_as_top_level() {
    let repo = php_repo();
    let callers = run_text(repo.path(), &["callers", "Stock.post"]);
    assert!(callers.contains("  (top level): 13\n"), "{callers}");

    let refs = run_text(repo.path(), &["refs", "post"]);
    assert!(refs.contains("  (top level): 13\n"), "{refs}");
    assert!(refs.contains("calls in 4 files  explicit\n"), "{refs}");
}

#[test]
fn two_definitions_with_one_name_show_targets_on_rows() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "src/a.rs",
        "pub struct StockA;\nimpl StockA { pub fn post(&self) {} }\n",
    );
    write(
        repo.path(),
        "src/b.rs",
        "pub struct StockB;\nimpl StockB { pub fn post(&self) {} }\n",
    );
    write(
        repo.path(),
        "src/use.rs",
        "fn use_a(a: &StockA) { a.post(); }\nfn use_b(b: &StockB) { b.post(); }\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let out = run_text(repo.path(), &["callers", "post"]);
    assert!(
        out.contains("  use_a: 1 -> StockA.post src/a.rs:2\n"),
        "{out}"
    );
    assert!(
        out.contains("  use_b: 2 -> StockB.post src/b.rs:2\n"),
        "{out}"
    );
}

#[test]
fn depth_two_shows_target_and_depth_on_each_row() {
    let repo = tempdir().expect("tempdir");
    write(
        repo.path(),
        "src/lib.rs",
        "fn leaf() {}\nfn mid() { leaf(); }\nfn top() { mid(); }\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let out = run_text(repo.path(), &["callers", "leaf", "--depth", "2"]);
    assert!(
        out.contains("  mid: 2 -> leaf src/lib.rs:1 depth 1\n"),
        "{out}"
    );
    assert!(
        out.contains("  top: 3 -> mid src/lib.rs:2 depth 2\n"),
        "{out}"
    );
}

#[test]
fn no_result_preserves_notice_and_footer() {
    let repo = tempdir().expect("tempdir");
    write(repo.path(), "src/lib.rs", "fn lonely() {}\n");
    rhumbly(repo.path(), &["index"]).assert().success();

    let unknown_refs = run_text(repo.path(), &["refs", "Missing"]);
    assert!(
        unknown_refs.starts_with("no indexed definition is named `Missing`\n"),
        "{unknown_refs}"
    );
    assert!(
        unknown_refs.contains("-- 0 results  generation 1  fresh"),
        "{unknown_refs}"
    );

    let lonely_callers = run_text(repo.path(), &["callers", "lonely"]);
    assert_eq!(
        lonely_callers,
        "definition src/lib.rs:1:4 lonely\n-- 0 results  generation 1  fresh\n"
    );
    assert_eq!(
        run_text(repo.path(), &["refs", "lonely"]),
        "-- 0 results  generation 1  fresh\n"
    );

    write(repo.path(), "src/broken.rs", "fn torn( {\n");
    rhumbly(repo.path(), &["index"]).assert().success();
    let unknown_callers = run_text(repo.path(), &["callers", "Missing"]);
    assert!(
        unknown_callers
            .starts_with("no indexed definition is named `Missing` that can be called\n"),
        "{unknown_callers}"
    );
    assert!(
        unknown_callers.contains("-- 0 results  generation 2  partial"),
        "{unknown_callers}"
    );
}
