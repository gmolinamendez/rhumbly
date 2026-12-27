#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_core::Certainty;
use rhumbly_graph::{EdgeKind, GraphFilter, GraphLimits, GraphProjection};
use rhumbly_index::{PublishedState, WalkLimits, index, read_published_calls};
use std::{fs, time::Duration};
use tempfile::tempdir;

#[test]
fn plain_calls_project_single_inferred_target_and_drop_false_module_cycle() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("mod_a")).expect("mkdir mod_a");
    fs::create_dir_all(root.join("mod_b")).expect("mkdir mod_b");
    fs::write(
        root.join("mod_a/a.rs"),
        "fn helper() -> i32 { 1 }\npub fn run_a() -> i32 { helper() }\n",
    )
    .expect("write mod_a/a.rs");
    fs::write(
        root.join("mod_b/b.rs"),
        "fn helper() -> i32 { 2 }\npub fn run_b() -> i32 { helper() }\n",
    )
    .expect("write mod_b/b.rs");
    fs::create_dir_all(root.join("pkg")).expect("mkdir pkg");
    fs::create_dir_all(root.join("other")).expect("mkdir other");
    fs::write(
        root.join("pkg/call.go"),
        "package pkg\nfunc caller() int { return shared() }\n",
    )
    .expect("write pkg/call.go");
    fs::write(
        root.join("pkg/def.go"),
        "package pkg\nfunc shared() int { return 1 }\n",
    )
    .expect("write pkg/def.go");
    fs::write(
        root.join("other/def.go"),
        "package other\nfunc shared() int { return 2 }\n",
    )
    .expect("write other/def.go");

    index(root, &WalkLimits::default()).expect("index");
    let state = read_published_calls(root, Duration::from_secs(5), |_, snapshot| {
        Ok(GraphProjection::from_snapshot(
            snapshot,
            GraphLimits::default(),
        ))
    })
    .expect("read calls");
    let PublishedState::Available { snapshot, .. } = state else {
        unreachable!("index was published");
    };
    let graph = snapshot.expect("graph");

    let run_a_calls: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| {
            edge.kind == EdgeKind::Calls
                && graph.node(&edge.source).map(|node| node.name.as_str()) == Some("run_a")
        })
        .collect();
    assert_eq!(run_a_calls.len(), 1, "run_a calls: {run_a_calls:?}");
    assert_eq!(run_a_calls[0].certainty, Certainty::Inferred);
    assert_eq!(
        graph
            .node(&run_a_calls[0].target)
            .and_then(|node| node.path.as_ref())
            .map(|path| path.as_str()),
        Some("mod_a/a.rs")
    );

    let go_calls: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| {
            edge.kind == EdgeKind::Calls
                && graph.node(&edge.source).map(|node| node.name.as_str()) == Some("caller")
        })
        .collect();
    assert_eq!(go_calls.len(), 1, "go calls: {go_calls:?}");
    assert_eq!(go_calls[0].certainty, Certainty::Inferred);
    assert_eq!(
        graph
            .node(&go_calls[0].target)
            .and_then(|node| node.path.as_ref())
            .map(|path| path.as_str()),
        Some("pkg/def.go")
    );

    let aggregated = graph.aggregate_by_prefix(1, &GraphFilter::default());
    let cross_module_rust: Vec<_> = aggregated
        .edges
        .iter()
        .filter(|edge| {
            edge.kind == EdgeKind::Calls
                && matches!(
                    (edge.source.as_str(), edge.target.as_str()),
                    ("mod_a", "mod_b") | ("mod_b", "mod_a")
                )
        })
        .collect();
    assert!(
        cross_module_rust.is_empty(),
        "false module cycle still present: {cross_module_rust:?}"
    );
}

#[test]
fn go_package_plain_call_stays_candidate_when_sibling_file_has_non_function_same_name() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("pkg")).expect("mkdir pkg");
    fs::create_dir_all(root.join("other")).expect("mkdir other");
    fs::write(
        root.join("pkg/a.go"),
        "package pkg\nfunc caller() int { return helper() }\n",
    )
    .expect("write pkg/a.go");
    fs::write(
        root.join("pkg/b_linux.go"),
        "//go:build linux\npackage pkg\nvar helper = func() int { return 2 }\n",
    )
    .expect("write pkg/b_linux.go");
    fs::write(
        root.join("pkg/c_windows.go"),
        "//go:build windows\npackage pkg\nfunc helper() int { return 1 }\n",
    )
    .expect("write pkg/c_windows.go");
    fs::write(
        root.join("other/d.go"),
        "package other\nfunc helper() int { return 0 }\n",
    )
    .expect("write other/d.go");

    index(root, &WalkLimits::default()).expect("index");
    let state = read_published_calls(root, Duration::from_secs(5), |_, snapshot| {
        Ok(GraphProjection::from_snapshot(
            snapshot,
            GraphLimits::default(),
        ))
    })
    .expect("read calls");
    let PublishedState::Available { snapshot, .. } = state else {
        unreachable!("index was published");
    };
    let graph = snapshot.expect("graph");

    let calls: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| {
            edge.kind == EdgeKind::Calls
                && graph.node(&edge.source).map(|node| node.name.as_str()) == Some("caller")
        })
        .collect();
    assert_eq!(calls.len(), 2, "expected both candidates: {calls:?}");
    assert!(
        calls
            .iter()
            .all(|edge| edge.certainty == Certainty::Candidate),
        "expected Candidate certainty, got {calls:?}"
    );
}
