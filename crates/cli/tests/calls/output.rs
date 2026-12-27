use super::*;

#[test]
fn all_call_schemas_keep_serialized_results_and_roots_in_budget() {
    let repo = indexed_repo();
    for (command, expected, roots_key) in [
        ("refs", 2, None),
        ("callers", 2, Some("targets")),
        ("callees", 1, Some("definitions")),
    ] {
        for format in ["json", "jsonl"] {
            for budget in [64, 800, 16_384] {
                let report = call_report(repo.path(), command, format, budget);
                assert_budget(&report, budget, roots_key, format == "json");
                if budget == 64 {
                    assert_eq!(report["truncation"]["reason"], "budget");
                    assert!(hits(&report).is_empty());
                }
                if budget == 16_384 {
                    assert_ne!(report["truncation"]["reason"], "budget");
                    assert_eq!(hits(&report).len(), expected);
                }
            }
        }
    }
}

fn call_report(repo: &Path, command: &str, format: &str, budget: usize) -> Value {
    let result = rhumbly(
        repo,
        &[
            command,
            "alpha",
            "--format",
            format,
            "--budget",
            &budget.to_string(),
        ],
    )
    .assert()
    .success();
    let stdout = &result.get_output().stdout;
    if format == "jsonl" {
        assert_eq!(stdout.iter().filter(|&&byte| byte == b'\n').count(), 1);
    }
    let report: Value = serde_json::from_slice(stdout).expect("parse call report");
    assert_eq!(report["schema"], format!("rhumbly.{command}.v1"));
    report
}

fn assert_budget(report: &Value, budget: usize, roots_key: Option<&str>, pretty: bool) {
    let results_bytes = serialized_array_bytes(&report["results"], pretty);
    let roots_bytes = roots_key.map_or(0, |key| serialized_array_bytes(&report[key], pretty));
    assert_eq!(report["budget"]["limit"], budget);
    assert!(report["budget"]["used"].as_u64().expect("used") <= budget as u64);
    assert!(results_bytes + roots_bytes <= budget);
}

fn serialized_array_bytes(value: &Value, pretty: bool) -> usize {
    let array = value.as_array().expect("result or root array");
    if pretty {
        let standalone = serde_json::to_vec_pretty(array).expect("serialize pretty array");
        // Each array is nested once in the envelope and gains two spaces on each new line.
        standalone.len() + 2 * standalone.iter().filter(|&&byte| byte == b'\n').count()
    } else {
        serde_json::to_vec(array)
            .expect("serialize compact array")
            .len()
    }
}

#[test]
fn call_output_never_claims_verified_static_resolution() {
    let repo = indexed_repo();
    for command in ["refs", "callers", "callees"] {
        for format in ["compact", "json", "jsonl"] {
            rhumbly(repo.path(), &[command, "alpha", "--format", format])
                .assert()
                .success()
                .stdout(predicate::str::contains("verified_static").not());
        }
    }
}

#[test]
fn callers_default_budget_keeps_more_links_than_the_previous_cap() {
    let repo = tempdir().expect("create workspace");
    let mut lines = vec!["fn alpha() {}".to_owned()];
    lines.extend((0..8).map(|index| format!("fn caller_{index}() {{ alpha(); }}")));
    fs::write(repo.path().join("callers.rs"), lines.join("\n")).expect("write callers");
    rhumbly(repo.path(), &["index"]).assert().success();

    let default = report(repo.path(), &["callers", "alpha", "--format", "json"]);
    let capped = call_report(repo.path(), "callers", "json", 16_384);
    assert_budget(&default, 32_768, Some("targets"), true);
    assert_budget(&capped, 16_384, Some("targets"), true);
    assert_eq!(hits(&default).len(), 8);
    assert!(hits(&capped).len() < hits(&default).len());
    assert_eq!(capped["truncation"]["reason"], "budget");
}
