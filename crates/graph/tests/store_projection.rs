#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

use rhumbly_core::Certainty;
use rhumbly_graph::{Direction, EdgeKind, GraphFilter, GraphLimits, GraphProjection, NodeKind};
use rhumbly_index::{
    PublishedState, WalkLimits, current_extractor_ids, index, init, read_published_calls,
};
use rhumbly_store::Store;
use std::{fs, time::Duration};
use tempfile::tempdir;

#[test]
fn projects_real_indexed_repo_preserving_evidence_and_certainty() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("src")).expect("create src");
    fs::write(
        root.join("src/lib.rs"),
        "pub fn alpha() { beta(); beta(); }\npub fn beta() { alpha(); }\n",
    )
    .expect("write rust file");
    fs::write(
        root.join("src/Service.cs"),
        "public interface IWorker {}\npublic class BaseService {}\npublic class Service : BaseService, IWorker {}\n",
    )
    .expect("write csharp file");

    let report = index(root, &WalkLimits::default()).expect("index workspace");
    assert_eq!(report.files_indexed, 2);

    let state = read_published_calls(root, Duration::from_secs(5), |_, snapshot| {
        Ok(GraphProjection::from_snapshot(
            snapshot,
            GraphLimits::default(),
        ))
    })
    .expect("read published calls");

    let graph = match state {
        PublishedState::Available { snapshot, .. } => snapshot.expect("graph projection"),
        other => unreachable!("expected published snapshot, got {other:?}"),
    };
    let generation = graph.generation().expect("pinned generation");
    assert_eq!(generation.id, report.generation);
    assert_eq!(generation.file_count, 2);

    let file_nodes: Vec<_> = graph
        .nodes()
        .values()
        .filter(|node| node.kind == NodeKind::File)
        .collect();
    assert_eq!(file_nodes.len(), 2);
    assert!(file_nodes.iter().all(|node| {
        node.certainty == Certainty::Explicit && node.file_hash.is_some() && node.path.is_some()
    }));

    let defines: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Defines)
        .collect();
    assert_eq!(defines.len(), 5);
    assert!(defines.iter().all(|edge| {
        edge.certainty == Certainty::Explicit
            && edge.evidence.len() == 1
            && edge.evidence[0].certainty == Certainty::Explicit
            && !edge.evidence[0].extractor.is_empty()
            && !edge.evidence[0].byte_range.is_empty()
    }));

    let calls: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Calls)
        .collect();
    // alpha calls beta twice (2 edges) and beta calls alpha once (1 edge).
    assert_eq!(calls.len(), 3);
    assert!(calls.iter().all(|edge| {
        edge.certainty == Certainty::Inferred
            && edge.evidence.len() == 1
            && edge.evidence[0].certainty == Certainty::Inferred
    }));
    let alpha_to_beta: Vec<_> = calls
        .iter()
        .filter(|edge| {
            graph.node(&edge.source).map(|n| n.name.as_str()) == Some("alpha")
                && graph.node(&edge.target).map(|n| n.name.as_str()) == Some("beta")
        })
        .collect();
    assert_eq!(alpha_to_beta.len(), 2);
    assert_ne!(
        alpha_to_beta[0].evidence[0].byte_range,
        alpha_to_beta[1].evidence[0].byte_range
    );

    let bases: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| matches!(edge.kind, EdgeKind::Extends | EdgeKind::Implements))
        .collect();
    assert_eq!(bases.len(), 2);
    assert_ne!(bases[0].kind, bases[1].kind);
    assert!(
        bases
            .iter()
            .all(|edge| edge.certainty == Certainty::Candidate)
    );

    let alpha_id = graph
        .nodes()
        .values()
        .find(|node| node.kind == NodeKind::Symbol && node.name == "alpha")
        .map(|node| &node.id)
        .expect("alpha symbol");
    let call_filter = GraphFilter {
        edge_kinds: [EdgeKind::Calls].into_iter().collect(),
        ..GraphFilter::default()
    };
    let cycles = graph.find_cycles(10, 4, &call_filter);
    assert_eq!(cycles.cycles.len(), 1);
    assert_eq!(cycles.cycles[0].len(), 2);

    let neighborhood = graph.neighborhood(alpha_id, Direction::Outbound, 1, 10, &call_filter);
    assert_eq!(neighborhood.nodes.len(), 2);

    let view = graph.aggregate_by_prefix(1, &GraphFilter::default());
    assert_eq!(view.clusters["src"], 7);

    // Filter out candidate edges when requiring Explicit certainty.
    let explicit_filter = GraphFilter {
        min_certainty: Some(Certainty::Explicit),
        path_prefix: Some("src".parse().expect("prefix")),
        ..GraphFilter::default()
    };
    let explicit_view = graph.aggregate_by_prefix(1, &explicit_filter);
    assert_eq!(explicit_view.edges.len(), 1);
    assert_eq!(explicit_view.edges[0].kind, EdgeKind::Defines);
    assert_eq!(explicit_view.edges[0].count, 5);
}

#[test]
fn from_store_handles_empty_store_and_enforces_limits() {
    let dir = tempdir().expect("tempdir");
    let init_report = init(dir.path()).expect("init workspace");
    let mut empty = Store::open(&init_report.index_db).expect("open store");
    let projected = GraphProjection::from_store(
        &mut empty,
        &current_extractor_ids(),
        GraphLimits::default(),
        Duration::from_secs(5),
    )
    .expect("from_store on empty store");
    assert!(projected.is_none());
    drop(empty);

    fs::write(dir.path().join("main.rs"), "fn a() { b(); }\nfn b() {}\n").expect("write main.rs");
    index(dir.path(), &WalkLimits::default()).expect("index repo");
    let mut store = Store::open_existing(&init_report.index_db).expect("open existing store");
    let full = GraphProjection::from_store(
        &mut store,
        &current_extractor_ids(),
        GraphLimits::default(),
        Duration::from_secs(5),
    )
    .expect("from_store succeeds")
    .expect("published generation exists");
    assert_eq!(full.nodes().len(), 3);

    let node_capped = GraphProjection::from_store(
        &mut store,
        &current_extractor_ids(),
        GraphLimits {
            max_nodes: 1,
            ..GraphLimits::default()
        },
        Duration::from_secs(5),
    )
    .expect("from_store truncates nodes gracefully")
    .expect("published generation exists");
    assert_eq!(node_capped.nodes().len(), 1);
    assert!(node_capped.nodes_truncated());
    assert!(!node_capped.edges_truncated());

    let edge_capped = GraphProjection::from_store(
        &mut store,
        &current_extractor_ids(),
        GraphLimits {
            max_edges: 0,
            ..GraphLimits::default()
        },
        Duration::from_secs(5),
    )
    .expect("from_store truncates edges gracefully")
    .expect("published generation exists");
    assert_eq!(edge_capped.nodes().len(), 3);
    assert!(edge_capped.edges().is_empty());
    assert!(edge_capped.edges_truncated());

    let exact_edge_cap = GraphProjection::from_store(
        &mut store,
        &current_extractor_ids(),
        GraphLimits {
            max_edges: full.edges().len(),
            ..GraphLimits::default()
        },
        Duration::from_secs(5),
    )
    .expect("exact edge cap succeeds")
    .expect("published generation exists");
    assert_eq!(exact_edge_cap.edges().len(), full.edges().len());
    assert!(!exact_edge_cap.edges_truncated());

    let defines_only = GraphProjection::from_store(
        &mut store,
        &current_extractor_ids(),
        GraphLimits {
            max_edges: 2,
            ..GraphLimits::default()
        },
        Duration::from_secs(5),
    )
    .expect("partial edge cap succeeds")
    .expect("published generation exists");
    assert_eq!(defines_only.nodes().len(), 3);
    assert_eq!(defines_only.edges().len(), 2);
    assert!(defines_only.edges_truncated());
    assert!(
        defines_only
            .edges()
            .iter()
            .all(|edge| edge.kind == EdgeKind::Defines)
    );
}

fn varint(mut value: u64, out: &mut Vec<u8>) {
    while value >= 128 {
        out.push(u8::try_from(value & 127).expect("7 bits") | 128);
        value >>= 7;
    }
    out.push(u8::try_from(value).expect("7 bits"));
}

fn bytes_field(tag: u8, value: &[u8], out: &mut Vec<u8>) {
    out.push((tag << 3) | 2);
    varint(value.len() as u64, out);
    out.extend_from_slice(value);
}

fn int_field(tag: u8, value: u64, out: &mut Vec<u8>) {
    out.push(tag << 3);
    varint(value, out);
}

fn scip_occ(range: &[u32], enclosing: Option<&[u32]>, symbol: &str, roles: u64) -> Vec<u8> {
    let mut out = Vec::new();
    for &v in range {
        int_field(1, u64::from(v), &mut out);
    }
    bytes_field(2, symbol.as_bytes(), &mut out);
    if roles != 0 {
        int_field(3, roles, &mut out);
    }
    if let Some(enc) = enclosing {
        for &v in enc {
            int_field(7, u64::from(v), &mut out);
        }
    }
    out
}

fn build_scip_for_lib(src: &str) -> Vec<u8> {
    let line_offset = |needle: &str| -> (u32, u32) {
        src.lines()
            .enumerate()
            .find_map(|(line_idx, line)| {
                line.find(needle).map(|col| {
                    (
                        u32::try_from(line_idx).expect("line"),
                        u32::try_from(col).expect("col"),
                    )
                })
            })
            .expect("missing needle")
    };
    let (h_line, h_col) = line_offset("helper");
    let (c_line, c_col) = line_offset("caller()");
    let call_line = src
        .lines()
        .enumerate()
        .find(|(idx, line)| {
            *idx > usize::try_from(c_line).expect("idx") && line.contains("helper()")
        })
        .map(|(idx, _)| u32::try_from(idx).expect("line"))
        .expect("call line");
    let call_col = u32::try_from(
        src.lines()
            .nth(usize::try_from(call_line).expect("idx"))
            .expect("line")
            .find("helper")
            .expect("col"),
    )
    .expect("u32");

    let helper_sym = "rust-analyzer cargo app 0.1.0 helper().";
    let caller_sym = "rust-analyzer cargo app 0.1.0 caller().";
    let occs = [
        scip_occ(
            &[h_line, h_col, h_col + 6],
            Some(&[0, 0, 17]),
            helper_sym,
            1,
        ),
        scip_occ(
            &[c_line, c_col, c_col + 6],
            Some(&[c_line, 0, c_line + 3, 1]),
            caller_sym,
            1,
        ),
        scip_occ(&[call_line, call_col, call_col + 6], None, helper_sym, 0),
    ];
    let mut doc = Vec::new();
    bytes_field(1, b"src/lib.rs", &mut doc);
    for o in occs {
        bytes_field(2, &o, &mut doc);
    }
    bytes_field(4, b"rust", &mut doc);
    int_field(6, 1, &mut doc);

    let mut tool = Vec::new();
    bytes_field(1, b"rust-analyzer", &mut tool);
    bytes_field(2, b"1.100", &mut tool);
    let mut meta = Vec::new();
    bytes_field(2, &tool, &mut meta);
    int_field(4, 1, &mut meta);

    let mut out = Vec::new();
    bytes_field(1, &meta, &mut out);
    bytes_field(2, &doc, &mut out);
    out
}

#[test]
fn projects_packages_routes_tests_and_scip_verified_static_edges() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::create_dir_all(root.join("crates/core/src")).expect("create core");
    fs::create_dir_all(root.join("src")).expect("create src");
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\ncore = { path = \"crates/core\" }\nserde = \"1.0\"\n",
    )
    .expect("write Cargo.toml");
    fs::write(
        root.join("crates/core/Cargo.toml"),
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\n",
    )
    .expect("write core Cargo.toml");
    fs::write(root.join("crates/core/src/lib.rs"), "pub fn core_fn() {}\n")
        .expect("write core lib");
    let lib_src = "pub fn helper() {}\n\
                   pub fn unverified_callee() {}\n\
                   pub fn caller() {\n\
                       helper();\n\
                       unverified_callee();\n\
                   }\n\
                   #[test]\n\
                   fn test_caller() {\n\
                       caller();\n\
                   }\n";
    fs::write(root.join("src/lib.rs"), lib_src).expect("write lib.rs");
    fs::write(
        root.join("src/UsersController.cs"),
        "public class UsersController {\n  [HttpGet(\"/users\")]\n  public void List() {}\n}\n",
    )
    .expect("write controller");

    let init_report = init(root).expect("init");
    index(root, &WalkLimits::default()).expect("index");
    let scip_path = root.join("rust.scip");
    fs::write(&scip_path, build_scip_for_lib(lib_src)).expect("write scip");
    rhumbly_index::import_scip(root, &scip_path).expect("import scip");

    let mut store = Store::open_existing(&init_report.index_db).expect("open store");
    let graph = GraphProjection::from_workspace_store(
        root,
        &mut store,
        &current_extractor_ids(),
        GraphLimits::default(),
        Duration::from_secs(5),
    )
    .expect("from_workspace_store")
    .expect("published generation");

    assert!(
        graph
            .nodes()
            .values()
            .any(|n| n.kind == NodeKind::Package && n.name == "app")
    );
    assert!(
        graph
            .nodes()
            .values()
            .any(|n| n.kind == NodeKind::Package && n.name == "core")
    );
    assert!(
        graph
            .nodes()
            .values()
            .any(|n| n.kind == NodeKind::Package && n.name == "serde")
    );
    assert!(
        graph
            .nodes()
            .values()
            .any(|n| n.kind == NodeKind::Route && n.name == "/users")
    );
    assert!(graph.edges().iter().any(|e| {
        e.kind == EdgeKind::DependsOn
            && graph.node(&e.source).map(|n| n.name.as_str()) == Some("app")
            && graph.node(&e.target).map(|n| n.name.as_str()) == Some("core")
    }));
    assert!(graph.edges().iter().any(|e| {
        e.kind == EdgeKind::DependsOn
            && graph.node(&e.source).map(|n| n.name.as_str()) == Some("app")
            && graph.node(&e.target).map(|n| n.name.as_str()) == Some("serde")
    }));
    assert!(graph.edges().iter().any(|e| {
        e.kind == EdgeKind::ExposesRoute
            && graph.node(&e.target).map(|n| n.name.as_str()) == Some("/users")
    }));
    assert!(graph.edges().iter().any(|e| {
        e.kind == EdgeKind::Tests
            && graph.node(&e.source).map(|n| n.name.as_str()) == Some("test_caller")
            && graph.node(&e.target).map(|n| n.name.as_str()) == Some("caller")
    }));
    assert!(graph.edges().iter().any(|e| {
        e.kind == EdgeKind::Calls
            && e.certainty == Certainty::VerifiedStatic
            && graph.node(&e.source).map(|n| n.name.as_str()) == Some("caller")
            && graph.node(&e.target).map(|n| n.name.as_str()) == Some("helper")
    }));

    // Constrain edge limit right after Defines + SCIP VerifiedStatic so VerifiedStatic
    // is admitted ahead of candidate Tree-sitter Calls edges.
    let defines_count = graph
        .edges()
        .iter()
        .filter(|e| e.kind == EdgeKind::Defines)
        .count();
    let prioritized = GraphProjection::from_workspace_store(
        root,
        &mut store,
        &current_extractor_ids(),
        GraphLimits {
            max_edges: defines_count + 1,
            ..GraphLimits::default()
        },
        Duration::from_secs(5),
    )
    .expect("prioritized projection")
    .expect("published generation");
    assert!(prioritized.edges_truncated());
    assert!(
        prioritized
            .edges()
            .iter()
            .any(|e| e.kind == EdgeKind::Calls && e.certainty == Certainty::VerifiedStatic)
    );
    assert!(
        !prioritized
            .edges()
            .iter()
            .any(|e| e.kind == EdgeKind::Calls && e.certainty == Certainty::Candidate)
    );
}

fn sym_info(symbol: &str, rels: &[(&str, bool, bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    bytes_field(1, symbol.as_bytes(), &mut out);
    for &(target, is_impl, is_type_def) in rels {
        let mut rel = Vec::new();
        bytes_field(1, target.as_bytes(), &mut rel);
        if is_impl {
            int_field(3, 1, &mut rel);
        }
        if is_type_def {
            int_field(4, 1, &mut rel);
        }
        bytes_field(4, &rel, &mut out);
    }
    out
}

#[test]
fn scip_projection_distinguishes_calls_references_and_keeps_candidate_implementations() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    let src = "trait Worker {}\n\
               struct Impl;\n\
               fn target() {}\n\
               fn caller() {\n\
                   let _f = target;\n\
                   target();\n\
               }\n";
    fs::write(root.join("lib.rs"), src).expect("write lib.rs");
    let init_report = init(root).expect("init");
    index(root, &WalkLimits::default()).expect("index");

    let line_col = |line_idx: usize, needle: &str| -> u32 {
        u32::try_from(
            src.lines()
                .nth(line_idx)
                .expect("line")
                .find(needle)
                .expect("needle"),
        )
        .expect("u32")
    };
    let trait_sym = "rust-analyzer cargo pkg 0.1.0 Worker#";
    let impl_sym = "rust-analyzer cargo pkg 0.1.0 Impl#";
    let target_sym = "rust-analyzer cargo pkg 0.1.0 target().";
    let caller_sym = "rust-analyzer cargo pkg 0.1.0 caller().";

    let occs = [
        scip_occ(&[0, 6, 12], Some(&[0, 0, 15]), trait_sym, 1),
        scip_occ(&[1, 7, 11], Some(&[1, 0, 12]), impl_sym, 1),
        scip_occ(&[2, 3, 9], Some(&[2, 0, 14]), target_sym, 1),
        scip_occ(&[3, 3, 9], Some(&[3, 0, 6, 1]), caller_sym, 1),
        scip_occ(
            &[4, line_col(4, "target"), line_col(4, "target") + 6],
            None,
            target_sym,
            0,
        ),
        scip_occ(
            &[5, line_col(5, "target"), line_col(5, "target") + 6],
            None,
            target_sym,
            0,
        ),
    ];
    let syms = [sym_info(impl_sym, &[(trait_sym, true, false)])];
    let mut doc = Vec::new();
    bytes_field(1, b"lib.rs", &mut doc);
    for o in occs {
        bytes_field(2, &o, &mut doc);
    }
    for s in syms {
        bytes_field(3, &s, &mut doc);
    }
    bytes_field(4, b"rust", &mut doc);
    int_field(6, 1, &mut doc);

    let mut tool = Vec::new();
    bytes_field(1, b"rust-analyzer", &mut tool);
    bytes_field(2, b"1.100", &mut tool);
    let mut meta = Vec::new();
    bytes_field(2, &tool, &mut meta);
    int_field(4, 1, &mut meta);
    let mut payload = Vec::new();
    bytes_field(1, &meta, &mut payload);
    bytes_field(2, &doc, &mut payload);

    let scip_path = root.join("semantic.scip");
    fs::write(&scip_path, payload).expect("write scip");
    rhumbly_index::import_scip(root, &scip_path).expect("import scip");

    let mut store = Store::open_existing(&init_report.index_db).expect("open store");
    let graph = GraphProjection::from_workspace_store(
        root,
        &mut store,
        &current_extractor_ids(),
        GraphLimits::default(),
        Duration::from_secs(5),
    )
    .expect("project")
    .expect("snapshot");

    assert!(graph.edges().iter().any(|e| {
        e.kind == EdgeKind::Calls
            && e.certainty == Certainty::VerifiedStatic
            && graph.node(&e.source).map(|n| n.name.as_str()) == Some("caller")
            && graph.node(&e.target).map(|n| n.name.as_str()) == Some("target")
    }));
    assert!(graph.edges().iter().any(|e| {
        e.kind == EdgeKind::References
            && e.certainty == Certainty::VerifiedStatic
            && graph.node(&e.source).map(|n| n.name.as_str()) == Some("caller")
            && graph.node(&e.target).map(|n| n.name.as_str()) == Some("target")
    }));
    assert!(graph.edges().iter().any(|e| {
        e.kind == EdgeKind::Implements
            && e.certainty == Certainty::Candidate
            && graph.node(&e.source).map(|n| n.name.as_str()) == Some("Impl")
            && graph.node(&e.target).map(|n| n.name.as_str()) == Some("Worker")
    }));
}

#[test]
fn narrows_calls_by_receiver_type_and_qualifier_in_graph_projection() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::write(
        root.join("App.cs"),
        "public class Alpha { public void Run() {} }\n\
         public class Beta { public void Run() {} }\n\
         public class Runner {\n\
             public void Dispatch() {\n\
                 Alpha alpha = new Alpha();\n\
                 alpha.Run();\n\
             }\n\
         }\n",
    )
    .expect("write C# fixture");
    fs::write(
        root.join("lib.rs"),
        "struct Alpha;\nimpl Alpha { pub fn ping() {} }\n\
         struct Beta;\nimpl Beta { pub fn ping() {} }\n\
         pub fn dispatch() { Beta::ping(); }\n",
    )
    .expect("write Rust fixture");

    index(root, &WalkLimits::default()).expect("index");
    let state = read_published_calls(root, Duration::from_secs(5), |_, snapshot| {
        Ok(GraphProjection::from_snapshot(
            snapshot,
            GraphLimits::default(),
        ))
    })
    .expect("read calls");
    let graph = match state {
        PublishedState::Available { snapshot, .. } => snapshot.expect("graph"),
        other => unreachable!("expected snapshot, got {other:?}"),
    };

    let cs_calls: Vec<_> = graph
        .edges()
        .iter()
        .filter(|e| {
            e.kind == EdgeKind::Calls
                && graph.node(&e.source).map(|n| n.name.as_str()) == Some("Dispatch")
                && graph.node(&e.target).map(|n| n.name.as_str()) == Some("Run")
        })
        .collect();
    assert_eq!(cs_calls.len(), 1, "{cs_calls:?}");
    assert_eq!(
        graph
            .node(&cs_calls[0].target)
            .and_then(|n| n.qualified_name.as_deref()),
        Some("Alpha.Run")
    );
    assert_eq!(cs_calls[0].certainty, Certainty::Inferred);

    let rs_calls: Vec<_> = graph
        .edges()
        .iter()
        .filter(|e| {
            e.kind == EdgeKind::Calls
                && graph.node(&e.source).map(|n| n.name.as_str()) == Some("dispatch")
                && graph.node(&e.target).map(|n| n.name.as_str()) == Some("ping")
        })
        .collect();
    assert_eq!(rs_calls.len(), 1, "{rs_calls:?}");
    assert_eq!(
        graph
            .node(&rs_calls[0].target)
            .and_then(|n| n.qualified_name.as_deref()),
        Some("Beta.ping")
    );
    assert_eq!(rs_calls[0].certainty, Certainty::Inferred);
}

#[test]
fn php_static_calls_link_by_full_class_name_and_unknown_classes_do_not_link() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    fs::write(
        root.join("models.php"),
        "<?php\nnamespace App;\nclass Post { public static function find() {} }\n",
    )
    .expect("write PHP models");
    fs::write(
        root.join("entry.php"),
        "<?php\nuse App\\Post as Article;\nuse Vendor\\Post;\nuse Vendor\\Notice;\n\
         function written() { Article::find(); }\n\
         function outside() { Post::find(); }\n\
         function chosen($class) { $class::find(); }\n\
         function created($class) { (new $class)->find(); }\n\
         function returned() { Notice::make()->find(); }\n\
         function aliased() { Article::make()->find(); }\n\
         function shadowed() { Post::make()->find(); }\n\
         function untyped($value) { $value->find(); }\n",
    )
    .expect("write PHP calls");
    fs::write(
        root.join("shared.php"),
        "<?php\nnamespace One; class Node extends \\App\\Post {}\n\
         namespace Two; class Node {}\n\
         function shared() { \\Two\\Node::find(); }\n",
    )
    .expect("write PHP classes of one name");
    index(root, &WalkLimits::default()).expect("index");

    let state = read_published_calls(root, Duration::from_secs(5), |_, snapshot| {
        Ok(GraphProjection::from_snapshot(
            snapshot,
            GraphLimits::default(),
        ))
    })
    .expect("read calls");
    let PublishedState::Available { snapshot, .. } = state else {
        unreachable!("the index was published");
    };
    let graph = snapshot.expect("graph");
    let mut callers: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Calls)
        .filter_map(|edge| Some((graph.node(&edge.source)?.name.as_str(), edge.certainty)))
        .collect();
    callers.sort_unstable_by_key(|(name, _)| *name);

    assert_eq!(
        callers,
        [
            ("aliased", Certainty::Candidate),
            ("outside", Certainty::Candidate),
            ("untyped", Certainty::Candidate),
            ("written", Certainty::Inferred)
        ]
    );
}
