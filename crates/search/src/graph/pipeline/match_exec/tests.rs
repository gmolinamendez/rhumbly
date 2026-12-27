use super::*;
use crate::query::Pattern;
use rhumbly_core::Certainty;
use rhumbly_graph::{GraphBuilder, GraphLimits};
use std::time::Duration;

#[test]
fn match_expansion_cap_counts_rows_discarded_by_where() -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = GraphBuilder::new(GraphLimits::default());
    builder.add_node(GraphNode {
        id: NodeId::new("present")?,
        name: "present".to_owned(),
        kind: NodeKind::File,
        qualified_name: None,
        language: None,
        path: None,
        file_hash: None,
        byte_range: None,
        extractor: None,
        certainty: Certainty::Explicit,
        attributes: BTreeMap::new(),
    })?;
    let graph = builder.build();
    let mut reasons = BTreeSet::new();
    let mut timed_out = false;
    let mut ctx = MatchContext {
        graph: &graph,
        verified_paths: &BTreeSet::new(),
        revision: None,
        deadline: Deadline::after(Duration::from_secs(5)),
        row_cap: 2,
        expansions_left: Some(8),
        reasons: &mut reasons,
        timed_out: &mut timed_out,
    };
    let pattern = Pattern::parse("MATCH (a), (b) WHERE b.name = 'absent' RETURN a.name")?;
    let [stage] = pattern.stages.as_slice() else {
        return Err(std::io::Error::other("expected one match stage").into());
    };
    let rows = run_match_stage(&mut ctx, vec![PipelineRow::default(); 3], stage);
    assert!(rows.is_empty());
    assert_eq!(reasons, BTreeSet::from(["row_cap"]));
    assert!(!timed_out);
    Ok(())
}
