#[path = "status_paths/cases.rs"]
mod cases;

use assert_cmd::Command;
use serde_json::{Value, json};
use std::{fs, path::Path};
use tempfile::tempdir;

pub(crate) type TestResult = Result<(), Box<dyn std::error::Error>>;

pub(crate) fn write(repo: &Path, name: &str, contents: &str) -> TestResult {
    let path = repo.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, contents)?;
    Ok(())
}

pub(crate) fn run_rhumbly(
    repo: &Path,
    args: &[&str],
) -> Result<std::process::Output, Box<dyn std::error::Error>> {
    Ok(Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .arg("--repo")
        .arg(repo)
        .args(args)
        .output()?)
}

pub(crate) fn rhumbly_ok(repo: &Path, args: &[&str]) -> Result<String, Box<dyn std::error::Error>> {
    let out = run_rhumbly(repo, args)?;
    assert!(
        out.status.success(),
        "rhumbly {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn compact_and_json_cover_states_reasons_dedup_and_no_verified_claim() -> TestResult {
    let dir = tempdir()?;
    let repo = dir.path();
    write(repo, "src/Program.cs", "class Program { void Main() {} }\n")?;
    write(repo, "src/Broken.cs", "class B {\nvoid Broken( {\n}\n")?;
    write(repo, "src/Old.cs", "class Old {}\n")?;
    write(repo, "src/Deleted.cs", "class Gone {}\n")?;
    write(repo, "README.md", "# Docs\n")?;

    let unindexed = rhumbly_ok(
        repo,
        &["status", "--path", "src/Program.cs", "--format", "json"],
    )?;
    let unindexed_json: Value = serde_json::from_str(&unindexed)?;
    assert_eq!(unindexed_json["schema"], "rhumbly.status_paths.v1");
    assert_eq!(unindexed_json["generation"], Value::Null);
    assert_eq!(unindexed_json["files"][0]["state"], "not_indexed");
    assert_eq!(unindexed_json["files"][0]["reason"], "no published index");

    rhumbly_ok(repo, &["index"])?;
    write(repo, "src/Old.cs", "class Old { int x; }\n")?;
    fs::remove_file(repo.join("src/Deleted.cs"))?;

    let args = [
        "status",
        "--path",
        "src/Broken.cs",
        "--path",
        "src/Program.cs",
        "--path",
        "src/Old.cs",
        "--path",
        "README.md",
        "--path",
        "none/none.cs",
        "--path",
        "src/Deleted.cs",
        "--path",
        "src/Program.cs",
    ];
    let compact = rhumbly_ok(repo, &args)?;
    let lines: Vec<_> = compact.lines().collect();
    assert_eq!(lines.len(), 7, "{compact}");
    assert!(lines[0].starts_with("status of 6 files  generation 1  rev "));
    assert!(lines[1].starts_with("src/Broken.cs  partial  line "));
    assert_eq!(lines[2], "src/Program.cs  complete");
    assert!(!compact.to_ascii_lowercase().contains("verified"));
    assert!(!compact.to_ascii_lowercase().contains("fully covered"));
    assert_eq!(lines[3], "src/Old.cs  changed since the index");
    assert_eq!(
        lines[4],
        "README.md  text only, no symbols for this file type"
    );
    assert_eq!(lines[5], "none/none.cs  not indexed: no such file");
    assert!(lines[6].starts_with("src/Deleted.cs  deleted"));

    let mut json_args = args.to_vec();
    json_args.extend(["--format", "json"]);
    let report: Value = serde_json::from_str(&rhumbly_ok(repo, &json_args)?)?;
    assert_eq!(report["schema"], "rhumbly.status_paths.v1");
    assert_eq!(report["generation"], 1);
    let files = report["files"].as_array().ok_or("files array")?;
    assert_eq!(files.len(), 6);
    assert_eq!(files[0]["state"], "partial");
    assert_eq!(files[1]["state"], "complete");
    assert_eq!(files[2]["state"], "changed");
    assert_eq!(files[3]["state"], "text_only");
    assert_eq!(files[4]["state"], "not_indexed");
    assert_eq!(files[4]["reason"], "no such file");
    assert_eq!(files[5]["state"], "deleted");
    Ok(())
}

#[test]
fn partial_touching_apart_forty_broken_lines_and_crlf_multibyte_eof() -> TestResult {
    let dir = tempdir()?;
    let repo = dir.path();
    write(
        repo,
        "mixed.rs",
        "fn ok() {}\nfn a() { let x = ; }\nfn b() { let y = ; }\nfn ok2() {}\nfn c() { let z = ; }\n",
    )?;
    let mut forty = String::new();
    for idx in 0..40 {
        forty.push_str(&format!(
            "fn bad_{idx}() {{ let x = ; }}\nfn ok_{idx}() {{}}\n"
        ));
    }
    write(repo, "forty.rs", &forty)?;
    write(
        repo,
        "crlf.rs",
        "// café 🚀\r\nfn ok_αβ() {}\r\nfn bad_eof( {",
    )?;
    rhumbly_ok(repo, &["index"])?;

    let compact = rhumbly_ok(
        repo,
        &[
            "status", "--path", "mixed.rs", "--path", "forty.rs", "--path", "crlf.rs",
        ],
    )?;
    assert!(
        compact.contains("mixed.rs  partial  lines 2-3, 5 not parsed"),
        "{compact}"
    );
    assert!(compact.contains(", ... not parsed"), "{compact}");
    assert!(
        compact.contains("crlf.rs  partial  line 3 not parsed"),
        "{compact}"
    );

    let report: Value = serde_json::from_str(&rhumbly_ok(
        repo,
        &[
            "status", "--path", "mixed.rs", "--path", "forty.rs", "--path", "crlf.rs", "--format",
            "json",
        ],
    )?)?;
    assert_eq!(
        report["files"][0]["unparsed_lines"],
        json!([{"start": 2, "end": 3}, {"start": 5, "end": 5}])
    );
    assert_eq!(report["files"][0]["unparsed_truncated"], false);
    assert_eq!(
        report["files"][1]["unparsed_lines"]
            .as_array()
            .map(Vec::len),
        Some(20)
    );
    assert_eq!(report["files"][1]["unparsed_truncated"], true);
    assert_eq!(
        report["files"][2]["unparsed_lines"],
        json!([{"start": 3, "end": 3}])
    );
    assert_eq!(report["files"][2]["unparsed_truncated"], false);
    Ok(())
}
