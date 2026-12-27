#![forbid(unsafe_code)]
#![allow(clippy::expect_used)]

mod common;

use common::{edge, id, node};
use proptest::{prelude::*, test_runner::RngSeed};
use rhumbly_core::Certainty;
use rhumbly_graph::{
    Direction, EdgeKind, GraphBuilder, GraphFilter, GraphLimits, GraphProjection, NodeId,
};
use std::collections::BTreeSet;

const NODE_COUNT: usize = 6;
const UNREACHABLE: usize = NODE_COUNT + 1;

fn generated_graph(links: &[(usize, usize)], reverse: bool) -> GraphProjection {
    let mut builder = GraphBuilder::new(GraphLimits::default());
    let ordered = |index, count| if reverse { count - 1 - index } else { index };
    for index in 0..NODE_COUNT {
        builder
            .add_node(node(ordered(index, NODE_COUNT)))
            .expect("node");
    }
    for index in 0..links.len() {
        let position = ordered(index, links.len());
        let (source, target) = links[position];
        builder
            .add_edge(edge(
                source,
                target,
                EdgeKind::Calls,
                Certainty::Candidate,
                position as u64,
            ))
            .expect("edge");
    }
    builder.build()
}

fn distance_matrix(links: &[(usize, usize)]) -> [[usize; NODE_COUNT]; NODE_COUNT] {
    let mut distances = [[UNREACHABLE; NODE_COUNT]; NODE_COUNT];
    for &(source, target) in links {
        distances[source][target] = 1;
    }
    for (index, row) in distances.iter_mut().enumerate() {
        row[index] = 0;
    }
    for via in 0..NODE_COUNT {
        for source in 0..NODE_COUNT {
            for target in 0..NODE_COUNT {
                distances[source][target] =
                    distances[source][target].min(distances[source][via] + distances[via][target]);
            }
        }
    }
    distances
}

fn arbitrary_links() -> impl Strategy<Value = Vec<(usize, usize)>> {
    proptest::collection::vec((0..NODE_COUNT, 0..NODE_COUNT), 0..85)
}

proptest! {
    #![proptest_config(ProptestConfig {
        rng_seed: RngSeed::Fixed(1),
        ..ProptestConfig::with_cases(96)
    })]

    #[test]
    fn canonical_views_are_independent_of_insertion_order(
        links in arbitrary_links(), max_depth in 0..8usize, max_items in 0..8usize,
    ) {
        let left = generated_graph(&links, false);
        let right = generated_graph(&links, true);
        let filter = GraphFilter::default();
        prop_assert_eq!(left.nodes(), right.nodes());
        prop_assert_eq!(left.edges(), right.edges());
        prop_assert_eq!(
            left.neighborhood(&id(0), Direction::Both, max_depth, max_items, &filter),
            right.neighborhood(&id(0), Direction::Both, max_depth, max_items, &filter));
        prop_assert_eq!(
            left.shortest_paths(&id(0), &id(5), max_depth, max_items, &filter),
            right.shortest_paths(&id(0), &id(5), max_depth, max_items, &filter));
        prop_assert_eq!(
            left.find_cycles(max_items, max_depth, &filter),
            right.find_cycles(max_items, max_depth, &filter));
        prop_assert_eq!(
            left.aggregate_by_prefix(max_depth, &filter),
            right.aggregate_by_prefix(max_depth, &filter));
    }

    #[test]
    fn bounded_queries_return_reachable_nodes_shortest_paths_and_elementary_cycles(
        links in arbitrary_links(), max_depth in 0..8usize, max_items in 0..8usize,
    ) {
        let graph = generated_graph(&links, false);
        let filter = GraphFilter::default();
        let distances = distance_matrix(&links);
        let near = graph.neighborhood(&id(0), Direction::Outbound, max_depth, max_items, &filter);
        let expected = distances[0].iter().filter(|&&distance| distance < UNREACHABLE && distance <= max_depth).count();
        prop_assert_eq!(near.nodes.len(), expected.min(max_items));
        let ids: Vec<_> = (0..NODE_COUNT).map(id).collect();
        for entry in near.nodes {
            let index = ids.iter().position(|id| id == &entry.node.id).expect("known vertex");
            prop_assert_eq!(entry.depth, distances[0][index]);
            prop_assert!(entry.depth <= max_depth);
        }
        let shortest = distances[0][5];
        let paths = graph.shortest_paths(&id(0), &id(5), max_depth, max_items, &filter);
        prop_assert!(paths.paths.len() <= max_items);
        prop_assert_eq!(paths.paths.is_empty(), max_items == 0 || shortest == UNREACHABLE || shortest > max_depth);
        for path in paths.paths {
            prop_assert_eq!(path.len(), shortest);
            prop_assert_eq!(path.first().map(|edge| &edge.source), Some(&ids[0]));
            prop_assert_eq!(path.last().map(|edge| &edge.target), Some(&ids[5]));
            prop_assert!(path.windows(2).all(|pair| pair[0].target == pair[1].source));
        }
        let cycles = graph.find_cycles(max_items, max_depth, &filter);
        prop_assert!(cycles.cycles.len() <= max_items);
        for cycle in cycles.cycles {
            prop_assert!(!cycle.is_empty() && cycle.len() <= max_depth);
            prop_assert_eq!(cycle.iter().copied().collect::<BTreeSet<_>>().len(), cycle.len());
            for (&source, &target) in cycle.iter().zip(cycle.iter().cycle().skip(1)) {
                prop_assert!(graph.edges().iter().any(|edge| &edge.source == source && &edge.target == target));
            }
        }
    }

    #[test]
    fn node_id_validation_never_panics_on_arbitrary_input(raw in "\\PC*") {
        let result = NodeId::new(raw.clone());
        let expected_ok = !raw.is_empty()
            && raw.len() <= rhumbly_graph::MAX_NODE_ID_BYTES
            && !raw.contains('\0')
            && !raw.chars().any(char::is_control);
        prop_assert_eq!(result.is_ok(), expected_ok);
    }
}
