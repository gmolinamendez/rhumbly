use super::*;

#[test]
fn generated_scip_requires_documents_and_occurrences() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join("lib.rs"), "fn run() {}")?;
    let workspace = discover(root.path())?;
    let generation = index(root.path(), &WalkLimits::default())?.generation;
    let plan = Plan {
        language: Language::Rust,
        detected: true,
        no_config: false,
    };
    // A metadata field with byte-offset encoding, then optionally a document path.
    let metadata = [0x0a, 2, 0x20, 1];
    let document = [0x12, 8, 0x0a, 6, b'l', b'i', b'b', b'.', b'r', b's'];
    for (bytes, reason) in [
        (metadata.to_vec(), "zero documents"),
        (
            [metadata.as_slice(), document.as_slice()].concat(),
            "zero occurrences",
        ),
    ] {
        let mut report = LanguageReport::new(plan);
        report.status = Status::Ok;
        report.import(&workspace, &bytes, generation)?;
        assert_eq!(report.status, Status::Failed, "{report:?}");
        assert!(
            report
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains(reason)),
            "{report:?}"
        );
        assert!(report.partial);
    }
    Ok(())
}

#[test]
fn source_snapshot_ignores_build_outputs_and_only_new_lockfiles()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let workspace = discover(root.path())?;
    let limits = WalkLimits::default();
    let snapshot = || {
        let files = source::observed_files(
            &workspace,
            &WalkLimits {
                max_files: 10,
                ..limits
            },
        )?;
        source::snapshot(&workspace, &files, &limits)
    };
    fs::write(root.path().join("composer.lock"), "original")?;
    fs::write(root.path().join("Cargo.toml"), "")?;
    fs::write(root.path().join("package.json"), "{}")?;
    fs::write(root.path().join("go.mod"), "module fixture")?;
    fs::write(root.path().join("App.csproj"), "")?;
    fs::write(root.path().join("build.gradle"), "")?;
    let before = snapshot()?;
    for path in [
        "obj/x.cs",
        "bin/x",
        "target/x",
        "__pycache__/x",
        ".gradle/x",
    ] {
        let output = root.path().join(path);
        if let Some(parent) = output.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(output, "generated")?;
    }
    for path in ["Cargo.lock", "package-lock.json", "go.sum"] {
        fs::write(root.path().join(path), "generated")?;
    }
    assert_eq!(source::changed(&before, &snapshot()?), None);
    fs::write(root.path().join("composer.lock"), "changed")?;
    assert_eq!(
        source::changed(&before, &snapshot()?),
        Some(RelativePath::new("composer.lock")?)
    );
    fs::write(root.path().join("composer.lock"), "original")?;
    fs::write(root.path().join("source.go"), "package fixture")?;
    assert_eq!(
        source::changed(&before, &snapshot()?),
        Some(RelativePath::new("source.go")?)
    );
    Ok(())
}

#[test]
fn fingerprints_new_source_in_unconfirmed_build_directories()
-> Result<(), Box<dyn std::error::Error>> {
    for path in ["cmd/bin/x.go", "bin/console", "pkg/target/y.go"] {
        let root = tempfile::tempdir()?;
        fs::write(root.path().join("go.mod"), "module fixture")?;
        let workspace = discover(root.path())?;
        let limits = WalkLimits::default();
        let snapshot = || {
            let files = source::observed_files(&workspace, &limits)?;
            source::snapshot(&workspace, &files, &limits)
        };
        let before = snapshot()?;
        let file = root.path().join(path);
        fs::create_dir_all(
            file.parent()
                .ok_or_else(|| io::Error::other("missing fixture parent"))?,
        )?;
        fs::write(file, "package fixture")?;
        assert_eq!(
            source::changed(&before, &snapshot()?),
            Some(RelativePath::new(path)?)
        );
    }
    Ok(())
}

#[test]
fn detects_new_lockfiles_without_a_sibling_manifest() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join("go.mod"), "module fixture")?;
    fs::create_dir(root.path().join("nested"))?;
    let workspace = discover(root.path())?;
    let limits = WalkLimits::default();
    let snapshot = || {
        let files = source::observed_files(&workspace, &limits)?;
        source::snapshot(&workspace, &files, &limits)
    };
    let before = snapshot()?;
    fs::write(root.path().join("nested/go.sum"), "fixture")?;
    assert_eq!(
        source::changed(&before, &snapshot()?),
        Some(RelativePath::new("nested/go.sum")?)
    );
    Ok(())
}
