#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]

use rhumbly_core::Certainty;
use rhumbly_graph::{EdgeKind, GraphLimits, GraphProjection, NodeKind};
use rhumbly_index::{WalkLimits, current_extractor_ids, index, init};
use rhumbly_store::Store;
use std::{error::Error, fs, path::Path, time::Duration};
use tempfile::tempdir;

fn project(root: &Path, limits: GraphLimits) -> Result<GraphProjection, Box<dyn Error>> {
    let init = init(root)?;
    index(root, &WalkLimits::default())?;
    let mut store = Store::open_existing(&init.index_db)?;
    GraphProjection::from_workspace_store(
        root,
        &mut store,
        &current_extractor_ids(),
        limits,
        Duration::from_secs(5),
    )?
    .ok_or_else(|| "no published generation".into())
}

#[test]
fn inherits_the_nearest_matching_base_method_as_candidate() -> Result<(), Box<dyn Error>> {
    let dir = tempdir()?;
    fs::write(
        dir.path().join("Services.cs"),
        r"
        class Grandparent { public void Run() {} }
        class Parent : Grandparent {}
        class Child : Parent {}
        class Override : Parent { public new void Run() {} }
        class Other { public void Run() {} }
        class Caller {
            public void Start(Child service) { service.Run(); }
            public void Stop(Override service) { service.Run(); }
        }
    ",
    )?;
    let graph = project(dir.path(), GraphLimits::default())?;
    let calls = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Calls);
    let targets: Vec<_> = calls
        .filter_map(|edge| {
            Some((
                graph.node(&edge.source)?.name.as_str(),
                graph.node(&edge.target)?.qualified_name.as_deref()?,
                edge.certainty,
            ))
        })
        .collect();
    assert!(targets.contains(&("Start", "Grandparent.Run", Certainty::Candidate)));
    assert!(
        targets
            .iter()
            .any(|(source, target, _)| *source == "Stop" && *target == "Override.Run")
    );
    assert_eq!(targets.len(), 2, "{targets:?}");
    Ok(())
}

#[test]
fn projects_docker_and_ci_hosts_with_grounded_infrastructure() -> Result<(), Box<dyn Error>> {
    let dir = tempdir()?;
    fs::create_dir_all(dir.path().join(".github/workflows"))?;
    fs::write(
        dir.path().join("Dockerfile"),
        "FROM alpine:3.21\nEXPOSE 8080\n",
    )?;
    fs::write(
        dir.path().join(".github/workflows/ci.yml"),
        "on: push\njobs:\n  check:\n    runs-on: ubuntu-latest\n",
    )?;

    let graph = project(dir.path(), GraphLimits::default())?;
    for (category, name, source) in [
        ("container_image", "alpine:3.21", "Dockerfile"),
        ("port", "8080", "Dockerfile"),
        ("ci_workflow", ".github/workflows/ci.yml", "ci.yml"),
        ("ci_job", "check", ".github/workflows/ci.yml"),
    ] {
        assert!(
            graph.edges().iter().any(|edge| {
                graph
                    .node(&edge.source)
                    .is_some_and(|node| node.name == source)
                    && graph.node(&edge.target).is_some_and(|node| {
                        node.kind == NodeKind::Infrastructure
                            && node.name == name
                            && node
                                .attributes
                                .get("app_category")
                                .is_some_and(|value| value == category)
                    })
                    && edge.certainty == Certainty::Explicit
                    && edge
                        .evidence
                        .iter()
                        .any(|evidence| !evidence.byte_range.is_empty())
            }),
            "{category}: {name}"
        );
    }
    let limited = project(
        dir.path(),
        GraphLimits {
            max_edges: 1,
            ..GraphLimits::default()
        },
    )?;
    assert_eq!(limited.edges().len(), 1);
    assert!(limited.edges_truncated());
    Ok(())
}

#[test]
fn method_values_become_references_only_on_their_written_type() -> Result<(), Box<dyn Error>> {
    let dir = tempdir()?;
    fs::write(
        dir.path().join("Routes.cs"),
        r#"
        static class Login { public static void Handle() {} }
        static class Logout { public static void Handle() {} }
        class Routes {
            static void Own() {}
            void Map(App app) {
                app.MapPost("/login", Login.Handle);
                app.MapGet("/own", Own);
                app.MapGet("/other", Elsewhere.Handle);
            }
        }
    "#,
    )?;
    let graph = project(dir.path(), GraphLimits::default())?;
    let mut targets: Vec<_> = graph
        .edges()
        .iter()
        .filter(|edge| edge.kind == EdgeKind::References)
        .filter_map(|edge| {
            Some((
                graph.node(&edge.source)?.name.as_str(),
                graph.node(&edge.target)?.qualified_name.as_deref()?,
                edge.certainty,
            ))
        })
        .collect();
    targets.sort_unstable();
    assert_eq!(
        targets,
        [
            ("Map", "Login.Handle", Certainty::Candidate),
            ("Map", "Routes.Own", Certainty::Candidate),
        ]
    );
    Ok(())
}

#[test]
fn route_nodes_join_groups_passed_from_another_file() -> Result<(), Box<dyn Error>> {
    let dir = tempdir()?;
    fs::write(
        dir.path().join("Program.cs"),
        "var app = builder.Build(); app.MapGroup(\"/v1\").MapItems();",
    )?;
    fs::write(
        dir.path().join("Items.cs"),
        r#"static class Items {
            public static void MapItems(this IEndpointRouteBuilder e) { e.MapGroup("/items").MapGet("/", Go); }
        }"#,
    )?;
    // A generated file that is too large to parse neither blocks the join nor marks the graph stale.
    fs::write(
        dir.path().join("Snapshot.cs"),
        format!("class Snapshot {{ }}\n{}", "// generated\n".repeat(90_000)),
    )?;
    let graph = project(dir.path(), GraphLimits::default())?;
    assert!(!graph.has_stale_extras());
    let routes: Vec<_> = graph
        .nodes()
        .values()
        .filter(|node| node.kind == NodeKind::Route)
        .map(|node| (node.name.as_str(), node.certainty))
        .collect();
    assert_eq!(routes, [("/v1/items/", Certainty::Inferred)]);
    Ok(())
}
