#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_core::Certainty;
use rhumbly_graph::{EdgeKind, GraphLimits, GraphProjection};
use rhumbly_index::{PublishedState, WalkLimits, index, read_published_calls};
use std::{fs, path::Path, time::Duration};
use tempfile::tempdir;

fn write(root: &Path, path: &str, content: &str) {
    let full = root.join(path);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, content).expect("write");
}

fn project_workspace(root: &Path) -> GraphProjection {
    index(root, &WalkLimits::default()).expect("index");
    let state = read_published_calls(root, Duration::from_secs(5), |_, snapshot| {
        Ok(GraphProjection::from_snapshot_in_workspace(
            snapshot,
            root,
            GraphLimits::default(),
        ))
    })
    .expect("read calls");
    let PublishedState::Available { snapshot, .. } = state else {
        unreachable!("index was published");
    };
    snapshot.expect("graph")
}

#[test]
fn graph_projects_inferred_call_edges_through_ts_js_and_python_imports() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();

    write(
        root,
        "ts/real.ts",
        "export function f(): number { return 1; }\n",
    );
    write(root, "ts/index.ts", "export * from './real';\n");
    write(
        root,
        "ts/other.ts",
        "export function f(): number { return 2; }\n",
    );
    write(
        root,
        "ts/caller.ts",
        "import { f } from './index';\nexport function runTs() { return f(); }\n",
    );

    write(root, "js/util.js", "export function g() { return 1; }\n");
    write(root, "js/other.js", "export function g() { return 2; }\n");
    write(
        root,
        "js/caller.js",
        "import * as util from './util';\nexport function runJs() { return util.g(); }\n",
    );

    write(root, "py/pkg/__init__.py", "from .impl import h\n");
    write(root, "py/pkg/impl.py", "def h():\n    return 1\n");
    write(root, "py/other.py", "def h():\n    return 2\n");
    write(
        root,
        "py/caller.py",
        "from pkg import h\n\ndef run_py():\n    return h()\n",
    );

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

    for (caller_name, expected_target_path) in [
        ("runTs", "ts/real.ts"),
        ("runJs", "js/util.js"),
        ("run_py", "py/pkg/impl.py"),
    ] {
        let edges: Vec<_> = graph
            .edges()
            .iter()
            .filter(|edge| {
                edge.kind == EdgeKind::Calls
                    && graph.node(&edge.source).map(|node| node.name.as_str()) == Some(caller_name)
            })
            .collect();
        assert_eq!(edges.len(), 1, "{caller_name} edges: {edges:?}");
        assert_eq!(edges[0].certainty, Certainty::Inferred, "{caller_name}");
        assert_eq!(
            graph
                .node(&edges[0].target)
                .and_then(|node| node.path.as_ref())
                .map(|path| path.as_str()),
            Some(expected_target_path),
            "{caller_name}"
        );
    }
}

#[test]
fn graph_projects_python_overload_import_to_implementation_only() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();

    let overloads = concat!(
        "from typing import overload\n",
        "@overload\n",
        "def f(x: int) -> int: ...\n",
        "@overload\n",
        "def f(x: str) -> str: ...\n",
        "def f(x):\n",
        "    return x\n",
    );
    write(root, "x.py", overloads);
    write(root, "other.py", "def f(x):\n    return 0\n");
    write(
        root,
        "caller.py",
        "from x import f\n\ndef run():\n    return f(1)\n",
    );

    let graph = project_workspace(root);

    let edges: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| {
            edge.kind == EdgeKind::Calls
                && graph.node(&edge.source).map(|node| node.name.as_str()) == Some("run")
        })
        .collect();
    assert_eq!(edges.len(), 1, "edges: {edges:?}");
    assert_eq!(edges[0].certainty, Certainty::Inferred);
    let target = graph.node(&edges[0].target).expect("target node");
    assert_eq!(target.path.as_ref().map(|p| p.as_str()), Some("x.py"));
    let impl_offset = u64::try_from(overloads.rfind("def f").expect("impl")).expect("u64");
    assert!(
        target
            .byte_range
            .is_some_and(|range| range.start() == impl_offset),
        "expected implementation node at {impl_offset}, got {:?}",
        target.byte_range
    );
}

#[test]
fn graph_projects_tsconfig_and_monorepo_package_imports_with_workspace_root() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();

    write(
        root,
        "tsconfig.json",
        r#"{ "compilerOptions": { "paths": { "@/*": ["./src/*"] } } }"#,
    );
    write(root, "src/util.ts", "export function f() { return 1; }\n");
    write(root, "other.ts", "export function f() { return 0; }\n");
    write(
        root,
        "packages/pkg/package.json",
        r#"{ "name": "@scope/pkg" }"#,
    );
    write(
        root,
        "packages/pkg/src/index.ts",
        "export function g() { return 1; }\n",
    );
    write(root, "other_g.ts", "export function g() { return 0; }\n");
    write(
        root,
        "app/caller.ts",
        "import { f } from '@/util';\nimport { g } from '@scope/pkg';\nexport function runTs() { f(); g(); }\n",
    );

    let graph = project_workspace(root);

    let mut targets: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| {
            edge.kind == EdgeKind::Calls
                && graph.node(&edge.source).map(|node| node.name.as_str()) == Some("runTs")
        })
        .map(|edge| {
            let node = graph.node(&edge.target).expect("target");
            (
                edge.certainty,
                node.path.as_ref().map(|p| p.as_str().to_owned()),
                node.name.clone(),
            )
        })
        .collect();
    targets.sort();
    assert_eq!(
        targets,
        vec![
            (
                Certainty::Inferred,
                Some("packages/pkg/src/index.ts".to_owned()),
                "g".to_owned(),
            ),
            (
                Certainty::Inferred,
                Some("src/util.ts".to_owned()),
                "f".to_owned(),
            ),
        ]
    );
}

#[test]
fn graph_projects_go_imported_functions_and_methods_without_stdlib_leak() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();

    write(root, "go.mod", "module example.com/repo\n");
    write(root, "chi/chi.go", "package chi\nfunc URLParam() {}\n");
    write(
        root,
        "cobra/cmd.go",
        "package cobra\ntype Command struct{}\nfunc (c *Command) VisitParents() {}\n",
    );
    write(
        root,
        "other/other.go",
        "package other\nfunc URLParam() {}\ntype Command struct{}\nfunc (c *Command) VisitParents() {}\ntype Request struct{}\nfunc (r *Request) Context() {}\ntype Extra struct{}\nfunc (e *Extra) Context() {}\n",
    );
    write(
        root,
        "app/main.go",
        concat!(
            "package app\n",
            "import (\n",
            "    \"example.com/repo/chi\"\n",
            "    \"example.com/repo/cobra\"\n",
            "    \"net/http\"\n",
            ")\n",
            "func Run(cmd *cobra.Command, r *http.Request) {\n",
            "    chi.URLParam()\n",
            "    cmd.VisitParents()\n",
            "    r.Context()\n",
            "}\n",
        ),
    );

    let graph = project_workspace(root);

    let mut edges: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| {
            edge.kind == EdgeKind::Calls
                && graph.node(&edge.source).map(|n| n.name.as_str()) == Some("Run")
        })
        .map(|edge| {
            let node = graph.node(&edge.target).expect("target");
            (
                edge.certainty,
                node.path.as_ref().map(|p| p.as_str().to_owned()),
                node.name.clone(),
            )
        })
        .collect();
    edges.sort();
    assert_eq!(
        edges,
        vec![
            (
                Certainty::Candidate,
                Some("other/other.go".to_owned()),
                "Context".to_owned(),
            ),
            (
                Certainty::Candidate,
                Some("other/other.go".to_owned()),
                "Context".to_owned(),
            ),
            (
                Certainty::Inferred,
                Some("chi/chi.go".to_owned()),
                "URLParam".to_owned(),
            ),
            (
                Certainty::Inferred,
                Some("cobra/cmd.go".to_owned()),
                "VisitParents".to_owned(),
            ),
        ]
    );
}
