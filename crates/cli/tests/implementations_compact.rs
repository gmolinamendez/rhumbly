#![forbid(unsafe_code)]

use assert_cmd::Command;
use serde_json::Value;
use std::{collections::BTreeSet, error::Error, fmt::Write as _, fs, path::Path};
use tempfile::{TempDir, tempdir};

type TestResult = Result<(), Box<dyn Error>>;

fn write_file(repo: &Path, rel: &str, content: &str) -> TestResult {
    let full = repo.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(full, content)?;
    Ok(())
}

fn indexed(files: &[(&str, &str)]) -> Result<TempDir, Box<dyn Error>> {
    let repo = tempdir()?;
    for (rel, body) in files {
        write_file(repo.path(), rel, body)?;
    }
    Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(["index", "--repo"])
        .arg(repo.path())
        .assert()
        .success();
    Ok(repo)
}

fn run_stdout(repo: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(args)
        .arg("--repo")
        .arg(repo)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    Ok(String::from_utf8(output)?)
}

fn body_lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| {
            !line.starts_with("-- ")
                && !line.starts_with("showing ")
                && !line.starts_with("target ")
        })
        .collect()
}

fn body_bytes(text: &str) -> usize {
    body_lines(text).iter().map(|line| line.len() + 1).sum()
}

fn multi_dir_repo() -> Result<TempDir, Box<dyn Error>> {
    indexed(&[
        (
            "Base.cs",
            "interface IBase { void Run(); }\nclass RootImpl : IBase { public void Run() {} }\n",
        ),
        (
            "app/admin/AdminImpl.cs",
            "class AdminImpl : IBase { public void Run() {} }\n",
        ),
        (
            "app/admin/AdminSub.cs",
            "class AdminSub : AdminImpl { public void Run() {} }\n",
        ),
        ("app/api/ISpecial.cs", "interface ISpecial : IBase {}\n"),
        (
            "app/shop/ShopImpl.cs",
            "class ShopImpl : ISpecial { public void Run() {} }\n",
        ),
    ])
}

#[test]
fn implementations_groups_by_depth_kind_certainty_and_directory() -> TestResult {
    let repo = multi_dir_repo()?;
    let types = run_stdout(repo.path(), &["implementations", "IBase", "--depth", "2"])?;
    let expected_types = "\
2 classes at depth 1  candidate
(root)
  Base.cs:2 RootImpl
app/admin/
  AdminImpl.cs:1 AdminImpl
1 interface at depth 1  candidate
app/api/
  ISpecial.cs:1 ISpecial
2 classes at depth 2  candidate
app/admin/
  AdminSub.cs:1 AdminSub
app/shop/
  ShopImpl.cs:1 ShopImpl
-- 5 results  resolved  generation 1  fresh
";
    assert_eq!(types, expected_types);

    let methods = run_stdout(
        repo.path(),
        &["implementations", "IBase.Run", "--depth", "2"],
    )?;
    let expected_methods = "\
2 methods at depth 1  candidate
(root)
  Base.cs:2 RootImpl.Run
app/admin/
  AdminImpl.cs:1 AdminImpl.Run
2 methods at depth 2  candidate
app/admin/
  AdminSub.cs:1 AdminSub.Run
app/shop/
  ShopImpl.cs:1 ShopImpl.Run
-- 4 results  resolved  generation 1  fresh
";
    assert_eq!(methods, expected_methods);
    Ok(())
}

fn many_classes_repo(dirs: usize, per_dir: usize) -> Result<TempDir, Box<dyn Error>> {
    let repo = tempdir()?;
    write_file(repo.path(), "Base.cs", "interface IBase {}\n")?;
    for dir in 0..dirs {
        for idx in 0..per_dir {
            let rel = format!("dir{dir}/Class{dir}_{idx:03}.cs");
            let mut src = String::new();
            writeln!(src, "class Class{dir}_{idx:03} : IBase {{}}")?;
            write_file(repo.path(), &rel, &src)?;
        }
    }
    Command::new(env!("CARGO_BIN_EXE_rhumbly"))
        .args(["index", "--repo"])
        .arg(repo.path())
        .assert()
        .success();
    Ok(repo)
}

#[test]
fn implementations_200_classes_in_5_directories_prints_each_directory_once() -> TestResult {
    let repo = many_classes_repo(5, 40)?;
    let args = [
        "implementations",
        "IBase",
        "--limit",
        "250",
        "--budget",
        "65536",
    ];
    let out = run_stdout(repo.path(), &args)?;
    assert_eq!(
        out.lines().next(),
        Some("200 classes at depth 1  candidate"),
        "{out}"
    );
    for dir in 0..5 {
        let dir_line = format!("dir{dir}/");
        assert_eq!(out.lines().filter(|&l| l == dir_line).count(), 1, "{out}");
    }
    assert_eq!(out.lines().filter(|l| l.starts_with("  ")).count(), 200);
    assert!(
        out.ends_with("-- 200 results  resolved  generation 1  fresh\n"),
        "{out}"
    );
    Ok(())
}

fn assert_budget_output(out: &str, budget: usize, valid_rows: &BTreeSet<&str>) {
    let bytes = body_bytes(out);
    assert!(bytes <= budget, "budget={budget} bytes={bytes}\n{out}");
    let rows = body_lines(out)
        .into_iter()
        .filter(|l| l.starts_with("  "))
        .count();
    for line in body_lines(out) {
        if line.starts_with("  ") || line.ends_with('/') || line == "(root)" {
            assert!(
                valid_rows.contains(line),
                "budget={budget} line={line:?}\n{out}"
            );
        } else {
            let label = if rows == 1 { "class" } else { "classes" };
            assert_eq!(line, format!("{rows} {label} at depth 1  candidate"));
        }
    }
    let footer = out.lines().last().unwrap_or("");
    if rows < 40 {
        assert!(out.starts_with("showing "), "budget={budget}\n{out}");
        assert!(
            footer.contains("(truncated: budget)"),
            "budget={budget}\n{out}"
        );
    } else {
        assert!(!out.starts_with("showing "), "budget={budget}\n{out}");
    }
}

#[test]
fn implementations_budgets_from_20_to_3000_stay_within_budget_without_half_rows() -> TestResult {
    let repo = many_classes_repo(5, 8)?;
    let full_args = [
        "implementations",
        "IBase",
        "--limit",
        "100",
        "--budget",
        "65536",
    ];
    let full = run_stdout(repo.path(), &full_args)?;
    let valid_rows: BTreeSet<&str> = body_lines(&full)
        .into_iter()
        .filter(|l| l.starts_with("  ") || l.ends_with('/') || *l == "(root)")
        .collect();
    for budget in [20, 40, 80, 120, 200, 350, 600, 1_000, 1_500, 2_000, 3_000] {
        let budget_arg = budget.to_string();
        let args = [
            "implementations",
            "IBase",
            "--limit",
            "100",
            "--budget",
            &budget_arg,
        ];
        let out = run_stdout(repo.path(), &args)?;
        assert_budget_output(&out, budget, &valid_rows);
    }
    Ok(())
}

#[test]
fn implementations_ambiguous_and_incomplete_keep_target_lines() -> TestResult {
    let ambig_repo = indexed(&[(
        "ambig.cs",
        "namespace First { interface Service {} }\nnamespace Second { interface Service {} }\n",
    )])?;
    let ambig = run_stdout(ambig_repo.path(), &["implementations", "Service"])?;
    let lines: Vec<_> = ambig.lines().collect();
    assert_eq!(lines.len(), 3, "{ambig}");
    assert!(lines[0].starts_with("target First.Service @ambig.cs:"));
    assert!(lines[1].starts_with("target Second.Service @ambig.cs:"));
    assert_eq!(lines[2], "-- 0 results  ambiguous  generation 1  fresh");

    let big = format!("//{}\n", " ".repeat(1_048_577));
    let inc_repo = indexed(&[
        ("types.cs", "class Base {}\nclass Sub : Base {}\n"),
        ("big.cs", &big),
    ])?;
    let inc = run_stdout(inc_repo.path(), &["implementations", "Base"])?;
    let inc_lines: Vec<_> = inc.lines().collect();
    assert_eq!(inc_lines[0], "1 class at depth 1  candidate", "{inc}");
    assert_eq!(inc_lines[1], "(root)", "{inc}");
    assert_eq!(inc_lines[2], "  types.cs:2 Sub", "{inc}");
    assert!(inc_lines[3].starts_with("target Base @types.cs:"), "{inc}");
    assert!(
        inc_lines[4].starts_with("-- 1 results  incomplete  generation 1  partial"),
        "{inc}"
    );
    Ok(())
}

#[test]
fn implementations_json_and_jsonl_keep_envelope_and_columns() -> TestResult {
    let repo = multi_dir_repo()?;
    let json_args = [
        "implementations",
        "IBase",
        "--depth",
        "2",
        "--format",
        "json",
    ];
    let jsonl_args = [
        "implementations",
        "IBase",
        "--depth",
        "2",
        "--format",
        "jsonl",
    ];
    let json_text = run_stdout(repo.path(), &json_args)?;
    let jsonl_text = run_stdout(repo.path(), &jsonl_args)?;
    assert_eq!(jsonl_text.lines().count(), 1);
    let json: Value = serde_json::from_str(&json_text)?;
    let jsonl: Value = serde_json::from_str(&jsonl_text)?;
    assert_eq!(json["schema"], "rhumbly.implementations.v1");
    assert_eq!(jsonl["schema"], "rhumbly.implementations.v1");
    assert_eq!(json["results"], jsonl["results"]);
    let results = json["results"].as_array().ok_or("missing results")?;
    assert_eq!(results.len(), 5);
    assert!(results.iter().all(|r| r["column"].is_u64()));
    Ok(())
}
