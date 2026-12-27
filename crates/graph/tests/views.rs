#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

mod common;

use common::{edge, id, node};
use rhumbly_core::Certainty;
use rhumbly_graph::{
    Direction, Edge, EdgeKind, GraphBuilder, GraphError, GraphFilter, GraphLimits, GraphProjection,
    MAX_NODE_ID_BYTES, NodeId,
};

fn call(source: usize, target: usize) -> Edge {
    edge(source, target, EdgeKind::Calls, Certainty::Candidate, 0)
}

fn projection(edges: impl IntoIterator<Item = Edge>) -> GraphProjection {
    let mut builder = GraphBuilder::new(GraphLimits::default());
    for index in (0..5).rev() {
        builder.add_node(node(index)).expect("node fits");
    }
    for edge in edges {
        builder.add_edge(edge).expect("edge fits");
    }
    builder.build()
}

#[test]
fn preserves_distinct_relationships_and_conflicting_evidence() {
    let explicit = edge(0, 1, EdgeKind::Calls, Certainty::Explicit, 4);
    let verified = edge(0, 1, EdgeKind::Calls, Certainty::VerifiedStatic, 4);
    let candidate = call(0, 1);
    let other_site = edge(0, 1, EdgeKind::Calls, Certainty::Candidate, 8);
    let reference = edge(0, 1, EdgeKind::References, Certainty::Explicit, 3);
    let expected = [explicit, candidate, other_site, reference, verified];
    let graph = projection(expected.clone());
    assert_eq!(graph.edges().len(), expected.len());
    for edge in expected {
        assert!(graph.edges().contains(&edge));
    }
    let filter = GraphFilter {
        min_certainty: Some(Certainty::VerifiedStatic),
        ..GraphFilter::default()
    };
    let paths = graph.shortest_paths(&id(0), &id(1), 1, 10, &filter);
    assert_eq!(paths.paths.len(), 1);
    assert_eq!(paths.paths[0][0].certainty, Certainty::VerifiedStatic);
}

#[test]
fn rejects_items_that_exceed_builder_limits() {
    let mut builder = GraphBuilder::new(GraphLimits {
        max_nodes: 1,
        max_edges: 1,
        max_evidence_per_edge: 1,
        max_attributes_per_node: 0,
        ..GraphLimits::default()
    });
    let mut attributed = node(0);
    attributed
        .attributes
        .insert("key".to_owned(), "value".to_owned());
    assert!(matches!(
        builder.add_node(attributed),
        Err(GraphError::LimitExceeded { .. })
    ));
    builder.add_node(node(0)).expect("one node fits");
    assert!(matches!(
        builder.add_node(node(1)),
        Err(GraphError::LimitExceeded { .. })
    ));
    let mut multiple = call(0, 0);
    multiple.evidence.extend(multiple.evidence.clone());
    multiple.evidence[1].byte_range = rhumbly_core::ByteRange::new(1, 2).expect("range");
    assert!(matches!(
        builder.add_edge(multiple),
        Err(GraphError::LimitExceeded { .. })
    ));
    builder.add_edge(call(0, 0)).expect("one edge fits");
    assert!(matches!(
        builder.add_edge(edge(0, 0, EdgeKind::References, Certainty::Explicit, 0)),
        Err(GraphError::LimitExceeded { .. })
    ));
}

#[test]
fn neighborhood_uses_breadth_first_order_and_reports_node_cap() {
    let graph = projection([call(0, 2), call(0, 1), call(1, 3), call(4, 0)]);
    let filter = GraphFilter::default();
    let capped = graph.neighborhood(&id(0), Direction::Outbound, 2, 3, &filter);
    let order: Vec<_> = capped
        .nodes
        .iter()
        .map(|entry| (entry.node.id.clone(), entry.depth))
        .collect();
    assert_eq!(order, [(id(0), 0), (id(1), 1), (id(2), 1)]);
    assert!(capped.truncated);
    let inbound = graph.neighborhood(&id(0), Direction::Inbound, 2, 5, &filter);
    assert_eq!(
        inbound
            .nodes
            .iter()
            .map(|entry| &entry.node.id)
            .collect::<Vec<_>>(),
        [&id(0), &id(4)]
    );
    let both = graph.neighborhood(&id(0), Direction::Both, 1, 5, &filter);
    assert_eq!(both.nodes.len(), 4);
    assert!(both.nodes.iter().all(|entry| entry.depth <= 1));
}

#[test]
fn shortest_paths_keep_parallel_edges_and_cap_equal_length_routes() {
    let graph = projection([
        call(0, 1),
        call(0, 2),
        call(1, 3),
        call(2, 3),
        call(1, 2),
        edge(0, 1, EdgeKind::Calls, Certainty::Candidate, 5),
    ]);
    let filter = GraphFilter::default();
    assert!(
        graph
            .shortest_paths(&id(0), &id(3), 1, 10, &filter)
            .paths
            .is_empty()
    );
    let all = graph.shortest_paths(&id(0), &id(3), 3, 3, &filter);
    assert_eq!(all.paths.len(), 3);
    assert!(!all.truncated);
    assert!(all.paths.iter().all(|path| path.len() == 2));
    let limited = graph.shortest_paths(&id(0), &id(3), 3, 1, &filter);
    assert_eq!(limited.paths, all.paths[..1]);
    assert!(limited.truncated);
    assert_ne!(all.paths[0][0].evidence, all.paths[1][0].evidence);
}

#[test]
fn cycles_are_elementary_and_deduplicated_by_vertex_sequence() {
    let graph = projection([
        call(0, 0),
        call(0, 1),
        call(1, 0),
        call(1, 2),
        call(2, 0),
        call(2, 3),
        edge(0, 1, EdgeKind::Calls, Certainty::Candidate, 5),
    ]);
    let filter = GraphFilter::default();
    let cycles = graph.find_cycles(10, 3, &filter);
    let (n0, n1, n2) = (id(0), id(1), id(2));
    let expected = [vec![&n0], vec![&n0, &n1], vec![&n0, &n1, &n2]];
    assert_eq!(cycles.cycles.len(), expected.len());
    for cycle in expected {
        assert!(cycles.cycles.contains(&cycle));
    }
    assert!(!cycles.truncated);
    assert_eq!(graph.find_cycles(10, 1, &filter).cycles, vec![vec![&id(0)]]);
    let capped = graph.find_cycles(1, 3, &filter);
    assert_eq!(capped.cycles.len(), 1);
    assert!(capped.truncated);
}

#[test]
fn aggregation_keeps_edge_kind_counts_and_uses_path_component_filters() {
    let graph = projection([
        call(0, 2),
        call(1, 2),
        edge(0, 3, EdgeKind::Calls, Certainty::Explicit, 1),
    ]);
    let view = graph.aggregate_by_prefix(1, &GraphFilter::default());
    assert_eq!(view.clusters["source"], 2);
    assert_eq!(view.clusters["target"], 3);
    assert_eq!(view.edges.len(), 1);
    let edge = &view.edges[0];
    assert_eq!(
        (
            edge.source.as_str(),
            edge.target.as_str(),
            edge.kind,
            edge.count
        ),
        ("source", "target", EdgeKind::Calls, 3)
    );
    assert_eq!(edge.certainty[&Certainty::Candidate], 2);
    assert_eq!(edge.certainty[&Certainty::Explicit], 1);
    let filter = GraphFilter {
        path_prefix: Some("sour".parse().expect("prefix")),
        ..GraphFilter::default()
    };
    assert!(graph.aggregate_by_prefix(1, &filter).clusters.is_empty());
}

#[test]
fn validates_node_ids_and_builder_integrity() {
    assert!(matches!(NodeId::new(""), Err(GraphError::InvalidNodeId)));
    assert!(matches!(
        NodeId::new("bad\0id"),
        Err(GraphError::InvalidNodeId)
    ));
    assert!(matches!(
        NodeId::new("bad\nid"),
        Err(GraphError::InvalidNodeId)
    ));
    assert!(matches!(
        NodeId::new("x".repeat(MAX_NODE_ID_BYTES + 1)),
        Err(GraphError::InvalidNodeId)
    ));
    assert!(NodeId::new("x".repeat(MAX_NODE_ID_BYTES)).is_ok());

    let mut builder = GraphBuilder::new(GraphLimits::default());
    builder.add_node(node(0)).expect("first node");
    assert!(matches!(
        builder.add_node(node(0)),
        Err(GraphError::DuplicateNode(_))
    ));
    assert!(matches!(
        builder.add_edge(call(0, 1)),
        Err(GraphError::MissingEndpoint(_))
    ));
}

#[test]
fn queries_handle_missing_filtered_and_zero_cap_bounds() {
    let graph = projection([call(0, 1), call(1, 2)]);
    let missing = NodeId::new("missing").expect("valid id");
    let filter = GraphFilter::default();

    let missing_nb = graph.neighborhood(&missing, Direction::Both, 3, 10, &filter);
    assert!(missing_nb.nodes.is_empty() && !missing_nb.truncated);

    let zero_nb = graph.neighborhood(&id(0), Direction::Outbound, 3, 0, &filter);
    assert!(zero_nb.nodes.is_empty() && zero_nb.truncated);

    let self_path = graph.shortest_paths(&id(0), &id(0), 0, 5, &filter);
    assert_eq!(self_path.paths, vec![Vec::<&Edge>::new()]);
    assert!(!self_path.truncated);

    let zero_path = graph.shortest_paths(&id(0), &id(2), 3, 0, &filter);
    assert!(zero_path.paths.is_empty() && zero_path.truncated);

    let missing_path = graph.shortest_paths(&id(0), &missing, 3, 5, &filter);
    assert!(missing_path.paths.is_empty() && !missing_path.truncated);

    let zero_cycles = graph.find_cycles(0, 3, &filter);
    assert!(zero_cycles.cycles.is_empty() && !zero_cycles.truncated);

    let cyclic = projection([call(0, 1), call(1, 0)]);
    let capped_zero_cycles = cyclic.find_cycles(0, 3, &filter);
    assert!(capped_zero_cycles.cycles.is_empty() && capped_zero_cycles.truncated);
    assert!(cyclic.find_cycles(5, 0, &filter).cycles.is_empty());
}

#[test]
fn try_add_node_truncates_gracefully_and_accepts_existing_ids() {
    let mut builder = GraphBuilder::new(GraphLimits {
        max_nodes: 2,
        max_attributes_per_node: 0,
        ..GraphLimits::default()
    });
    assert!(builder.try_add_node(node(0)).expect("adds first node"));
    assert!(
        builder
            .try_add_node(node(0))
            .expect("existing id returns true")
    );
    assert!(builder.try_add_node(node(1)).expect("adds second node"));
    assert!(
        builder
            .try_add_node(node(1))
            .expect("existing id at cap returns true")
    );
    assert!(
        !builder
            .try_add_node(node(2))
            .expect("capped node returns false")
    );

    let mut invalid = node(3);
    invalid.attributes.insert("k".to_owned(), "v".to_owned());
    let mut attr_builder = GraphBuilder::new(GraphLimits {
        max_nodes: 2,
        max_attributes_per_node: 0,
        ..GraphLimits::default()
    });
    assert!(matches!(
        attr_builder.try_add_node(invalid),
        Err(GraphError::LimitExceeded {
            resource: "attributes per node",
            limit: 0
        })
    ));

    let graph = builder.build();
    assert_eq!(graph.nodes().len(), 2);
    assert!(graph.nodes_truncated());
    assert!(!graph.edges_truncated());
}
