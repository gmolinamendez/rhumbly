use super::{extract, rel};
use rhumbly_core::Language;
use rhumbly_index::{
    BeforeAfterExtraction, ChangedFile, InvalidationError, InvalidationLimits, InvalidationMode,
    InvalidationReason, build_graph_from_snapshot, classify_changes, index, init, plan_from_store,
    plan_invalidation,
};
use rhumbly_store::{InvalidationSnapshotState, Store};
use rhumbly_workspace::WalkLimits;
use std::{collections::BTreeMap, fs, time::Duration};
use tempfile::tempdir;

#[test]
fn real_indexed_repo_plan_from_store_round_trip() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("src")).expect("create src");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("write Cargo.toml");
    fs::write(
        root.join("src/lib.rs"),
        "pub mod leaf;\npub mod mid;\npub mod top;\npub mod unrelated;\n",
    )
    .expect("write lib.rs");
    fs::write(
        root.join("src/leaf.rs"),
        "pub fn compute(x: i32) -> i32 { x + 1 }\n",
    )
    .expect("write leaf.rs");
    fs::write(
        root.join("src/mid.rs"),
        "pub fn forward() -> i32 { crate::leaf::compute(1) }\n",
    )
    .expect("write mid.rs");
    fs::write(
        root.join("src/top.rs"),
        "pub fn entry() -> i32 { crate::mid::forward() }\n",
    )
    .expect("write top.rs");
    fs::write(
        root.join("src/unrelated.rs"),
        "pub fn untouched() -> i32 { 42 }\n",
    )
    .expect("write unrelated.rs");

    let db_path = init(root).expect("init store").index_db;
    let report = index(root, &WalkLimits::default()).expect("index repo");
    let mut store = Store::open_existing(&db_path).expect("open read-only store");
    let limits = InvalidationLimits::default();

    let body_after = extract(
        Language::Rust,
        "pub fn compute(x: i32) -> i32 {\n    // body edit\n    x + 99\n}\n",
    );
    let body_map = BTreeMap::from([(
        rel("src/leaf.rs"),
        BeforeAfterExtraction::after_only(&body_after),
    )]);
    let body_plan = plan_from_store(
        &mut store,
        report.generation,
        &[ChangedFile::modified(rel("src/leaf.rs"))],
        &body_map,
        &limits,
    )
    .expect("plan body edit");
    assert_eq!(body_plan.mode, InvalidationMode::FileLocal);
    assert_eq!(body_plan.files_to_reextract, vec![rel("src/leaf.rs")]);

    let sig_after = extract(
        Language::Rust,
        "pub fn compute_v2(x: i32) -> i32 { x + 1 }\n",
    );
    let sig_map = BTreeMap::from([(
        rel("src/leaf.rs"),
        BeforeAfterExtraction::after_only(&sig_after),
    )]);
    let sig_plan = plan_from_store(
        &mut store,
        report.generation,
        &[ChangedFile::modified(rel("src/leaf.rs"))],
        &sig_map,
        &limits,
    )
    .expect("plan signature edit");
    assert_eq!(sig_plan.mode, InvalidationMode::ReverseDependent);
    assert_eq!(
        sig_plan.files_to_reextract,
        vec![
            rel("src/leaf.rs"),
            rel("src/lib.rs"),
            rel("src/mid.rs"),
            rel("src/top.rs"),
        ]
    );
    assert!(
        !sig_plan
            .files_to_reextract
            .contains(&rel("src/unrelated.rs"))
    );

    let build_plan = plan_from_store(
        &mut store,
        report.generation,
        &[ChangedFile::modified(rel("Cargo.toml"))],
        &BTreeMap::new(),
        &limits,
    )
    .expect("plan build edit");
    assert_eq!(build_plan.mode, InvalidationMode::ProjectRebuild);
    assert!(build_plan.requires_project_semantic_refresh);
    assert!(
        build_plan
            .files_to_reextract
            .contains(&rel("src/unrelated.rs"))
    );

    let mismatch = plan_from_store(
        &mut store,
        report.generation + 99,
        &[],
        &BTreeMap::new(),
        &limits,
    );
    assert!(matches!(
        mismatch,
        Err(InvalidationError::GenerationMismatch { .. })
    ));
}

#[test]
fn real_indexed_csharp_repo_propagates_arity_and_base_type_changes() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::write(
        root.join("App.csproj"),
        "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n",
    )
    .expect("write csproj");
    fs::write(
        root.join("BaseService.cs"),
        "public class BaseService { public void Execute(int x) {} }\n",
    )
    .expect("write BaseService.cs");
    fs::write(
        root.join("ChildService.cs"),
        "public class ChildService : BaseService {}\n",
    )
    .expect("write ChildService.cs");
    fs::write(
        root.join("Controller.cs"),
        "public class Controller { void Go(ChildService s) { s.Execute(1); } }\n",
    )
    .expect("write Controller.cs");

    let db_path = init(root).expect("init store").index_db;
    let report = index(root, &WalkLimits::default()).expect("index repo");
    let mut store = Store::open_existing(&db_path).expect("open read-only store");
    let limits = InvalidationLimits::default();

    let arity_after = extract(
        Language::CSharp,
        "public class BaseService { public void Execute(int x, int y) {} }\n",
    );
    let plan = plan_from_store(
        &mut store,
        report.generation,
        &[ChangedFile::modified(rel("BaseService.cs"))],
        &BTreeMap::from([(
            rel("BaseService.cs"),
            BeforeAfterExtraction::after_only(&arity_after),
        )]),
        &limits,
    )
    .expect("plan csharp arity edit");
    assert_eq!(plan.mode, InvalidationMode::ReverseDependent);
    assert_eq!(
        plan.files_to_reextract,
        vec![
            rel("BaseService.cs"),
            rel("ChildService.cs"),
            rel("Controller.cs"),
        ]
    );
    assert_eq!(
        plan.reasons[&rel("ChildService.cs")],
        vec![InvalidationReason::SignatureDependency(rel(
            "BaseService.cs"
        ))]
    );
    assert_eq!(
        plan.reasons[&rel("Controller.cs")],
        vec![InvalidationReason::SignatureDependency(rel(
            "BaseService.cs"
        ))]
    );
}

#[test]
fn store_planner_handles_unindexed_deleted_renamed_and_file_cap_truncation() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    let db_path = init(root).expect("init store").index_db;
    let mut store = Store::open_existing(&db_path).expect("open unindexed store");
    let limits = InvalidationLimits::default();

    let not_indexed = plan_from_store(&mut store, 1, &[], &BTreeMap::new(), &limits);
    assert!(matches!(not_indexed, Err(InvalidationError::NotIndexed)));
    drop(store);

    fs::create_dir_all(root.join("src")).expect("create src");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("write Cargo.toml");
    fs::write(root.join("src/lib.rs"), "pub mod leaf;\npub mod mid;\n").expect("write lib.rs");
    fs::write(root.join("src/leaf.rs"), "pub fn compute() -> i32 { 1 }\n").expect("write leaf.rs");
    fs::write(
        root.join("src/mid.rs"),
        "pub fn call() -> i32 { crate::leaf::compute() }\n",
    )
    .expect("write mid.rs");

    let report = index(root, &WalkLimits::default()).expect("index repo");
    let mut store = Store::open_existing(&db_path).expect("open indexed store");

    let renamed_plan = plan_from_store(
        &mut store,
        report.generation,
        &[ChangedFile::renamed(
            rel("src/leaf.rs"),
            rel("src/leaf_v2.rs"),
        )],
        &BTreeMap::new(),
        &limits,
    )
    .expect("plan rename from store");
    assert_eq!(renamed_plan.mode, InvalidationMode::ReverseDependent);
    assert_eq!(
        renamed_plan.files_to_reextract,
        vec![rel("src/leaf_v2.rs"), rel("src/lib.rs"), rel("src/mid.rs")]
    );
    assert!(
        renamed_plan.reasons[&rel("src/mid.rs")]
            .contains(&InvalidationReason::DeletedDependency(rel("src/leaf.rs")))
    );

    let file_capped = plan_from_store(
        &mut store,
        report.generation,
        &[ChangedFile::deleted(rel("src/leaf.rs"))],
        &BTreeMap::new(),
        &InvalidationLimits {
            max_files: 2,
            ..limits
        },
    )
    .expect("plan file-capped store");
    assert_eq!(file_capped.mode, InvalidationMode::ProjectRebuild);
    assert!(file_capped.requires_project_semantic_refresh);
    assert!(file_capped.truncated);
}

#[test]
fn facts_truncated_snapshot_and_nested_manifests_behave_accurately() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("crates/a/src")).expect("create a");
    fs::create_dir_all(root.join("crates/ab/src")).expect("create ab");
    fs::write(
        root.join("crates/a/Cargo.toml"),
        "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("write a Cargo.toml");
    fs::write(
        root.join("crates/a/src/lib.rs"),
        "pub fn alpha() -> i32 { 1 }\npub fn beta() -> i32 { 2 }\n",
    )
    .expect("write a lib.rs");
    fs::write(
        root.join("crates/ab/src/lib.rs"),
        "pub fn gamma() -> i32 { 3 }\n",
    )
    .expect("write ab lib.rs");

    let db_path = init(root).expect("init store").index_db;
    let report = index(root, &WalkLimits::default()).expect("index repo");
    let mut store = Store::open_existing(&db_path).expect("open store");
    let extractors = rhumbly_index::current_extractor_ids();
    let limits = InvalidationLimits::default();

    let full_snapshot = match store
        .invalidation_snapshot(
            report.generation,
            &extractors,
            limits.max_files,
            100,
            Duration::from_secs(30),
        )
        .expect("load full snapshot")
    {
        InvalidationSnapshotState::Available(snapshot) => Some(snapshot),
        _ => None,
    }
    .expect("expected available snapshot");
    assert!(!full_snapshot.facts_truncated);
    let graph = build_graph_from_snapshot(&full_snapshot, &limits);
    let manifest_deps = graph
        .dependents_of(&rel("crates/a/Cargo.toml"))
        .expect("manifest dependents");
    assert!(manifest_deps.contains(&rel("crates/a/src/lib.rs")));
    assert!(!manifest_deps.contains(&rel("crates/ab/src/lib.rs")));

    let capped_snapshot = match store
        .invalidation_snapshot(
            report.generation,
            &extractors,
            limits.max_files,
            2,
            Duration::from_secs(30),
        )
        .expect("load capped snapshot")
    {
        InvalidationSnapshotState::Available(snapshot) => Some(snapshot),
        _ => None,
    }
    .expect("expected available snapshot");
    assert!(capped_snapshot.facts_truncated);
    let capped_graph = build_graph_from_snapshot(&capped_snapshot, &limits);
    assert!(capped_graph.is_truncated());
    let classified = classify_changes(
        &[ChangedFile::deleted(rel("crates/a/src/lib.rs"))],
        &BTreeMap::new(),
    )
    .expect("classify");
    let plan = plan_invalidation(&classified, &capped_graph, &limits);
    assert_eq!(plan.mode, InvalidationMode::ProjectRebuild);
    assert!(plan.requires_project_semantic_refresh);
    assert!(plan.truncated);
}
