use super::{mock, parse, rename};
use serde_json::json;
use std::fs;
use tempfile::tempdir;

/// The rename starts at the call, and the conflict is at the declaration.
pub(super) fn use_site() {
    let workspace = tempdir().expect("workspace");
    let repo = workspace.path();
    for (existing, taken) in [
        ("function notificar() {}", true),
        ("public $notificar;", false),
        ("const notificar = 1;", false),
    ] {
        let source = format!(
            "<?php\nclass A {{\n  function f() {{ $this->status(); }}\n  function status() {{}}\n  {existing}\n}}\n"
        );
        fs::write(repo.join("A.php"), &source).expect("source");
        let offset = source.find("status").expect("call");
        let mut command = rename(repo, "json", "A.php", offset);
        let result = mock(&mut command, "trust_all_uses").assert().success();
        let report = parse(result.get_output());
        let conflict = &report["completeness"]["conflict"];
        assert_eq!(conflict["line"] == 5, taken, "{existing}: {report}");
        assert_eq!(conflict.is_null(), !taken, "{existing}: {report}");
    }
}

/// Display lines neither truncate a complete rename nor disappear.
pub(super) fn many_lines() {
    let workspace = tempdir().expect("workspace");
    let repo = workspace.path();
    let padding = "x".repeat(400);
    let uses = format!("status(); // {padding}\n").repeat(230);
    let source = format!("<?php\nfunction status() {{}}\n{uses}");
    fs::write(repo.join("A.php"), &source).expect("source");
    let offset = source.find("status").expect("declaration");
    let run = |format| {
        let mut command = rename(repo, format, "A.php", offset);
        command.args(["--limit", "256"]);
        let result = mock(&mut command, "trust_all_uses").assert().success();
        result.get_output().clone()
    };
    let report = parse(&run("json"));
    assert_eq!(
        report["preview"]["edits"].as_array().map(Vec::len),
        Some(231)
    );
    assert_eq!(
        report["preview"]["truncated"], false,
        "{}",
        report["completeness"]
    );
    assert_eq!(report["completeness"]["reasons"], json!([]));
    let text = String::from_utf8(run("compact").stdout).expect("compact");
    let lines = text.lines().filter(|line| line.contains("notificar"));
    assert_eq!(lines.count(), 231);
    assert!(!text.contains("truncated"));
}
