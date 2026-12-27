use super::{TestResult, rel, write_file};
use rhumbly_adapters::{ExtractLimits, LineRange, extractor_for};
use rhumbly_core::{Freshness, Language, RelativePath};
use rhumbly_index::{
    FileStatusState, IndexLimits, MAX_STATUS_PATHS, StatusPathsError, index, index_with_limits,
    status_paths, status_paths_with_limits,
};
use rhumbly_workspace::WalkLimits;
use tempfile::tempdir;

#[test]
fn partial_reports_unparsed_lines_reparse_limit_and_cap_reason() -> TestResult {
    let dir = tempdir()?;
    let root = dir.path();
    write_file(
        root,
        "broken.rs",
        "fn ok() {}\nfn a() { let x = ; }\nfn b() { let y = ; }\nfn ok2() {}\nfn c() { let z = ; }\n",
    )?;
    write_file(root, "capped.rs", "fn first() {}\nfn second() {}\n")?;
    let limits = IndexLimits {
        extraction: ExtractLimits {
            max_symbols: 1,
            ..ExtractLimits::default()
        },
        ..IndexLimits::default()
    };
    index_with_limits(root, &limits)?;

    let report = status_paths(root, &[rel("broken.rs")?, rel("capped.rs")?])?;
    assert_eq!(report.files[0].state, FileStatusState::Partial);
    assert_eq!(report.files[0].freshness, Freshness::Partial);
    assert_eq!(
        report.files[0].unparsed_lines,
        vec![
            LineRange { start: 2, end: 3 },
            LineRange { start: 5, end: 5 },
        ]
    );
    assert!(!report.files[0].unparsed_truncated);
    assert_eq!(report.files[0].reason, None);

    assert_eq!(report.files[1].state, FileStatusState::Partial);
    assert!(report.files[1].unparsed_lines.is_empty());
    assert_eq!(
        report.files[1].reason.as_deref(),
        Some("extraction limit reached")
    );

    let tiny = ExtractLimits {
        max_input_bytes: 2,
        ..ExtractLimits::default()
    };
    let limited =
        status_paths_with_limits(root, &[rel("broken.rs")?], &WalkLimits::default(), &tiny)?;
    assert_eq!(limited.files[0].state, FileStatusState::Partial);
    assert!(limited.files[0].unparsed_lines.is_empty());
    assert!(!limited.files[0].unparsed_truncated);
    assert_eq!(limited.files[0].reason, None);
    Ok(())
}

#[test]
fn complete_and_text_only_report_syntax_and_text_states() -> TestResult {
    let dir = tempdir()?;
    let root = dir.path();
    write_file(root, "src/lib.rs", "fn clean() {}\n")?;
    write_file(root, "README.md", "# Notes\n")?;
    index(root, &WalkLimits::default())?;

    let report = status_paths(root, &[rel("src/lib.rs")?, rel("README.md")?])?;
    assert_eq!(report.files[0].state, FileStatusState::Complete);
    assert_eq!(report.files[0].freshness, Freshness::Fresh);
    assert_eq!(report.files[0].language, Some("rust"));
    assert_eq!(
        report.files[0].extractor.as_deref(),
        Some(extractor_for(Language::Rust).id().as_str())
    );
    assert_eq!(report.files[1].state, FileStatusState::TextOnly);
    assert_eq!(report.files[1].freshness, Freshness::Fresh);
    assert_eq!(report.files[1].language, None);
    assert_eq!(report.files[1].extractor, None);
    Ok(())
}

#[test]
fn hundred_files_preserve_asked_order_deduplicate_and_walk_at_most_once() -> TestResult {
    let dir = tempdir()?;
    let root = dir.path();
    write_file(root, ".gitignore", "ign_*.rs\n")?;
    for idx in 0..50 {
        write_file(root, &format!("idx_{idx:02}.rs"), "fn ok() {}\n")?;
    }
    index(root, &WalkLimits::default())?;
    for idx in 0..25 {
        write_file(root, &format!("add_{idx:02}.rs"), "fn added() {}\n")?;
        write_file(root, &format!("ign_{idx:02}.rs"), "fn ign() {}\n")?;
    }

    let mut asked = Vec::with_capacity(MAX_STATUS_PATHS);
    for idx in (0..50).rev() {
        asked.push(rel(&format!("idx_{idx:02}.rs"))?);
    }
    for idx in (0..25).rev() {
        asked.push(rel(&format!("add_{idx:02}.rs"))?);
        asked.push(rel(&format!("ign_{idx:02}.rs"))?);
    }
    let report = status_paths(root, &asked)?;
    assert_eq!(report.workspace_walks, 1);
    let returned: Vec<_> = report.files.iter().map(|file| file.path.clone()).collect();
    assert_eq!(returned, asked);

    let dedup = status_paths(
        root,
        &[rel("idx_09.rs")?, rel("idx_01.rs")?, rel("idx_09.rs")?],
    )?;
    assert_eq!(dedup.workspace_walks, 0);
    assert_eq!(
        dedup
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        vec!["idx_09.rs", "idx_01.rs"]
    );
    Ok(())
}

#[test]
fn invalid_counts_nul_and_symlink_escapes_are_refused_before_reading() -> TestResult {
    let dir = tempdir()?;
    let outside = tempdir()?;
    let root = dir.path();
    write_file(root, "good.rs", "fn good() {}\n")?;
    write_file(outside.path(), "secret.rs", "fn secret() {}\n")?;
    index(root, &WalkLimits::default())?;

    assert!(RelativePath::new("a\0b.rs").is_err());
    assert!(matches!(
        status_paths(root, &[]),
        Err(StatusPathsError::EmptyPaths)
    ));
    let too_many: Vec<_> = (0..101)
        .map(|i| rel(&format!("f{i}.rs")))
        .collect::<Result<_, _>>()?;
    assert!(matches!(
        status_paths(root, &too_many),
        Err(StatusPathsError::TooManyPaths(101))
    ));

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside.path().join("secret.rs"), root.join("link.rs"))?;
        std::os::unix::fs::symlink(outside.path(), root.join("escape_dir"))?;
        assert!(matches!(
            status_paths(root, &[rel("good.rs")?, rel("link.rs")?]),
            Err(StatusPathsError::SymlinkEscape(_))
        ));
        assert!(matches!(
            status_paths(root, &[rel("escape_dir/secret.rs")?]),
            Err(StatusPathsError::SymlinkEscape(_))
        ));
    }
    Ok(())
}
