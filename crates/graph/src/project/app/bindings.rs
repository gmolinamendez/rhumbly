use super::{AppCategory, app, file_node_id};
use crate::{
    Edge, EdgeKind, Evidence, GraphBuilder, GraphError, GraphLimits, Node, NodeId, NodeKind,
};
use rhumbly_core::{ContentHash, language_for_path};
use rhumbly_store::FileRecord;

pub(super) fn add(
    file: &FileRecord,
    hash: ContentHash,
    limits: GraphLimits,
    builder: &mut GraphBuilder,
    fact: &app::AppFact,
) -> Result<(), GraphError> {
    let source = file_node_id(&file.path)?;
    if !builder.contains_node(&source) || builder.edges_truncated() {
        return Ok(());
    }
    let category = fact.category.as_str();
    let id = NodeId::new(format!(
        "svc:{}:{category}:{}:{}",
        file.path.as_str(),
        fact.byte_range.start(),
        fact.byte_range.end(),
    ))?;
    let target = fact
        .target
        .as_deref()
        .filter(|_| fact.category == AppCategory::DiRegistration);
    let attributes = [
        Some(("category", category)),
        target.map(|name| ("target", name)),
    ]
    .into_iter()
    .flatten()
    .take(limits.max_attributes_per_node)
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();
    let evidence = Evidence {
        path: file.path.clone(),
        file_hash: hash,
        byte_range: fact.byte_range,
        extractor: fact.adapter_id.to_owned(),
        certainty: fact.certainty,
    };
    let added = builder.try_add_node(Node {
        id: id.clone(),
        kind: NodeKind::Service,
        name: fact.name.clone(),
        qualified_name: Some(fact.name.clone()),
        language: language_for_path(&file.path),
        path: Some(file.path.clone()),
        file_hash: Some(hash),
        byte_range: Some(fact.byte_range),
        extractor: Some(fact.adapter_id.to_owned()),
        certainty: fact.certainty,
        attributes,
    })?;
    if added {
        builder.try_add_edge(Edge {
            source,
            target: id,
            kind: EdgeKind::Defines,
            certainty: fact.certainty,
            evidence: if limits.max_evidence_per_edge == 0 {
                Vec::new()
            } else {
                vec![evidence]
            },
            build_context: None,
        })?;
    }
    Ok(())
}
