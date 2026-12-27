#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

#[path = "invalidation/classify_tests.rs"]
mod classify_tests;
#[path = "invalidation/invalidation_props.rs"]
mod invalidation_props;
#[path = "invalidation/store_tests.rs"]
mod store_tests;

use rhumbly_adapters::{ExtractLimits, extractor_for};
use rhumbly_core::{Extraction, Language, RelativePath};
use rhumbly_index::{
    BeforeAfterExtraction, ChangeScope, ChangedFile, ClassifiedChange, FileChangeKind,
    InvalidationGraph, InvalidationLimits, InvalidationMode, InvalidationReason, classify_change,
    is_build_input, plan_invalidation,
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn rel(path: &str) -> RelativePath {
    RelativePath::new(path).expect("valid relative path")
}

pub(crate) fn extract(language: Language, source: &str) -> Extraction {
    extractor_for(language)
        .extract(source.as_bytes(), &ExtractLimits::default())
        .expect("extract source")
}

#[test]
fn build_input_classification_covers_manifests_and_rejects_sources() {
    let missing: Vec<_> = [
        "Cargo.toml",
        "crates/core/Cargo.lock",
        "rust-toolchain.toml",
        "src/App/App.csproj",
        "App.SLN",
        "Directory.Build.props",
        "sub/directory.packages.props",
        "packages.lock.json",
        "project.assets.json",
        "composer.json",
        "composer.lock",
        "package.json",
        "package-lock.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "tsconfig.json",
        "jsconfig.json",
        "pyproject.toml",
        "poetry.lock",
        "uv.lock",
        "requirements.txt",
        "go.mod",
        "go.sum",
        "go.work",
        "pom.xml",
        "build.gradle",
        "app/build.gradle.kts",
        "BUILD.GRADLE",
        "app/Build.Gradle.Kts",
        "cargo.toml",
        "PACKAGE.JSON",
        "sub/Go.Mod",
    ]
    .into_iter()
    .filter(|manifest| !is_build_input(&rel(manifest)))
    .collect();
    assert!(missing.is_empty(), "expected build inputs: {missing:?}");
    for non_manifest in ["src/main.rs", "README.md", ".csproj", "gradle.properties"] {
        assert!(
            !is_build_input(&rel(non_manifest)),
            "unexpected build input: {non_manifest}"
        );
    }
}

#[test]
fn body_only_edit_stays_file_local_even_when_byte_offsets_shift() {
    let before = extract(Language::Rust, "pub fn helper(x: i32) -> i32 { x + 1 }\n");
    let after = extract(
        Language::Rust,
        "// leading comment\npub fn helper(x: i32) -> i32 {\n    let y = x + 2;\n    y\n}\n",
    );
    let pair = BeforeAfterExtraction::new(Some(&before), Some(&after));
    let classified = classify_change(&ChangedFile::modified(rel("src/a.rs")), Some(&pair))
        .expect("classify body edit");
    assert_eq!(classified.scope, ChangeScope::BodyOnly);

    let limits = InvalidationLimits::default();
    let mut graph = InvalidationGraph::new(limits);
    graph.add_edge(rel("src/a.rs"), rel("src/b.rs"));
    graph.add_edge(rel("src/b.rs"), rel("src/c.rs"));

    let plan = plan_invalidation(&[classified], &graph, &limits);
    assert_eq!(plan.mode, InvalidationMode::FileLocal);
    assert_eq!(plan.files_to_reextract, vec![rel("src/a.rs")]);
    assert_eq!(
        plan.reasons,
        BTreeMap::from([(rel("src/a.rs"), vec![InvalidationReason::DirectEdit])])
    );
    assert!(!plan.requires_project_semantic_refresh);
    assert!(!plan.truncated);
}

#[test]
fn signature_edits_detect_rename_arity_and_base_type_changes() {
    let rust_before = extract(Language::Rust, "pub fn greet() {}");
    let rust_after = extract(Language::Rust, "pub fn hello() {}");
    let rust_pair = BeforeAfterExtraction::new(Some(&rust_before), Some(&rust_after));
    let rust_cls = classify_change(&ChangedFile::modified(rel("src/a.rs")), Some(&rust_pair))
        .expect("classify rename");
    assert_eq!(rust_cls.scope, ChangeScope::SignatureChange);

    let cs_before = extract(
        Language::CSharp,
        "public class Service : BaseA { public void Run(int a) {} }",
    );
    let cs_arity_after = extract(
        Language::CSharp,
        "public class Service : BaseA { public void Run(int a, int b) {} }",
    );
    let cs_base_after = extract(
        Language::CSharp,
        "public class Service : BaseB { public void Run(int a) {} }",
    );
    assert_eq!(
        classify_change(
            &ChangedFile::modified(rel("Service.cs")),
            Some(&BeforeAfterExtraction::new(
                Some(&cs_before),
                Some(&cs_arity_after)
            )),
        )
        .expect("classify arity")
        .scope,
        ChangeScope::SignatureChange
    );
    assert_eq!(
        classify_change(
            &ChangedFile::modified(rel("Service.cs")),
            Some(&BeforeAfterExtraction::new(
                Some(&cs_before),
                Some(&cs_base_after)
            )),
        )
        .expect("classify base")
        .scope,
        ChangeScope::SignatureChange
    );
}

#[test]
fn signature_and_deleted_changes_propagate_transitively_with_exact_reasons() {
    let limits = InvalidationLimits::default();
    let mut graph = InvalidationGraph::new(limits);
    graph.add_edge(rel("a.rs"), rel("b.rs"));
    graph.add_edge(rel("b.rs"), rel("c.rs"));
    graph.add_file(rel("unrelated.rs"));

    let sig_change = ClassifiedChange {
        path: rel("a.rs"),
        kind: FileChangeKind::Modified,
        scope: ChangeScope::SignatureChange,
    };
    let plan = plan_invalidation(&[sig_change], &graph, &limits);
    assert_eq!(plan.mode, InvalidationMode::ReverseDependent);
    assert_eq!(
        plan.files_to_reextract,
        vec![rel("a.rs"), rel("b.rs"), rel("c.rs")]
    );
    assert_eq!(
        plan.reasons[&rel("a.rs")],
        vec![InvalidationReason::DirectEdit]
    );
    assert_eq!(
        plan.reasons[&rel("b.rs")],
        vec![InvalidationReason::SignatureDependency(rel("a.rs"))]
    );
    assert_eq!(
        plan.reasons[&rel("c.rs")],
        vec![InvalidationReason::SignatureDependency(rel("a.rs"))]
    );
    assert!(!plan.requires_project_semantic_refresh);

    let deleted = classify_change(&ChangedFile::deleted(rel("a.rs")), None).expect("deleted");
    let del_plan = plan_invalidation(&[deleted], &graph, &limits);
    assert_eq!(del_plan.mode, InvalidationMode::ReverseDependent);
    assert_eq!(del_plan.files_to_reextract, vec![rel("b.rs"), rel("c.rs")]);
    assert_eq!(
        del_plan.reasons[&rel("b.rs")],
        vec![InvalidationReason::DeletedDependency(rel("a.rs"))]
    );
    assert_eq!(
        del_plan.reasons[&rel("c.rs")],
        vec![InvalidationReason::DeletedDependency(rel("a.rs"))]
    );
}

#[test]
fn build_input_edits_trigger_project_rebuild() {
    for manifest in ["Cargo.toml", "src/App.csproj", "composer.json"] {
        let limits = InvalidationLimits::default();
        let mut graph = InvalidationGraph::new(limits);
        graph.add_file(rel(manifest));
        graph.add_file(rel("src/lib.rs"));
        graph.add_file(rel("src/other.rs"));

        let change = classify_change(&ChangedFile::modified(rel(manifest)), None)
            .expect("classify build input");
        assert_eq!(change.scope, ChangeScope::BuildInput);
        let plan = plan_invalidation(&[change], &graph, &limits);
        assert_eq!(plan.mode, InvalidationMode::ProjectRebuild);
        assert!(plan.requires_project_semantic_refresh);
        assert!(!plan.truncated);
        let expected: Vec<_> =
            BTreeSet::from([rel("src/lib.rs"), rel("src/other.rs"), rel(manifest)])
                .into_iter()
                .collect();
        assert_eq!(plan.files_to_reextract, expected);
        assert!(
            plan.reasons[&rel("src/lib.rs")]
                .contains(&InvalidationReason::BuildInputChanged(rel(manifest)))
        );
    }
}

#[test]
fn bounded_caps_escalate_fail_closed_to_project_rebuild() {
    let base_limits = InvalidationLimits::default();
    let mut graph = InvalidationGraph::new(base_limits);
    graph.add_edge(rel("a.rs"), rel("b.rs"));
    graph.add_edge(rel("b.rs"), rel("c.rs"));

    let sig = ClassifiedChange {
        path: rel("a.rs"),
        kind: FileChangeKind::Modified,
        scope: ChangeScope::SignatureChange,
    };

    let depth_capped = plan_invalidation(
        std::slice::from_ref(&sig),
        &graph,
        &InvalidationLimits {
            max_depth: 1,
            ..base_limits
        },
    );
    assert_eq!(depth_capped.mode, InvalidationMode::ProjectRebuild);
    assert!(depth_capped.requires_project_semantic_refresh);
    assert!(depth_capped.truncated);
    assert!(
        depth_capped.reasons[&rel("a.rs")].contains(&InvalidationReason::BoundedOverflowFallback)
    );

    let count_capped = plan_invalidation(
        std::slice::from_ref(&sig),
        &graph,
        &InvalidationLimits {
            max_invalidated_files: 2,
            ..base_limits
        },
    );
    assert_eq!(count_capped.mode, InvalidationMode::ProjectRebuild);
    assert!(count_capped.requires_project_semantic_refresh);
    assert!(count_capped.truncated);

    let mut edge_capped_graph = InvalidationGraph::new(InvalidationLimits {
        max_edges: 1,
        ..base_limits
    });
    assert!(edge_capped_graph.add_edge(rel("a.rs"), rel("b.rs")));
    assert!(!edge_capped_graph.add_edge(rel("b.rs"), rel("c.rs")));
    assert!(edge_capped_graph.is_truncated());
    let edge_plan = plan_invalidation(&[sig], &edge_capped_graph, &base_limits);
    assert_eq!(edge_plan.mode, InvalidationMode::ProjectRebuild);
    assert!(edge_plan.truncated);
    assert!(edge_plan.requires_project_semantic_refresh);
}
