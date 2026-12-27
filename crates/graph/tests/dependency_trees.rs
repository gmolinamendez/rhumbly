#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_graph::{EdgeKind, GraphLimits, GraphProjection, NodeKind};
use rhumbly_index::{PublishedState, WalkLimits, index, read_published_calls};
use std::{fs, path::Path, time::Duration};
use tempfile::tempdir;

#[test]
fn excludes_dependency_tree_files_and_their_edges_from_default_projection() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    for (path, source) in [
        ("src/lib.rs", "pub fn own() { vendored(); }"),
        ("vendor/lib.rs", "pub fn vendored() { own(); }"),
        ("src/node_modules/lib.rs", "pub fn installed() { own(); }"),
        ("src/vendor_helpers/lib.rs", "pub fn helper() { own(); }"),
        ("internal/vendor/lib.rs", "pub fn first_party() { own(); }"),
        ("src/package.json", "{}"),
    ] {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("parent")).expect("create source directory");
        fs::write(path, source).expect("write source");
    }
    let report = index(root, &WalkLimits::default()).expect("index workspace");
    assert_eq!(report.files_indexed, 6);

    let graph = project(root, GraphLimits::default());
    let names: std::collections::BTreeSet<_> = graph
        .nodes()
        .values()
        .filter(|node| node.kind == NodeKind::Symbol)
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(
        names,
        ["first_party", "helper", "own"].into_iter().collect()
    );
    assert!(
        graph
            .edges()
            .iter()
            .flat_map(|edge| &edge.evidence)
            .all(|evidence| {
                !evidence.path.as_str().starts_with("vendor/")
                    && !evidence.path.as_str().contains("node_modules/")
            })
    );
    let opted_in = project(
        root,
        GraphLimits {
            include_dependency_trees: true,
            ..GraphLimits::default()
        },
    );
    assert!(
        opted_in
            .nodes()
            .values()
            .any(|node| node.name == "vendored")
    );
    assert!(
        opted_in
            .nodes()
            .values()
            .any(|node| node.name == "installed")
    );
    assert!(opted_in.edges().iter().any(|edge| {
        edge.kind == EdgeKind::Calls
            && opted_in
                .node(&edge.target)
                .is_some_and(|target| target.name == "vendored")
    }));
}

fn project(root: &Path, limits: GraphLimits) -> GraphProjection {
    let available = read_published_calls(root, Duration::from_secs(5), |workspace, snapshot| {
        Ok(GraphProjection::from_snapshot_in_workspace(
            snapshot,
            &workspace.root,
            limits,
        ))
    })
    .expect("read published calls");
    let PublishedState::Available { snapshot, .. } = available else {
        unreachable!("expected published snapshot");
    };
    snapshot.expect("graph projection")
}
