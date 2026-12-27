use super::service_node_id;
use crate::{
    Edge, EdgeKind, Evidence, GraphBuilder, GraphError, GraphLimits, Node, NodeId, NodeKind,
};
use rhumbly_adapters::application::{AppCategory, AppFact};
use rhumbly_core::ContentHash;
use rhumbly_store::FileRecord;
use std::collections::BTreeMap;

pub(super) fn add_fact(
    file: &FileRecord,
    hash: ContentHash,
    file_id: &NodeId,
    limits: GraphLimits,
    builder: &mut GraphBuilder,
    edges: &mut Vec<Edge>,
    fact: &AppFact,
) -> Result<(), GraphError> {
    let category = fact.category.as_str();
    let workflow = matches!(
        fact.category,
        AppCategory::CiJob | AppCategory::CiTrigger | AppCategory::CiAction
    );
    let source = if workflow {
        let id = infrastructure_id(file, "ci_workflow", "")?;
        let name = file.path.as_str();
        if !builder.contains_node(&id) {
            let node =
                infrastructure_node(file, hash, fact, limits, id.clone(), ("ci_workflow", name));
            if !builder.try_add_node(node)? {
                return Ok(());
            }
            queue_edge(
                edges,
                limits,
                file_id.clone(),
                id.clone(),
                EdgeKind::Defines,
                fact_evidence(file, hash, fact),
            );
        }
        id
    } else {
        fact.target
            .as_deref()
            .map(|service| service_node_id(&file.path, service))
            .transpose()?
            .filter(|id| builder.contains_node(id))
            .unwrap_or_else(|| file_id.clone())
    };
    let variant = format!(
        "{}:{}:{}",
        fact.byte_range.start(),
        fact.byte_range.end(),
        fact.name
    );
    let target = infrastructure_id(file, category, &variant)?;
    let kind = match fact.category {
        AppCategory::ContainerImage => EdgeKind::DependsOn,
        _ => EdgeKind::Defines,
    };
    if builder.try_add_node(infrastructure_node(
        file,
        hash,
        fact,
        limits,
        target.clone(),
        (category, &fact.name),
    ))? && builder.contains_node(&source)
    {
        queue_edge(
            edges,
            limits,
            source,
            target,
            kind,
            fact_evidence(file, hash, fact),
        );
    }
    Ok(())
}

fn fact_evidence(file: &FileRecord, hash: ContentHash, fact: &AppFact) -> Evidence {
    Evidence {
        path: file.path.clone(),
        file_hash: hash,
        byte_range: fact.byte_range,
        extractor: fact.adapter_id.to_owned(),
        certainty: fact.certainty,
    }
}

fn queue_edge(
    edges: &mut Vec<Edge>,
    limits: GraphLimits,
    source: NodeId,
    target: NodeId,
    kind: EdgeKind,
    evidence: Evidence,
) {
    // Keep one excess edge so the builder can report truncation.
    if edges.len() <= limits.max_edges {
        edges.push(Edge {
            source,
            target,
            kind,
            certainty: evidence.certainty,
            evidence: vec![evidence],
            build_context: None,
        });
    }
}

fn infrastructure_id(
    file: &FileRecord,
    category: &str,
    variant: &str,
) -> Result<NodeId, GraphError> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(file.path.as_str().as_bytes());
    hasher.update(b"\0");
    hasher.update(variant.as_bytes());
    NodeId::new(format!("infra:{category}:{}", hasher.finalize().to_hex()))
}

fn infrastructure_node(
    file: &FileRecord,
    hash: ContentHash,
    fact: &AppFact,
    limits: GraphLimits,
    id: NodeId,
    (category, name): (&str, &str),
) -> Node {
    let mut attributes = BTreeMap::new();
    if limits.max_attributes_per_node > 0 {
        attributes.insert("app_category".to_owned(), category.to_owned());
    }
    Node {
        id,
        kind: NodeKind::Infrastructure,
        name: name.to_owned(),
        qualified_name: Some(format!("{category}:{name}")),
        language: None,
        path: Some(file.path.clone()),
        file_hash: Some(hash),
        byte_range: Some(fact.byte_range),
        extractor: Some(fact.adapter_id.to_owned()),
        certainty: fact.certainty,
        attributes,
    }
}
