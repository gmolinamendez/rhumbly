use super::{TestResult, rhumbly_ok, run_rhumbly, write};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command as StdCommand, Stdio},
};
use tempfile::tempdir;

fn mcp_exchange(repo: &Path, messages: &[Value]) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
    let mut child = StdCommand::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(["--repo"])
        .arg(repo)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        for message in messages {
            writeln!(stdin, "{message}")?;
        }
    }
    let output = child.wait_with_output()?;
    assert!(
        output.status.success(),
        "mcp failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    let mut parsed = Vec::new();
    for line in stdout.lines().filter(|line| !line.trim().is_empty()) {
        parsed.push(serde_json::from_str(line)?);
    }
    Ok(parsed)
}

#[test]
fn invalid_flags_101_paths_missing_value_and_conflicts_error() -> TestResult {
    let dir = tempdir()?;
    let repo = dir.path();
    write(repo, "a.rs", "fn a() {}\n")?;
    rhumbly_ok(repo, &["index"])?;

    assert!(!run_rhumbly(repo, &["status", "--path"])?.status.success());
    assert!(
        !run_rhumbly(repo, &["status", "--path", "a.rs", "--coverage"])?
            .status
            .success()
    );
    assert!(
        !run_rhumbly(repo, &["status", "--path", "a.rs", "--git"])?
            .status
            .success()
    );

    let mut args = vec!["status".to_owned()];
    for idx in 0..101 {
        args.push("--path".to_owned());
        args.push(format!("f{idx}.rs"));
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_rhumbly(repo, &refs)?;
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr)?;
    assert!(stderr.contains("100"), "{stderr}");
    Ok(())
}

#[test]
fn traversal_absolute_and_escaping_symlink_refused_without_reading() -> TestResult {
    let dir = tempdir()?;
    let outside = tempdir()?;
    let repo = dir.path();
    write(repo, "a.rs", "fn a() {}\n")?;
    write(
        outside.path(),
        "secret.rs",
        "const SECRET: &str = \"DO_NOT_READ\";\n",
    )?;
    rhumbly_ok(repo, &["index"])?;

    for bad in ["../secret.rs", "/etc/passwd", "a/../b.rs"] {
        let out = run_rhumbly(repo, &["status", "--path", bad])?;
        assert!(!out.status.success(), "{bad} should fail");
        assert!(out.stdout.is_empty(), "{bad} wrote stdout");
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path().join("secret.rs"), repo.join("escape.rs"))?;
        let out = run_rhumbly(repo, &["status", "--path", "escape.rs"])?;
        assert!(!out.status.success(), "escaping symlink must fail");
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("DO_NOT_READ"));
    }
    Ok(())
}

#[test]
fn control_characters_in_filename_escaped_on_one_line() -> TestResult {
    let dir = tempdir()?;
    let repo = dir.path();
    let weird = "src/bad\u{1b}[31m\nname.rs";
    write(repo, "src/ok.rs", "fn ok() {}\n")?;
    rhumbly_ok(repo, &["index"])?;

    let compact = rhumbly_ok(repo, &["status", "--path", weird])?;
    let lines: Vec<_> = compact.lines().collect();
    assert_eq!(lines.len(), 2, "{compact}");
    assert!(!lines[1].contains('\u{1b}'));
    assert!(lines[1].contains("\\u{1b}"));
    assert!(lines[1].contains("\\u{a}"));
    Ok(())
}

#[test]
fn hundred_files_preserve_asked_order() -> TestResult {
    let dir = tempdir()?;
    let repo = dir.path();
    for idx in 0..100 {
        write(repo, &format!("f{idx:03}.rs"), "fn ok() {}\n")?;
    }
    rhumbly_ok(repo, &["index"])?;
    let mut args = vec![
        "status".to_owned(),
        "--format".to_owned(),
        "json".to_owned(),
    ];
    let mut expected = Vec::new();
    for idx in (0..100).rev() {
        let name = format!("f{idx:03}.rs");
        args.push("--path".to_owned());
        args.push(name.clone());
        expected.push(name);
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let report: Value = serde_json::from_str(&rhumbly_ok(repo, &refs)?)?;
    let actual: Vec<_> = report["files"]
        .as_array()
        .ok_or("files array")?
        .iter()
        .filter_map(|item| item["path"].as_str().map(ToOwned::to_owned))
        .collect();
    assert_eq!(actual, expected);
    Ok(())
}

#[test]
fn mcp_status_with_paths_without_paths_and_101_entries() -> TestResult {
    let dir = tempdir()?;
    let repo = dir.path();
    write(repo, "src/lib.rs", "fn ok() {}\n")?;
    rhumbly_ok(repo, &["index"])?;

    let too_many: Vec<String> = (0..101).map(|i| format!("f{i}.rs")).collect();
    let responses = mcp_exchange(
        repo,
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "status", "arguments": {}}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "status", "arguments": {"paths": ["src/lib.rs"]}}}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "status", "arguments": {"paths": too_many}}}),
        ],
    )?;
    let by_id = |id: u64| responses.iter().find(|r| r["id"] == id).cloned();
    let plain = by_id(2).ok_or("missing id 2")?;
    assert_eq!(plain["result"]["isError"], false);
    assert_eq!(
        plain["result"]["content"][0]["text"],
        rhumbly_ok(repo, &["status", "--format", "jsonl"])?
    );
    let with_paths = by_id(3).ok_or("missing id 3")?;
    assert_eq!(with_paths["result"]["isError"], false);
    assert_eq!(
        with_paths["result"]["content"][0]["text"],
        rhumbly_ok(
            repo,
            &["status", "--path", "src/lib.rs", "--format", "jsonl"]
        )?
    );
    let rejected = by_id(4).ok_or("missing id 4")?;
    let is_error = rejected.get("error").is_some() || rejected["result"]["isError"] == true;
    assert!(is_error, "101 entries must error: {rejected}");
    Ok(())
}

#[test]
fn existing_status_coverage_and_git_outputs_match_byte_for_byte() -> TestResult {
    let dir = tempdir()?;
    let repo = dir.path();
    write(repo, "lib.rs", "fn main() {}\n")?;
    let run_git = |args: &[&str]| -> TestResult {
        let out = StdCommand::new("git")
            .current_dir(repo)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", repo.join("absent-git-config"))
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()?;
        assert!(out.status.success(), "git {args:?} failed");
        Ok(())
    };
    run_git(&["init", "-q"])?;
    run_git(&["add", "lib.rs"])?;
    run_git(&["commit", "-q", "-m", "init"])?;
    let rev = String::from_utf8(
        StdCommand::new("git")
            .current_dir(repo)
            .args(["rev-parse", "HEAD"])
            .output()?
            .stdout,
    )?
    .trim()
    .to_owned();
    let short = &rev[..7];

    rhumbly_ok(repo, &["index"])?;
    assert_eq!(
        rhumbly_ok(repo, &["status"])?,
        format!("status: fresh  generation 1  rev {short}  +0 ~0 -0  0 unstable\n")
    );
    assert_eq!(
        rhumbly_ok(repo, &["status", "--git"])?,
        format!(
            "status: fresh  generation 1  rev {short}  +0 ~0 -0  0 unstable  git staged 0  unstaged 0  untracked 0\n"
        )
    );
    let cov = rhumbly_ok(repo, &["status", "--coverage"])?;
    assert!(cov.starts_with(&format!(
        "status: fresh  generation 1  rev {short}  +0 ~0 -0  0 unstable\ncoverage:\n"
    )));
    Ok(())
}
