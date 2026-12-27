//! The lines that a rename preview lists because no edit touches them.

use super::{rename, rename_text, repository};
use crate::typescript_server::SOURCE;
use serde_json::{Value, json};

const SECTION: &str = "not edited, same name (check each):";

fn possible_uses(report: &Value) -> &[Value] {
    report["completeness"]["possible_uses"]
        .as_array()
        .expect("possible uses")
}

fn lines_in<'a>(report: &'a Value, path: &str) -> Vec<&'a Value> {
    possible_uses(report)
        .iter()
        .filter(|used| used["path"] == path)
        .map(|used| &used["line"])
        .collect()
}

pub fn a_file_without_edits_lists_each_use() {
    let other = "// é\n  parsePage(parsePage);  \n";
    let repo = repository(&[("tsconfig.json", "{}"), ("a.ts", SOURCE), ("b.ts", other)]);
    let report = rename(repo.path(), "a.ts", "loads");
    let uses = possible_uses(&report);
    assert_eq!(uses.len(), 2, "{report}");
    assert_eq!(report["completeness"]["possible_uses_total"], 2);
    for used in uses {
        assert_eq!(used["path"], "b.ts");
        assert_eq!(used["line"], 2);
        assert_eq!(used["extractor"], "rhumbly.rename.names/1");
        assert_eq!(used["certainty"], "candidate");
        assert_eq!(
            used["file_hash"],
            blake3::hash(other.as_bytes()).to_hex().as_str()
        );
        assert!(used.get("text").is_none(), "{report}");
        let end = |name: &str| {
            let offset = used["byte_range"][name].as_u64().expect("offset");
            usize::try_from(offset).expect("offset")
        };
        assert_eq!(&other[end("start")..end("end")], "parsePage");
    }
    assert!(report["completeness"].get("edited_lines").is_none());
    let text = rename_text(repo.path(), "a.ts", "loads");
    let listed = format!("\n  {SECTION}\n  b.ts\n    2  parsePage(parsePage);");
    assert!(text.trim_end().ends_with(&listed), "{text}");
}

pub fn an_unedited_use_in_an_edited_file_is_listed() {
    let repo = repository(&[("a.ts", SOURCE)]);
    let report = rename(repo.path(), "a.ts", "silent");
    assert_eq!(lines_in(&report, "a.ts"), [2, 3], "{report}");
    assert_eq!(report["completeness"]["other_files"], 0);
    assert_eq!(
        report["completeness"]["reasons"],
        json!(["project_load_unconfirmed", "name_in_edited_files"])
    );
    let text = rename_text(repo.path(), "a.ts", "silent");
    let first = text.lines().next().expect("first line");
    assert!(
        first.contains("2 lines in edited files keep the name"),
        "{text}"
    );
}

pub fn a_php_variable_is_not_a_use_of_a_method() {
    let other = "<?php\n$parsePage = 1;\n$page->parsePage();\n$call = 'parsePage';\nparsepage();\n";
    let repo = repository(&[
        ("a.php", SOURCE),
        ("b.php", other),
        ("c.php", "<?php\necho $parsePage;\n"),
    ]);
    let report = rename(repo.path(), "a.php", "silent");
    assert_eq!(lines_in(&report, "b.php"), [3, 4, 5], "{report}");
    assert_eq!(report["completeness"]["examples"], json!(["b.php"]));
}

pub fn a_long_list_is_cut_and_counted() {
    let other = "parsePage();\n".repeat(103);
    let repo = repository(&[("tsconfig.json", "{}"), ("a.ts", SOURCE), ("b.ts", &other)]);
    let report = rename(repo.path(), "a.ts", "loads");
    assert_eq!(possible_uses(&report).len(), 100, "{report}");
    assert_eq!(report["completeness"]["possible_uses_total"], 103);
    let text = rename_text(repo.path(), "a.ts", "loads");
    assert!(text.trim_end().ends_with("\n    ... 3 more"), "{text}");
}
