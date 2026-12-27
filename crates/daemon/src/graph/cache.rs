use rhumbly_graph::{GraphError, GraphLimits, GraphProjection};
use rhumbly_search::query::QueryProjection;
use rhumbly_store::CallSnapshot;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const CACHE_CAPACITY: usize = 4;

// Keyed by workspace root, pinned generation, and semantic index IDs.
#[derive(PartialEq, Eq)]
struct SnapshotKey {
    root: PathBuf,
    generation: i64,
    created_at_ms: i64,
    semantic_indexes: Vec<i64>,
    include_dependency_trees: bool,
}

#[derive(Default)]
pub(crate) struct GraphCache(Mutex<VecDeque<(SnapshotKey, Arc<GraphProjection>)>>);

impl QueryProjection for GraphCache {
    fn project(
        &self,
        root: &Path,
        snapshot: &CallSnapshot<'_>,
    ) -> Result<Arc<GraphProjection>, GraphError> {
        let limits = GraphLimits::from_environment();
        let key = SnapshotKey {
            root: root.to_path_buf(),
            generation: snapshot.generation.id,
            created_at_ms: snapshot.generation.created_at_ms,
            semantic_indexes: snapshot.semantic_index_ids()?,
            include_dependency_trees: limits.include_dependency_trees,
        };
        self.get_or_build(key, || {
            GraphProjection::from_snapshot_in_workspace(snapshot, root, limits)
        })
    }
}

impl GraphCache {
    fn get_or_build(
        &self,
        key: SnapshotKey,
        build: impl FnOnce() -> Result<GraphProjection, GraphError>,
    ) -> Result<Arc<GraphProjection>, GraphError> {
        if let Ok(entries) = self.0.lock()
            && let Some((_, projection)) = entries.iter().find(|(candidate, _)| candidate == &key)
        {
            return Ok(Arc::clone(projection));
        }
        let projection = Arc::new(build()?);
        if projection.has_stale_extras() {
            return Ok(projection);
        }
        if let Ok(mut entries) = self.0.lock() {
            if let Some((_, existing)) = entries.iter().find(|(candidate, _)| candidate == &key) {
                return Ok(Arc::clone(existing));
            }
            if entries.len() == CACHE_CAPACITY {
                entries.pop_front();
            }
            entries.push_back((key, Arc::clone(&projection)));
        }
        Ok(projection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rhumbly_graph::GraphBuilder;

    #[test]
    fn pins_generation_and_semantic_replacements() -> Result<(), Box<dyn std::error::Error>> {
        use rhumbly_core::ExtractionStatus;
        use rhumbly_store::{SemanticIndexInput, Store};
        use std::time::Duration;

        let directory = tempfile::tempdir()?;
        let mut store = Store::open(&directory.path().join("index.sqlite"))?;
        store.publish_generation(None, [])?;
        let input = SemanticIndexInput {
            extractor: "scip:rust".to_owned(),
            tool_name: None,
            tool_version: None,
            revision: None,
            status: ExtractionStatus::Ok,
            skipped_count: 0,
            symbols: Vec::new(),
            edges: Vec::new(),
        };
        store.replace_semantic_index(&input)?;
        let cache = GraphCache::default();
        let load = |store: &mut Store| -> Result<Arc<GraphProjection>, Box<dyn std::error::Error>> {
            Ok(store
                .read_calls(&[], Duration::from_secs(5), |snapshot| {
                    Ok(cache.project(directory.path(), snapshot))
                })?
                .ok_or("missing published snapshot")??)
        };
        let first = load(&mut store)?;
        assert!(Arc::ptr_eq(&first, &load(&mut store)?));

        store.replace_semantic_index(&input)?;
        let second = load(&mut store)?;
        assert!(!Arc::ptr_eq(&first, &second));

        store.publish_generation(None, [])?;
        let third = load(&mut store)?;
        assert!(!Arc::ptr_eq(&second, &third));
        assert!(Arc::ptr_eq(&third, &load(&mut store)?));
        Ok(())
    }

    #[test]
    fn evicts_oldest_entry_when_full() -> Result<(), GraphError> {
        let cache = GraphCache::default();
        let load = |generation, semantic| {
            cache.get_or_build(
                SnapshotKey {
                    root: PathBuf::from("/workspace"),
                    generation,
                    created_at_ms: 0,
                    semantic_indexes: vec![semantic],
                    include_dependency_trees: false,
                },
                || Ok(GraphBuilder::new(GraphLimits::default()).build()),
            )
        };
        let first = load(1, 1)?;
        assert!(Arc::ptr_eq(&first, &load(1, 1)?));
        assert!(!Arc::ptr_eq(&first, &load(2, 1)?));
        assert!(!Arc::ptr_eq(&first, &load(1, 2)?));
        load(3, 1)?;
        load(4, 1)?;
        assert!(!Arc::ptr_eq(&first, &load(1, 1)?));
        Ok(())
    }
}
