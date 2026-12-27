use super::{extract, rel};
use rhumbly_core::Language;
use rhumbly_index::{
    BeforeAfterExtraction, ChangeScope, ChangedFile, FileChangeKind, InvalidationError,
    InvalidationGraph, InvalidationLimits, InvalidationMode, InvalidationReason, classify_change,
    plan_invalidation,
};

#[test]
fn generic_arity_kind_and_container_changes_are_signature_changes() {
    let cs_one = extract(Language::CSharp, "public class Box<T> {}");
    let cs_two = extract(Language::CSharp, "public class Box<T, U> {}");
    let generic_cls = classify_change(
        &ChangedFile::modified(rel("Box.cs")),
        Some(&BeforeAfterExtraction::new(Some(&cs_one), Some(&cs_two))),
    )
    .expect("classify generic arity");
    assert_eq!(generic_cls.scope, ChangeScope::SignatureChange);

    let rs_fn = extract(Language::Rust, "pub fn item() {}");
    let rs_struct = extract(Language::Rust, "pub struct item;");
    let kind_cls = classify_change(
        &ChangedFile::modified(rel("src/lib.rs")),
        Some(&BeforeAfterExtraction::new(Some(&rs_fn), Some(&rs_struct))),
    )
    .expect("classify kind");
    assert_eq!(kind_cls.scope, ChangeScope::SignatureChange);

    let rs_nested = extract(Language::Rust, "pub mod inner { pub fn item() {} }");
    let container_cls = classify_change(
        &ChangedFile::modified(rel("src/lib.rs")),
        Some(&BeforeAfterExtraction::new(Some(&rs_fn), Some(&rs_nested))),
    )
    .expect("classify container");
    assert_eq!(container_cls.scope, ChangeScope::SignatureChange);
}

#[test]
fn renamed_and_added_files_classify_and_propagate_correctly() {
    let missing_prev = ChangedFile {
        path: rel("src/new.rs"),
        kind: FileChangeKind::Renamed,
        previous_path: None,
    };
    assert!(matches!(
        classify_change(&missing_prev, None),
        Err(InvalidationError::MissingPreviousPath(_))
    ));

    let renamed = classify_change(
        &ChangedFile::renamed(rel("src/old.rs"), rel("src/new.rs")),
        None,
    )
    .expect("classify rename");
    assert_eq!(
        renamed.scope,
        ChangeScope::Renamed {
            from: rel("src/old.rs")
        }
    );

    let limits = InvalidationLimits::default();
    let mut graph = InvalidationGraph::new(limits);
    graph.add_edge(rel("src/old.rs"), rel("src/caller.rs"));
    let plan = plan_invalidation(&[renamed], &graph, &limits);
    assert_eq!(plan.mode, InvalidationMode::ReverseDependent);
    assert_eq!(
        plan.files_to_reextract,
        vec![rel("src/caller.rs"), rel("src/new.rs")]
    );
    assert_eq!(
        plan.reasons[&rel("src/caller.rs")],
        vec![InvalidationReason::DeletedDependency(rel("src/old.rs"))]
    );
    assert_eq!(
        plan.reasons[&rel("src/new.rs")],
        vec![InvalidationReason::DirectEdit]
    );

    let empty_rust = extract(Language::Rust, "// just a comment\n");
    let added_empty = classify_change(
        &ChangedFile::added(rel("src/empty.rs")),
        Some(&BeforeAfterExtraction::new(None, Some(&empty_rust))),
    )
    .expect("classify empty added");
    assert_eq!(added_empty.scope, ChangeScope::BodyOnly);

    let non_empty_rust = extract(Language::Rust, "pub fn created() {}\n");
    let added_sig = classify_change(
        &ChangedFile::added(rel("src/created.rs")),
        Some(&BeforeAfterExtraction::new(None, Some(&non_empty_rust))),
    )
    .expect("classify non-empty added");
    assert_eq!(added_sig.scope, ChangeScope::SignatureChange);
}
