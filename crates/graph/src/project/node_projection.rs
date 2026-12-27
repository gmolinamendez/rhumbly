use super::{
    DependencyTrees, GraphError, GraphLimits, GraphProjection, ProjectionState, copy_generation,
    file_node, file_node_id, language_for_path, qualified_name, symbol_node, symbol_node_id,
};
use rhumbly_store::CallSnapshot;

impl GraphProjection {
    /// Builds the file and definition nodes used by node-only queries.
    pub fn file_and_symbol_nodes(
        snapshot: &CallSnapshot<'_>,
        limits: GraphLimits,
    ) -> Result<Self, GraphError> {
        let mut state = ProjectionState::new(limits);
        let dependencies = DependencyTrees::find(&snapshot.files, limits.include_dependency_trees);
        for file in snapshot
            .files
            .iter()
            .filter(|file| dependencies.includes(&file.path))
        {
            let file_id = file_node_id(&file.path)?;
            if !state
                .builder
                .try_add_node(file_node(file_id, file, limits))?
            {
                break;
            }
            if file.content_hash.is_some()
                && let Some(language) = language_for_path(&file.path)
            {
                let scan = snapshot.file_definitions(
                    &file.path,
                    language,
                    limits.max_nodes.saturating_add(1),
                )?;
                for definition in scan.definitions {
                    let id = symbol_node_id(
                        &definition.symbol.path,
                        &definition.symbol.extractor,
                        definition.ordinal,
                    )?;
                    let qualified = qualified_name(&definition);
                    if !state.builder.try_add_node(symbol_node(
                        &id,
                        &definition,
                        &qualified,
                        language,
                        limits,
                    ))? {
                        break;
                    }
                }
                if scan.cap_hit || state.builder.nodes_truncated() {
                    state.builder.mark_nodes_truncated();
                    break;
                }
            }
        }
        let mut projection = state
            .builder
            .build_with_generation(Some(copy_generation(&snapshot.generation)));
        projection.excluded_dependency_roots = dependencies.0;
        Ok(projection)
    }
}
