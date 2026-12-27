#![forbid(unsafe_code)]

use anyhow::{Context, Result};
use assert_cmd::Command;
use std::{fs, path::Path};
use tempfile::{TempDir, tempdir};

fn rhumbly(repo: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rhumbly"));
    command.arg("--repo").arg(repo).args(args);
    command
}

fn indexed(files: &[(&str, &str)]) -> Result<TempDir> {
    let repo = tempdir()?;
    for (path, source) in files {
        let full = repo.path().join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(full, source)?;
    }
    rhumbly(repo.path(), &["index"]).assert().success();
    Ok(repo)
}

fn run_text(repo: &Path, args: &[&str]) -> Result<String> {
    let output = rhumbly(repo, args).assert().success();
    Ok(String::from_utf8(output.get_output().stdout.clone())?)
}

#[test]
fn architecture_summary_for_0_1_and_60_modules_has_no_empty_lines_and_right_counts() -> Result<()> {
    let empty = indexed(&[])?;
    let text = run_text(empty.path(), &["architecture"])?;
    assert!(text.lines().all(|line| !line.trim().is_empty()), "{text}");
    assert!(
        text.contains("\n0 modules, 0 dependencies, 0 cycles, 0 entrypoints\n"),
        "{text}"
    );
    assert!(!text.contains("largest:"), "{text}");

    let single = indexed(&[("lib.rs", "fn solo() {}\n")])?;
    let text = run_text(single.path(), &["architecture"])?;
    assert!(text.lines().all(|line| !line.trim().is_empty()), "{text}");
    assert!(
        text.contains("\n1 module, 0 dependencies, 0 cycles, 1 entrypoint\n"),
        "{text}"
    );
    assert!(text.contains("\nlargest: . (1 file)\n"), "{text}");
    assert!(text.contains("\nentrypoints: .\n"), "{text}");
    assert!(!text.contains("most used:"), "{text}");
    assert!(!text.contains("use the most others:"), "{text}");

    let mut owned = Vec::new();
    for i in 0..60 {
        owned.push((format!("m{i:02}/lib.rs"), format!("fn f{i}() {{}}\n")));
    }
    let refs: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    let sixty = indexed(&refs)?;
    let text = run_text(sixty.path(), &["architecture"])?;
    assert!(text.lines().all(|line| !line.trim().is_empty()), "{text}");
    assert!(
        text.contains("\n60 modules, 0 dependencies, 0 cycles, 60 entrypoints\n"),
        "{text}"
    );
    assert!(
        text.contains("\nentrypoints: m00, m01, m02, m03, m04, +55 more\n"),
        "{text}"
    );
    Ok(())
}

#[test]
fn largest_module_last_in_path_order_appears_without_limit_and_limit_marks_at_least() -> Result<()>
{
    let mut owned = Vec::new();
    for i in 0..59 {
        owned.push((format!("m{i:02}/lib.rs"), format!("fn f{i}() {{}}\n")));
    }
    for file in 0..5 {
        owned.push((
            format!("m59/part{file}.rs"),
            format!("fn big{file}() {{}}\n"),
        ));
    }
    let refs: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    let repo = indexed(&refs)?;

    let summary = run_text(repo.path(), &["architecture"])?;
    assert!(!summary.contains("showing "), "{summary}");
    let largest = summary
        .lines()
        .find(|line| line.starts_with("largest: "))
        .context("largest line")?;
    assert!(largest.starts_with("largest: m59 (5 files), "), "{largest}");

    let cut = run_text(repo.path(), &["architecture", "--limit", "10"])?;
    assert_eq!(
        cut.lines().next(),
        Some("showing 10 of 60 modules, in path order; use --limit 60"),
        "{cut}"
    );
    assert!(cut.contains("at least 10 modules"), "{cut}");
    assert!(!cut.contains("0 cycles"), "{cut}");
    assert!(cut.contains(" 10 entrypoints so far\n"), "{cut}");
    Ok(())
}

#[test]
fn cycles_of_2_and_10_are_ordered_shortened_and_name_only_edges_are_counted() -> Result<()> {
    let mut owned = Vec::new();
    owned.push(("c0/lib.rs".to_owned(), "fn c0() { c1(); }\n".to_owned()));
    owned.push(("c1/lib.rs".to_owned(), "fn c1() { c0(); }\n".to_owned()));
    for i in 0..10 {
        let next = (i + 1) % 10;
        owned.push((
            format!("z{i:02}/lib.rs"),
            format!("fn z{i}() {{ z{next}(); }}\n"),
        ));
    }
    let refs: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    let repo = indexed(&refs)?;

    let text = run_text(repo.path(), &["architecture"])?;
    assert!(
        text.contains("12 modules, 12 dependencies (12 by name only), 2 cycles, 0 entrypoints"),
        "{text}"
    );
    let long_pos = text
        .find("\ncycle of 10: z00, z01, z02, +7 more\n")
        .context("cycle of 10")?;
    let short_pos = text.find("\ncycle of 2: c0, c1\n").context("cycle of 2")?;
    assert!(long_pos < short_pos, "longest cycle first:\n{text}");
    Ok(())
}

#[test]
fn full_prints_present_output_and_json_accepts_full_unchanged() -> Result<()> {
    let repo = indexed(&[
        ("entry/main.rs", "fn main() { alpha(); }"),
        ("a/lib.rs", "fn alpha() { beta(); build!(); }"),
        (
            "b/lib.rs",
            "fn beta() { alpha(); } macro_rules! build { () => {} }",
        ),
        ("island/lib.rs", "fn island() {}"),
    ])?;

    let full = run_text(repo.path(), &["architecture", "--full"])?;
    for expected in [
        "architecture: module (fresh)",
        "\nmodule a (1 files)",
        "\nmodule b (1 files)",
        "\na -> b (1 inferred, 1 candidate)",
        "\ncycle: a, b",
        "\nentrypoint: entry",
        "\nfan-in: a (2)",
        "\nfan-out: a (1)",
    ] {
        assert!(full.contains(expected), "missing `{expected}`:\n{full}");
    }
    assert!(!full.contains("use --full"), "{full}");

    let json_plain = run_text(repo.path(), &["architecture", "--format", "json"])?;
    let json_full = run_text(repo.path(), &["architecture", "--full", "--format", "json"])?;
    assert_eq!(json_plain, json_full);
    Ok(())
}

#[test]
fn summary_for_109_modules_with_45_char_paths_stays_below_1800_bytes() -> Result<()> {
    let mut owned = Vec::new();
    let dir = |i: usize| format!("src/Modules/DomainArea/SubModule/Feature_{i:04}");
    assert_eq!(dir(0).len(), 45);
    for i in 0..109 {
        let mut body = format!("pub fn m{i}() {{ ");
        if i < 14 {
            let next = (i + 1) % 14;
            body.push_str(&format!("m{next}(); "));
        } else if i < 18 {
            let next = 14 + ((i - 14 + 1) % 4);
            body.push_str(&format!("m{next}(); "));
        } else if i < 78 {
            body.push_str(&format!("m{}(); m{}(); ", i % 6, (i + 1) % 6));
        }
        body.push_str("}\n");
        owned.push((format!("{}/lib.rs", dir(i)), body));
    }
    let refs: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    let repo = indexed(&refs)?;

    let text = run_text(repo.path(), &["architecture"])?;
    assert!(text.contains("109 modules,"), "{text}");
    assert!(text.contains("cycle of 14:"), "{text}");
    assert!(
        text.len() < 1_800,
        "summary was {} bytes (>= 1800):\n{text}",
        text.len()
    );
    Ok(())
}

#[test]
fn more_than_three_cycles_and_stale_state_stay_visible_in_summary() -> Result<()> {
    let mut owned = Vec::new();
    for c in 0..4 {
        owned.push((
            format!("g{c}a/lib.rs"),
            format!("fn g{c}a() {{ g{c}b(); }}\n"),
        ));
        owned.push((
            format!("g{c}b/lib.rs"),
            format!("fn g{c}b() {{ g{c}a(); }}\n"),
        ));
    }
    let refs: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    let repo = indexed(&refs)?;
    let text = run_text(repo.path(), &["architecture"])?;
    assert!(text.contains("\n+1 more cycle\n"), "{text}");

    fs::write(repo.path().join("g0a/lib.rs"), "fn changed() {}\n")?;
    let stale = run_text(repo.path(), &["architecture"])?;
    assert!(stale.contains("architecture: module (stale)"), "{stale}");
    Ok(())
}
