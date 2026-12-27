use proptest::{prelude::*, test_runner::RngSeed};
use rhumbly_context::count_code_tokens;

use super::*;

#[test]
fn explicit_bytes_matches_the_default_for_both_commands() {
    let repo = indexed_repo();
    let task = "Repository.Refresh";
    let report = json(repo.path(), &["context", task]);
    let handle = report["items"][0]["handle"].as_str().expect("handle");

    for command in [["context", task], ["expand", handle]] {
        for format in ["compact", "json", "jsonl"] {
            let args = ["--format", format, command[0], command[1]];
            let explicit = [args.as_slice(), &["--tokenizer", "bytes"]].concat();
            assert_eq!(stdout(repo.path(), &args), stdout(repo.path(), &explicit));
        }
    }
}

#[test]
fn unknown_tokenizer_names_are_rejected_for_both_commands() {
    let repo = indexed_repo();
    for command in [["context", "Repository.Refresh"], ["expand", "invalid"]] {
        rhumbly(
            repo.path(),
            &[command[0], command[1], "--tokenizer", "unrecognized"],
        )
        .assert()
        .failure()
        .stdout("")
        .stderr(predicate::str::contains("unrecognized"));
    }
}

#[test]
fn exact_expansion_rejects_malformed_and_invalidated_handles() {
    let repo = indexed_repo();
    let report = json(repo.path(), &["context", "Repository.Refresh"]);
    let handle = report["items"][0]["handle"].as_str().expect("handle");

    rhumbly(
        repo.path(),
        &[
            "expand",
            "ah1.not-a-handle",
            "--tokenizer",
            "rhumbly-code-v1",
        ],
    )
    .assert()
    .failure()
    .stdout("")
    .stderr(predicate::str::contains("malformed expansion handle"));

    fs::write(repo.path().join("src/New.cs"), "class New {}\n").expect("write");
    rhumbly(repo.path(), &["index"]).assert().success();
    rhumbly(
        repo.path(),
        &["expand", handle, "--tokenizer", "rhumbly-code-v1"],
    )
    .assert()
    .failure()
    .stdout("")
    .stderr(predicate::str::contains(
        "handle invalidated: generation changed",
    ));
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 20,
        rng_seed: RngSeed::Fixed(0x51ce_0008),
        ..ProptestConfig::default()
    })]

    #[test]
    fn exact_budget_bounds_complete_stdout_for_both_commands(
        budget in prop_oneof![Just(1_usize), Just(6_000_usize), 2..2_000_usize],
        repeats in 1..20_usize,
    ) {
        let repo = indexed_repo();
        let name = "tokenizer_probe";
        let literal = r#"é́🙂 \" "#.repeat(repeats);
        fs::write(
            repo.path().join("src/probe.rs"),
            format!("pub fn {name}() -> &'static str {{ r#\"{literal}\"# }}\n"),
        )
        .expect("write probe");
        rhumbly(repo.path(), &["index"]).assert().success();
        let report = json(repo.path(), &["context", name]);
        let handle = report["items"][0]["handle"].as_str().expect("handle");
        let budget_arg = budget.to_string();

        for [command, subject] in [["context", name], ["expand", handle]] {
            for format in ["compact", "json", "jsonl"] {
                let output = rhumbly(
                    repo.path(),
                    &[
                        "--format", format, command, subject,
                        "--tokenizer", "rhumbly-code-v1", "--budget", &budget_arg,
                    ],
                )
                .output()
                .expect("run Rhumbly");

                if output.status.success() {
                    prop_assert!(budget > 1, "{command}/{format} fit an impossible budget");
                    prop_assert!(!output.stdout.is_empty(), "{command}/{format} produced no result");
                    let used = count_code_tokens(&output.stdout);
                    prop_assert!(used <= budget, "{command}/{format}: {used} > {budget}");
                    if format == "compact" {
                        let text = std::str::from_utf8(&output.stdout).expect("compact output");
                        let footer = text.lines().last().expect("usage footer");
                        let bytes = output.stdout.len();
                        let usage = format!(
                            "-- usage tokenizer=rhumbly-code-v1 tokens_used={used} token_budget={budget} exact_token_guarantee=true bytes_used={bytes}"
                        );
                        prop_assert_eq!(footer, usage);
                    } else {
                        let payload: Value = serde_json::from_slice(&output.stdout).expect("report");
                        let usage = &payload["usage"];
                        prop_assert_eq!(&usage["tokenizer"], "rhumbly-code-v1");
                        prop_assert_eq!(&usage["tokens_used"], used);
                        prop_assert_eq!(&usage["token_budget"], budget);
                        prop_assert_eq!(&usage["exact_token_guarantee"], true);
                        prop_assert_eq!(&usage["bytes_used"], output.stdout.len());
                    }
                } else {
                    prop_assert!(budget < 6_000, "{command}/{format} failed a generous budget");
                    prop_assert!(output.stdout.is_empty());
                    let diagnostic = String::from_utf8_lossy(&output.stderr);
                    prop_assert!(diagnostic.contains("token budget"), "{diagnostic}");
                }
            }
        }
    }
}

#[test]
fn expansion_shortens_text_when_the_full_result_exceeds_the_token_budget() {
    let repo = indexed_repo();
    let source = format!(
        "pub fn token_boundary() {{\n    // {}\n}}\n",
        "é + ".repeat(90)
    );
    fs::write(repo.path().join("src/boundary.rs"), source).expect("write fixture");
    rhumbly(repo.path(), &["index"]).assert().success();
    let report = json(
        repo.path(),
        &[
            "context",
            "token_boundary",
            "--tokenizer",
            "rhumbly-code-v1",
        ],
    );
    let handle = report["items"][0]["handle"].as_str().expect("handle");
    let args = ["expand", handle, "--tokenizer", "rhumbly-code-v1"];
    let full = json(repo.path(), &args);
    let full_tokens = full["usage"]["tokens_used"].as_u64().expect("tokens");
    let budget = (full_tokens - 30).to_string();
    let limited = json(
        repo.path(),
        &[args.as_slice(), &["--budget", &budget]].concat(),
    );

    let original = full["text"].as_str().expect("original");
    let prefix = limited["text"].as_str().expect("prefix");
    assert!(limited["truncated"].as_bool().expect("truncated"));
    assert!(!prefix.is_empty() && original.starts_with(prefix) && prefix.len() < original.len());
    let start = limited["byte_range"]["start"].as_u64().expect("start");
    let end = limited["byte_range"]["end"].as_u64().expect("end");
    assert_eq!(end - start, prefix.len() as u64);
    assert_eq!(limited["handle_range"], full["handle_range"]);
}
