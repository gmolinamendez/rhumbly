#[path = "trust_cases/php.rs"]
mod php;
#[path = "trust_cases/rename_cases.rs"]
mod rename_cases;

pub(super) use php::serve_preset;

use super::{LIVE_OVERRIDE_FLAGS, mcp, rhumbly, server};
use assert_cmd::Command;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

pub(super) const CASES: &[&str] = &[
    "false_clean",
    "workspace",
    "rejected",
    "conflict",
    "lines",
    "use_site",
    "many_lines",
    "fallback",
    "runtime",
];

pub(super) fn run(case: &str) {
    match case {
        "false_clean" => false_clean(),
        "workspace" => workspace_loading(),
        "rejected" => rejected_rename(),
        "conflict" => conflict(),
        "lines" => lines(),
        "use_site" => rename_cases::use_site(),
        "many_lines" => rename_cases::many_lines(),
        #[cfg(unix)]
        "fallback" => php::fallback(),
        #[cfg(not(unix))]
        "fallback" => {}
        "runtime" => runtime(),
        _ => unreachable!("unknown trust case {case}"),
    }
}

fn mock<'a>(command: &'a mut Command, mode: &str) -> &'a mut Command {
    command.args([
        "--server",
        &server(),
        "--server-arg=--rhumbly-mock-lsp",
        "--server-arg",
        mode,
    ])
}

fn document(repo: &Path, format: &str, mode: &str) -> Command {
    let mut command = rhumbly(repo);
    mock(
        command.args([
            "--format",
            format,
            "diagnostics",
            "--path",
            "A.cs",
            "--trust-lsp",
        ]),
        mode,
    );
    command
}

fn false_clean() {
    let workspace = tempdir().expect("workspace");
    let repo = workspace.path();
    fs::write(repo.join("A.cs"), "class A { int F() => missing; }").expect("source");
    let result = document(repo, "json", "trust_unloaded").assert().failure();
    let report = parse(result.get_output());
    assert_eq!(report["reason"], "project_not_loaded", "{report}");
    assert!(report["source"].is_null(), "{report}");
    document(repo, "compact", "trust_unloaded")
        .assert()
        .failure()
        .stdout(predicates::str::contains("did not load the project"));
    let warm = mcp(
        repo,
        LIVE_OVERRIDE_FLAGS,
        "diagnostics",
        json!({
            "path":"A.cs","trust_lsp":true,"server":server(),
            "server_args":["--rhumbly-mock-lsp","trust_unloaded"]
        }),
    );
    assert_eq!(warm["result"]["isError"], true, "{warm}");
    assert!(warm.to_string().contains("project_not_loaded"), "{warm}");
    // Unreliable errors must not turn into a clean result when a filter removes them.
    let mut filtered = document(repo, "compact", "trust_unloaded_errors");
    filtered.args(["--severity", "warning"]).assert().failure();
    fs::write(repo.join("A.cs"), "class A { int F() => 1; }").expect("clean source");
    document(repo, "compact", "trust_loaded")
        .assert()
        .success()
        .stdout("0 diagnostics\n");
}

fn workspace_loading() {
    let workspace = tempdir().expect("workspace");
    fs::write(workspace.path().join("A.cs"), "class A {}").expect("source");
    mock(
        rhumbly(workspace.path()).args([
            "diagnostics",
            "--workspace",
            "--language",
            "csharp",
            "--trust-lsp",
        ]),
        "trust_unloaded",
    )
    .assert()
    .success()
    .stdout(predicates::str::contains(
        "project loading was not confirmed",
    ));
    mock(
        rhumbly(workspace.path()).args([
            "diagnostics",
            "--workspace",
            "--language",
            "csharp",
            "--budget",
            "4096",
            "--trust-lsp",
        ]),
        "trust_unloaded",
    )
    .assert()
    .failure()
    .stdout(predicates::str::contains("project_not_loaded"));
}

fn rejected_rename() {
    let workspace = tempdir().expect("workspace");
    let repo = workspace.path();
    fs::write(repo.join("A.cs"), "class A {}").expect("source");
    let mut unloaded = rename(repo, "json", "A.cs", 6);
    let result = mock(&mut unloaded, "trust_unloaded").assert().failure();
    assert_eq!(parse(result.get_output())["reason"], "project_not_loaded");
    mock(&mut rename(repo, "compact", "A.cs", 6), "trust_loaded")
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "rename rejected: no rename is available at this position",
        ));
}

fn conflict() {
    let workspace = tempdir().expect("workspace");
    let repo = workspace.path();
    let source = "<?php\nclass FeedbackAvisos {\n  function avisar() {}\n";
    let offset = source.find("avisar").expect("definition");
    for (tail, taken) in [
        ("  function NOTIFICAR() {}\n}\n", true),
        ("}\nclass Other { function NOTIFICAR() {} }\n", false),
    ] {
        fs::write(repo.join("A.php"), format!("{source}{tail}")).expect("source");
        let mut command = rename(repo, "json", "A.php", offset);
        let result = mock(&mut command, "trust_phpactor").assert().success();
        let report = parse(result.get_output());
        let reasons = report["completeness"]["reasons"]
            .as_array()
            .expect("reasons");
        assert_eq!(
            reasons.contains(&json!("new_name_taken")),
            taken,
            "{report}"
        );
        assert_eq!(report["completeness"]["status"] == "no_gaps_found", !taken);
        assert_eq!(
            report["preview"]["edits"].as_array().expect("edits").len(),
            1
        );
        if taken {
            mock(
                &mut rename(repo, "compact", "A.php", offset),
                "trust_phpactor",
            )
            .assert()
            .success()
            .stdout(predicates::str::starts_with(
                "conflict: FeedbackAvisos already declares NOTIFICAR at line 4\n",
            ));
        }
    }
}

fn lines() {
    let workspace = tempdir().expect("workspace");
    let repo = workspace.path();
    let source = "<?php\n// 😀 avisar avisar\r\n";
    fs::write(repo.join("A.php"), source).expect("source");
    let offset = source.find("avisar").expect("first edit");
    let mut compact = rename(repo, "compact", "A.php", offset);
    let result = mock(&mut compact, "trust_two_edits").assert().success();
    let text = std::str::from_utf8(&result.get_output().stdout).expect("compact");
    assert_eq!(
        text.matches("// 😀 notificar notificar").count(),
        1,
        "{text}"
    );
    assert!(text.contains("\n  A.php\n    2  "), "{text}");
    let mut command = rename(repo, "json", "A.php", offset);
    let result = mock(&mut command, "trust_two_edits").assert().success();
    let report = parse(result.get_output());
    for (index, edit) in report["preview"]["edits"]
        .as_array()
        .expect("edits")
        .iter()
        .enumerate()
    {
        let start = offset + 7 * index;
        assert_eq!(edit["line"], 2, "{report}");
        assert_eq!(edit["byte_range"], json!({"start":start,"end":start + 6}));
        assert_eq!(
            edit["file_hash"],
            blake3::hash(source.as_bytes()).to_hex().as_str()
        );
    }
    let long = format!(
        "<?php\n// {} avisar avisar {}\n",
        "é".repeat(160),
        "界".repeat(160)
    );
    fs::write(repo.join("A.php"), &long).expect("long source");
    let offset = long.find("avisar").expect("edit on long line");
    let result = mock(
        &mut rename(repo, "compact", "A.php", offset),
        "trust_two_edits",
    )
    .assert()
    .success();
    let text = std::str::from_utf8(&result.get_output().stdout).expect("compact");
    assert!(text.contains("\n    2  …"), "{text}");
    assert!(text.contains("notificar notificar"), "{text}");
    assert!(text.ends_with("…\n"), "{text}");
}

fn runtime() {
    let workspace = tempdir().expect("workspace");
    let repo = workspace.path();
    fs::write(repo.join("A.cs"), "class A {}").expect("source");
    let result = document(repo, "json", "trust_runtime").assert().failure();
    let report = parse(result.get_output());
    assert_eq!(report["reason"], "server_missing_runtime", "{report}");
    assert_eq!(
        report["message"],
        "the server needs a .NET runtime that was not found; check DOTNET_ROOT"
    );
    let output = result.get_output();
    assert!(!String::from_utf8_lossy(&output.stderr).contains("private server log"));
    let mut sweep = rhumbly(repo);
    let result = mock(
        sweep.args([
            "--format",
            "json",
            "diagnostics",
            "--workspace",
            "--language",
            "csharp",
            "--budget",
            "4096",
            "--trust-lsp",
        ]),
        "trust_runtime",
    )
    .assert()
    .success();
    let coverage = &parse(result.get_output())["coverage"]["csharp"];
    assert_eq!(coverage["reason"], "server_missing_runtime");
    assert_eq!(coverage["message"], report["message"], "{coverage}");
}

fn rename(repo: &Path, format: &str, path: &str, offset: usize) -> Command {
    let mut command = rhumbly(repo);
    command.args([
        "--format",
        format,
        "semantic",
        "rename",
        path,
        "--offset",
        &offset.to_string(),
        "--new-name",
        "notificar",
        "--trust-lsp",
    ]);
    command
}

fn parse(output: &std::process::Output) -> Value {
    serde_json::from_slice(&output.stdout).expect("JSON report")
}
