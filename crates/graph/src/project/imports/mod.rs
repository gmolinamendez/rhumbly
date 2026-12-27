mod resolve;
pub use resolve::rust_import_file;

use super::nodes::{external_package_node_id, file_node_id};
use crate::{Edge, EdgeKind, Evidence, GraphBuilder, GraphError, GraphLimits, Node, NodeKind};
use rhumbly_store::{CallSnapshot, StoredImport};

pub(super) fn project(
    snapshot: &CallSnapshot<'_>,
    limits: GraphLimits,
    builder: &mut GraphBuilder,
) -> Result<(), GraphError> {
    let limit = limits.max_edges.saturating_mul(2).clamp(1, 1_000_000);
    snapshot.visit_imports(limit, |import| {
        let source = file_node_id(&import.path)?;
        if !builder.contains_node(&source) {
            // The importing file was not projected (node cap); skip this edge only.
            return Ok(true);
        }
        if builder.edges_truncated() {
            return Ok(false);
        }
        let target = match resolve::local(&import, builder)? {
            Some(target) => target,
            // An in-repository spelling that did not resolve is not a package; drop it.
            None if resolve::is_local_spelling(&import) => return Ok(true),
            None => {
                let Some(target) = external(&import, builder)? else {
                    // No room for a new package node; local and known targets may still fit.
                    return Ok(true);
                };
                target
            }
        };
        let evidence = Evidence {
            path: import.path,
            file_hash: import.file_hash,
            byte_range: import.range,
            extractor: import.extractor,
            certainty: import.certainty,
        };
        builder.try_add_edge(Edge {
            source,
            target,
            kind: EdgeKind::Imports,
            certainty: import.certainty,
            evidence: if limits.max_evidence_per_edge == 0 {
                Vec::new()
            } else {
                vec![evidence]
            },
            build_context: None,
        })
    })
}

fn external(
    import: &StoredImport,
    builder: &mut GraphBuilder,
) -> Result<Option<crate::NodeId>, GraphError> {
    let identity =
        blake3::hash(format!("{}\0{}", import.language.as_str(), import.target).as_bytes())
            .to_hex();
    let id = external_package_node_id(import.language.as_str(), identity.as_str())?;
    let added = builder.try_add_node(Node {
        id: id.clone(),
        kind: NodeKind::Package,
        name: import.target.clone(),
        qualified_name: Some(import.target.clone()),
        language: Some(import.language),
        path: Some(import.path.clone()),
        file_hash: Some(import.file_hash),
        byte_range: Some(import.range),
        extractor: Some(import.extractor.clone()),
        certainty: import.certainty,
        attributes: Default::default(),
    })?;
    Ok(added.then_some(id))
}
