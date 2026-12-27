use super::*;

#[test]
fn callers_at_depth_two_reports_no_truncation_when_nothing_was_omitted() {
    let repo = indexed_repo();

    let result = report(
        repo.path(),
        &["callers", "alpha", "--depth", "2", "--format", "json"],
    );

    assert_eq!(result["truncation"]["truncated"], false);
    assert_eq!(result["truncation"]["omitted_results"], 0);
}

#[test]
fn call_links_never_cross_languages() {
    let repo = tempdir().expect("create workspace");
    fs::write(
        repo.path().join("caller.rs"),
        "fn run() { ping(); }\nfn ping() {}\n",
    )
    .expect("write Rust fixture");
    fs::write(
        repo.path().join("caller.php"),
        "<?php\nfunction ping() {}\nfunction go() { ping(); }\n",
    )
    .expect("write PHP fixture");
    rhumbly(repo.path(), &["index"]).assert().success();

    let callers = report(
        repo.path(),
        &[
            "callers",
            "ping",
            "--lang",
            "rust",
            "--format",
            "json",
            "--all-candidates",
        ],
    );
    let paths: Vec<_> = hits(&callers)
        .iter()
        .flat_map(|group| group["links"].as_array().expect("links"))
        .map(|link| link["site"]["path"].as_str().expect("path"))
        .collect();
    assert_eq!(paths, ["caller.rs"]);

    let both = report(
        repo.path(),
        &["callers", "ping", "--format", "json", "--all-candidates"],
    );
    for group in hits(&both) {
        for link in group["links"].as_array().expect("links") {
            assert_eq!(link["site"]["language"], link["target"]["language"]);
            assert_eq!(link["ambiguity"]["count"], 1);
        }
    }

    let callees = report(
        repo.path(),
        &[
            "callees",
            "run",
            "--lang",
            "rust",
            "--format",
            "json",
            "--all-candidates",
        ],
    );
    let call = &hits(&callees)[0];
    assert_eq!(call["targets"].as_array().expect("targets").len(), 1);
    assert_eq!(call["targets"][0]["definition"]["path"], "caller.rs");
    assert_eq!(call["total"]["count"], 1);
}

#[test]
fn read_commands_accept_a_bounded_timeout_only() {
    let repo = indexed_repo();

    for command in [
        &["search", "alpha"][..],
        &["symbol", "alpha"],
        &["refs", "alpha"],
        &["callers", "alpha"],
        &["callees", "alpha"],
    ] {
        for rejected in ["0", "301", "ten"] {
            let mut arguments = command.to_vec();
            arguments.extend(["--timeout", rejected]);
            rhumbly(repo.path(), &arguments)
                .assert()
                .code(2)
                .stderr(predicate::str::contains(
                    "expected an integer from 1 to 300",
                ));
        }
        let mut arguments = command.to_vec();
        arguments.extend(["--timeout", "300"]);
        rhumbly(repo.path(), &arguments).assert().success();
    }
}

#[test]
fn partial_extraction_is_visible_in_the_compact_footer_of_structural_commands() {
    let repo = tempdir().expect("create workspace");
    fs::write(repo.path().join("a.rs"), "fn alpha() {}\nfn broken( {\n").expect("write source");
    rhumbly(repo.path(), &["index"]).assert().success();

    for command in ["symbol", "refs", "callers"] {
        rhumbly(repo.path(), &[command, "alpha"])
            .assert()
            .success()
            .stdout(predicate::str::contains(
                "not fully parsed: rust 1 of 1 files partly (a.rs)",
            ));
    }
}

#[test]
fn index_report_counts_calls_without_a_spelled_callee_name() {
    let repo = tempdir().expect("create workspace");
    fs::write(
        repo.path().join("a.rs"),
        "fn run(f: fn(u8), table: [fn(); 1]) { (f)(1); table[0](); named(); }\n",
    )
    .expect("write source");

    let result = rhumbly(repo.path(), &["index", "--format", "json"])
        .assert()
        .success();
    let report: Value = serde_json::from_slice(&result.get_output().stdout).expect("parse index");
    assert_eq!(report["unsupported_calls"], 2);
    assert_eq!(report["new_references"], 1);
}

#[test]
fn callers_follows_ten_calls_when_requested() {
    let repo = tempdir().expect("create workspace");
    let mut source = String::new();
    for index in 0..10 {
        use std::fmt::Write;
        writeln!(source, "fn node{index}() {{ node{}(); }}", index + 1).expect("write call");
    }
    source.push_str("fn node10() {}");
    fs::write(repo.path().join("lib.rs"), source).expect("write fixture");
    rhumbly(repo.path(), &["index"]).assert().success();

    let result = report(
        repo.path(),
        // Ten full results exceed the default byte budget; raise it so depth is what is tested.
        &[
            "callers",
            "node10",
            "--depth",
            "10",
            "--budget",
            "65536",
            "--format",
            "json",
            "--all-candidates",
        ],
    );
    let first = hits(&result)
        .iter()
        .find(|hit| hit["caller"]["qualified_name"] == "node0")
        .expect("caller at depth ten");
    assert_eq!(first["links"][0]["depth"], 10);
    rhumbly(repo.path(), &["callers", "node10", "--depth", "11"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--depth"));
}
