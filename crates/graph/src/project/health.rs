use super::{SymbolEntry, WorkspaceExtras};
use crate::{Evidence, GraphBuilder, GraphLimits};
use rhumbly_adapters::TestMarkers;
use rhumbly_core::{Certainty, ContentHash};
use rhumbly_store::FileRecord;

pub(super) fn collect(
    file: &FileRecord,
    hash: ContentHash,
    syntax: &TestMarkers<'_>,
    symbols: &[&SymbolEntry],
    limits: GraphLimits,
    builder: &mut GraphBuilder,
    extras: &mut WorkspaceExtras,
) {
    for symbol in symbols {
        if symbol
            .range
            .is_some_and(|range| syntax.private_function(range))
            && let Some(node) = builder.node_mut(&symbol.id)
            && node.attributes.len() < limits.max_attributes_per_node
        {
            node.attributes
                .insert("private_function".into(), "true".into());
        }
    }
    for (byte_range, name) in syntax.unused_imports() {
        if extras.unused_imports.len() >= limits.max_edges {
            extras.imports_truncated = true;
            break;
        }
        extras.unused_imports.push((
            Evidence {
                path: file.path.clone(),
                file_hash: hash,
                byte_range,
                extractor: "rust_tree_sitter_import_usage_v1".into(),
                certainty: Certainty::Candidate,
            },
            name,
        ));
    }
}
