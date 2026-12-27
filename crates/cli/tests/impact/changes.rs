use super::*;

#[test]
fn explicit_commitish_compares_the_worktree_to_an_earlier_commit() {
    let repo = repo(&[("change.rs", BEFORE)]);
    let first_revision = git(repo.path(), &["rev-parse", "HEAD"]);
    write(repo.path(), "change.rs", "fn change() -> i32 { 2 }\n");
    git(repo.path(), &["commit", "-qam", "second"]);
    assert!(entries(&report(repo.path(), &[]), "changed_files").is_empty());

    let impact = report(repo.path(), &["--base", "HEAD~1"]);
    assert_eq!(
        impact["base_revision"].as_str(),
        Some(first_revision.trim())
    );
    let symbols = entries(&impact, "changed_symbols");
    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0]["name"], "change");
    assert_eq!(symbols[0]["kind"], "modified");
}

#[test]
fn deleting_only_a_body_line_marks_the_containing_function_modified() {
    let repo = repo(&[(
        "source.rs",
        "fn keep() {\n    // café\n    removed();\n    retained();\n}\nfn unchanged() {}\n",
    )]);
    let current = "fn keep() {\n    // café\n    retained();\n}\nfn unchanged() {}\n";
    write(repo.path(), "source.rs", current);
    let impact = report(repo.path(), &[]);

    let symbols = entries(&impact, "changed_symbols");
    assert_eq!(symbols.len(), 1);
    assert_eq!(symbols[0]["name"], "keep");
    assert_eq!(symbols[0]["kind"], "modified");

    let files = entries(&impact, "changed_files");
    let hunks = entries(&files[0], "hunks");
    assert_eq!(hunks.len(), 1);
    let retained_line = current.find("    retained").expect("retained line");
    assert_eq!(hunks[0]["after"]["start"], retained_line);
    assert_eq!(hunks[0]["after"]["end"], retained_line);
}

#[test]
fn text_hunks_include_crlf_and_end_at_eof_without_a_final_newline() {
    let before = "fn café() {\r\n    first();\r\n    last();\r\n}";
    let after = "fn café() {\r\n    second();\r\n    last();\r\n} ";
    let repo = repo(&[("change.rs", before)]);
    write(repo.path(), "change.rs", after);

    let impact = report(repo.path(), &[]);
    let files = entries(&impact, "changed_files");
    assert_eq!(files.len(), 1);
    let hunks = entries(&files[0], "hunks");
    assert_eq!(hunks.len(), 2);
    for (side, source, changed_line) in [
        ("before", before, "    first();\r\n"),
        ("after", after, "    second();\r\n"),
    ] {
        let start = source.find(changed_line).expect("changed line");
        assert_eq!(hunks[0][side]["start"], start);
        assert_eq!(hunks[0][side]["end"], start + changed_line.len());
        assert_eq!(
            hunks[1][side]["start"],
            source.rfind('}').expect("closing brace")
        );
        assert_eq!(hunks[1][side]["end"], source.len());
    }
}

#[test]
fn a_php_call_on_a_class_chosen_at_run_time_is_an_uncertainty_not_a_dependent() {
    let repo = repo(&[
        (
            "post.php",
            "<?php\nclass Post { public static function find() { return 1; } }\n",
        ),
        (
            "load.php",
            "<?php\nfunction load($class) { return $class::find(); }\n",
        ),
    ]);
    rhumbly(repo.path(), &["index"]).assert().success();
    write(
        repo.path(),
        "post.php",
        "<?php\nclass Post { public static function find() { return 2; } }\n",
    );
    rhumbly(repo.path(), &["index"]).assert().success();

    let impact = report(repo.path(), &[]);

    assert!(entries(&impact, "dependents").is_empty());
    assert!(has_reason(&impact, "unknown_receiver_calls"));
    assert_eq!(
        impact["test_recommendation"]["scope"],
        "full_suite_recommended"
    );
}
