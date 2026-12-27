#[path = "status_paths/cases.rs"]
mod cases;

use rhumbly_adapters::extractor_for;
use rhumbly_core::{ContentHash, Freshness, Language, RelativePath};
use rhumbly_index::{FileStatusState, index, init, status_paths};
use rhumbly_store::{CachedExtraction, ExtractionOutcome, FileRecord, FileState, Store};
use rhumbly_workspace::{WalkLimits, stamps};
use std::{
    collections::HashSet,
    fs::{self, File, FileTimes},
    path::Path,
    time::{Duration, UNIX_EPOCH},
};
use tempfile::tempdir;

pub(crate) type TestResult = Result<(), Box<dyn std::error::Error>>;

pub(crate) fn rel(path: &str) -> Result<RelativePath, Box<dyn std::error::Error>> {
    Ok(RelativePath::new(path)?)
}

pub(crate) fn write_file(root: &Path, path: &str, contents: &str) -> TestResult {
    let full = root.join(path);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(full, contents)?;
    Ok(())
}

fn set_mtime(path: &Path, secs: u64) -> TestResult {
    File::options()
        .write(true)
        .open(path)?
        .set_times(FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(secs)))?;
    Ok(())
}

#[test]
fn no_published_generation_marks_every_path_not_indexed() -> TestResult {
    let dir = tempdir()?;
    write_file(dir.path(), "src/lib.rs", "fn ok() {}\n")?;
    let report = status_paths(dir.path(), &[rel("src/lib.rs")?, rel("missing.rs")?])?;
    assert_eq!(report.generation, None);
    assert_eq!(report.files.len(), 2);
    for file in &report.files {
        assert_eq!(file.state, FileStatusState::NotIndexed);
        assert_eq!(file.freshness, Freshness::Unavailable);
        assert_eq!(file.reason.as_deref(), Some("no published index"));
    }
    Ok(())
}

#[test]
fn not_indexed_reasons_cover_missing_dir_ignored_secret_and_added() -> TestResult {
    let dir = tempdir()?;
    let root = dir.path();
    write_file(root, "src/lib.rs", "fn ok() {}\n")?;
    write_file(root, ".gitignore", "ignored.rs\n")?;
    write_file(root, ".rhumblyignore", "rhumbly_ignored.rs\n")?;
    write_file(root, "ignored.rs", "fn ignored() {}\n")?;
    write_file(root, "rhumbly_ignored.rs", "fn rhumbly_ignored() {}\n")?;
    write_file(root, ".env", "SECRET=1\n")?;
    fs::create_dir_all(root.join("subdir"))?;
    index(root, &WalkLimits::default())?;
    write_file(root, "added.rs", "fn added() {}\n")?;

    let paths = [
        rel("missing.rs")?,
        rel("subdir")?,
        rel("ignored.rs")?,
        rel("rhumbly_ignored.rs")?,
        rel(".env")?,
        rel("added.rs")?,
    ];
    let report = status_paths(root, &paths)?;
    assert_eq!(report.workspace_walks, 1);
    let expected = [
        ("no such file", Freshness::Unavailable),
        ("is a directory", Freshness::Unavailable),
        ("ignored or excluded", Freshness::Unavailable),
        ("ignored or excluded", Freshness::Unavailable),
        ("ignored or excluded", Freshness::Unavailable),
        ("added since the index", Freshness::Stale),
    ];
    for (file, (reason, freshness)) in report.files.iter().zip(expected) {
        assert_eq!(file.state, FileStatusState::NotIndexed);
        assert_eq!(file.reason.as_deref(), Some(reason));
        assert_eq!(file.freshness, freshness);
    }
    Ok(())
}

#[test]
fn deleted_and_changed_precede_extraction_and_mtime_only_stays_complete() -> TestResult {
    let dir = tempdir()?;
    let root = dir.path();
    write_file(root, "gone.rs", "fn broken( {\n")?;
    write_file(root, "edited.rs", "fn a() {}\n")?;
    write_file(root, "touched.rs", "fn b() {}\n")?;
    set_mtime(&root.join("edited.rs"), 1_000)?;
    set_mtime(&root.join("touched.rs"), 1_000)?;
    index(root, &WalkLimits::default())?;

    fs::remove_file(root.join("gone.rs"))?;
    write_file(root, "edited.rs", "fn x() {}\n")?;
    set_mtime(&root.join("edited.rs"), 2_000)?;
    set_mtime(&root.join("touched.rs"), 2_000)?;

    let report = status_paths(
        root,
        &[rel("gone.rs")?, rel("edited.rs")?, rel("touched.rs")?],
    )?;
    assert_eq!(report.workspace_walks, 0);
    assert_eq!(report.files[0].state, FileStatusState::Deleted);
    assert_eq!(report.files[0].freshness, Freshness::Stale);
    assert_eq!(report.files[1].state, FileStatusState::Changed);
    assert_eq!(report.files[1].freshness, Freshness::Stale);
    assert_eq!(report.files[2].state, FileStatusState::Complete);
    assert_eq!(report.files[2].freshness, Freshness::Fresh);
    Ok(())
}

#[test]
fn not_extracted_covers_oversized_unstable_failed_timeout_and_missing() -> TestResult {
    let dir = tempdir()?;
    let root = dir.path();
    for name in [
        "oversized.rs",
        "unstable.rs",
        "failed.rs",
        "timeout.rs",
        "missing_ext.rs",
    ] {
        write_file(root, name, &format!("fn f_{}() {{}}\n", name.len()))?;
    }
    let initialized = init(root)?;
    let mut store = Store::open(&initialized.index_db)?;
    let make_record =
        |name: &str, state: FileState| -> Result<FileRecord, Box<dyn std::error::Error>> {
            let full = root.join(name);
            let bytes = fs::read(&full)?;
            let (size, mtime_ns) = stamps(&fs::metadata(&full)?)?;
            let hash = (state == FileState::Hashed)
                .then(|| ContentHash::new(*blake3::hash(&bytes).as_bytes()));
            Ok(FileRecord {
                path: rel(name)?,
                size,
                mtime_ns,
                content_hash: hash,
                file_state: state,
            })
        };
    let records = vec![
        make_record("oversized.rs", FileState::Oversized)?,
        make_record("unstable.rs", FileState::Unstable)?,
        make_record("failed.rs", FileState::Hashed)?,
        make_record("timeout.rs", FileState::Hashed)?,
        make_record("missing_ext.rs", FileState::Hashed)?,
    ];
    let ext_id = extractor_for(Language::Rust).id().as_str();
    let failed_hash = records[2].content_hash.ok_or("missing failed hash")?;
    let timeout_hash = records[3].content_hash.ok_or("missing timeout hash")?;
    let failed = CachedExtraction::new(
        failed_hash,
        ext_id.to_owned(),
        Language::Rust,
        records[2].size as usize,
        ExtractionOutcome::Failed,
    );
    store.publish_with_extractions(
        None,
        records,
        &[failed],
        &HashSet::new(),
        &rhumbly_index::current_extractor_ids(),
    )?;
    store.record_extraction_timeout(timeout_hash, ext_id, Language::Rust)?;
    drop(store);

    let report = status_paths(
        root,
        &[
            rel("oversized.rs")?,
            rel("unstable.rs")?,
            rel("failed.rs")?,
            rel("timeout.rs")?,
            rel("missing_ext.rs")?,
        ],
    )?;
    let reasons: Vec<_> = report
        .files
        .iter()
        .map(|file| (file.state, file.reason.as_deref()))
        .collect();
    assert_eq!(
        reasons,
        vec![
            (FileStatusState::NotExtracted, Some("oversized")),
            (FileStatusState::NotExtracted, Some("unstable")),
            (FileStatusState::NotExtracted, Some("extraction failed")),
            (FileStatusState::NotExtracted, Some("extraction timeout")),
            (FileStatusState::NotExtracted, Some("extraction missing")),
        ]
    );
    Ok(())
}
