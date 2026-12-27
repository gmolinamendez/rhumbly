mod app;
mod calls;
mod dependencies;
mod health;
mod hierarchy;
mod imports;
pub use imports::rust_import_file;
mod node_projection;
mod nodes;
mod semantic;
mod workspace;

use crate::{
    Edge, EdgeKind, Evidence, GraphBuilder, GraphError, GraphLimits, GraphProjection, NodeId,
};
use calls::{
    add_candidate_calls, collect_call_edges, project_test_edges, remove_verified_duplicates,
};
use dependencies::DependencyTrees;
use nodes::{
    FileExtraction, LookupIndex, SymbolEntry, copy_generation, file_node, file_node_id,
    qualified_name, symbol_node, symbol_node_id,
};
use rhumbly_core::{Certainty, Language, RelativePath, language_for_path};
use rhumbly_store::{CallSnapshot, FileRecord, Store};
use semantic::project_semantic_edges;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Duration,
};
use workspace::{WorkspaceExtras, collect_workspace_extras};

struct ProjectionState {
    builder: GraphBuilder,
    symbols: Vec<SymbolEntry>,
    symbol_ids: BTreeSet<NodeId>,
    symbol_by_key: BTreeMap<(RelativePath, String, u32), usize>,
    extractions: BTreeSet<FileExtraction>,
}

impl ProjectionState {
    fn new(limits: GraphLimits) -> Self {
        Self {
            builder: GraphBuilder::new(limits),
            symbols: Vec::new(),
            symbol_ids: BTreeSet::new(),
            symbol_by_key: BTreeMap::new(),
            extractions: BTreeSet::new(),
        }
    }
}

impl GraphProjection {
    /// Builds a read-only relationship projection from the store's pinned published generation.
    pub fn from_store(
        store: &mut Store,
        extractor_ids: &[&str],
        limits: GraphLimits,
        timeout: Duration,
    ) -> Result<Option<Self>, GraphError> {
        let canonical_root = store.canonical_root()?;
        let result = store.read_calls_with_deadline(extractor_ids, timeout, |snapshot| {
            let root = canonical_root
                .as_deref()
                .map(Path::new)
                .filter(|path| path.is_dir());
            Ok(Self::from_snapshot_with_root(snapshot, root, limits))
        })?;
        result.transpose()
    }

    /// Builds a read-only relationship projection using an explicit workspace root for
    /// hash-verified manifest, application route, and test-marker enrichment.
    pub fn from_workspace_store(
        workspace_root: &Path,
        store: &mut Store,
        extractor_ids: &[&str],
        limits: GraphLimits,
        timeout: Duration,
    ) -> Result<Option<Self>, GraphError> {
        let result = store.read_calls_with_deadline(extractor_ids, timeout, |snapshot| {
            Ok(Self::from_snapshot_in_workspace(
                snapshot,
                workspace_root,
                limits,
            ))
        })?;
        result.transpose()
    }

    /// Projects a deterministic multigraph from an already-pinned [`CallSnapshot`].
    pub fn from_snapshot(
        snapshot: &CallSnapshot<'_>,
        limits: GraphLimits,
    ) -> Result<Self, GraphError> {
        Self::from_snapshot_with_root(snapshot, None, limits)
    }

    /// Projects a deterministic multigraph with workspace enrichment from hash-verified files.
    pub fn from_snapshot_in_workspace(
        snapshot: &CallSnapshot<'_>,
        workspace_root: &Path,
        limits: GraphLimits,
    ) -> Result<Self, GraphError> {
        Self::from_snapshot_with_root(snapshot, Some(workspace_root), limits)
    }

    fn from_snapshot_with_root(
        snapshot: &CallSnapshot<'_>,
        workspace_root: Option<&Path>,
        limits: GraphLimits,
    ) -> Result<Self, GraphError> {
        let mut state = ProjectionState::new(limits);
        let dependencies = DependencyTrees::find(&snapshot.files, limits.include_dependency_trees);
        for file in snapshot
            .files
            .iter()
            .filter(|file| dependencies.includes(&file.path))
        {
            if !project_file(snapshot, file, limits, &mut state)? {
                break;
            }
        }
        imports::project(snapshot, limits, &mut state.builder)?;
        let extras = match workspace_root {
            Some(root) => collect_workspace_extras(
                root,
                &snapshot.files,
                &dependencies,
                &state.symbols,
                limits,
                &mut state.builder,
            )?,
            None => WorkspaceExtras {
                pending_edges: Vec::new(),
                test_symbols: BTreeSet::new(),
                php_clauses: BTreeMap::new(),
                stale_extras: false,
                unused_imports: Vec::new(),
                imports_truncated: false,
            },
        };
        let lookup = LookupIndex::build(&state.symbols);
        let verified_calls = project_semantic_edges(
            snapshot,
            &dependencies,
            &state.symbols,
            limits,
            &mut state.builder,
        )?;
        add_pending_edges(extras.pending_edges, &mut state.builder)?;
        let bases = hierarchy::BaseLinks::read(
            snapshot,
            &state.symbols,
            &lookup,
            limits,
            &extras.php_clauses,
        )?;
        let mut candidate_calls = collect_call_edges(
            snapshot,
            workspace_root,
            &state.extractions,
            &state.symbol_by_key,
            &state.symbols,
            &lookup,
            limits,
            &state.builder,
            &bases,
        )?;
        remove_verified_duplicates(&mut candidate_calls, &verified_calls);
        project_test_edges(
            &extras.test_symbols,
            &state.symbol_ids,
            &verified_calls,
            &candidate_calls.edges,
            &mut state.builder,
        )?;
        bases.project(&mut state.builder)?;
        add_candidate_calls(candidate_calls, &mut state.builder)?;
        let mut projection = state
            .builder
            .build_with_generation(Some(copy_generation(&snapshot.generation)));
        projection.stale_extras = extras.stale_extras;
        projection.unused_imports = extras.unused_imports;
        projection.imports_truncated = extras.imports_truncated;
        projection.excluded_dependency_roots = dependencies.0;
        Ok(projection)
    }
}

fn project_file(
    snapshot: &CallSnapshot<'_>,
    file: &FileRecord,
    limits: GraphLimits,
    state: &mut ProjectionState,
) -> Result<bool, GraphError> {
    let file_id = file_node_id(&file.path)?;
    if !state
        .builder
        .try_add_node(file_node(file_id.clone(), file, limits))?
    {
        return Ok(false);
    }
    if file.content_hash.is_none() {
        return Ok(true);
    }
    let Some(language) = language_for_path(&file.path) else {
        return Ok(true);
    };
    project_file_symbols(snapshot, file, &file_id, language, limits, state)
}

fn project_file_symbols(
    snapshot: &CallSnapshot<'_>,
    file: &FileRecord,
    file_id: &NodeId,
    language: Language,
    limits: GraphLimits,
    state: &mut ProjectionState,
) -> Result<bool, GraphError> {
    let scan =
        snapshot.file_definitions(&file.path, language, limits.max_nodes.saturating_add(1))?;
    for def in scan.definitions {
        let sym_id = symbol_node_id(&def.symbol.path, &def.symbol.extractor, def.ordinal)?;
        let qualified = qualified_name(&def);
        if !state
            .builder
            .try_add_node(symbol_node(&sym_id, &def, &qualified, language, limits))?
        {
            return Ok(false);
        }
        let evidence_range = def.symbol.range.or(def.symbol.name_range);
        if let Some(byte_range) = evidence_range {
            let _ = state.builder.try_add_edge(Edge {
                source: file_id.clone(),
                target: sym_id.clone(),
                kind: EdgeKind::Defines,
                certainty: Certainty::Explicit,
                evidence: vec![Evidence {
                    path: def.symbol.path.clone(),
                    file_hash: def.symbol.file_hash,
                    byte_range,
                    extractor: def.symbol.extractor.clone(),
                    certainty: Certainty::Explicit,
                }],
                build_context: None,
            })?;
        }
        record_symbol(def, sym_id, qualified, language, evidence_range, state);
    }
    if scan.cap_hit {
        state.builder.mark_nodes_truncated();
        return Ok(false);
    }
    Ok(true)
}

fn record_symbol(
    def: rhumbly_store::CallDefinition,
    sym_id: NodeId,
    qualified: String,
    language: Language,
    range: Option<rhumbly_core::ByteRange>,
    state: &mut ProjectionState,
) {
    state.extractions.insert(FileExtraction {
        path: def.symbol.path.clone(),
        extraction_id: def.extraction_id,
        file_hash: def.symbol.file_hash,
        extractor: def.symbol.extractor.clone(),
        language,
    });
    state.symbol_by_key.insert(
        (
            def.symbol.path.clone(),
            def.symbol.extractor.clone(),
            def.ordinal,
        ),
        state.symbols.len(),
    );
    state.symbol_ids.insert(sym_id.clone());
    state.symbols.push(SymbolEntry {
        id: sym_id,
        language,
        kind: def.symbol.kind,
        name: def.symbol.name,
        container: def.symbol.container,
        qualified_name: qualified,
        path: def.symbol.path,
        file_hash: def.symbol.file_hash,
        range,
        name_range: def.symbol.name_range,
        extractor: def.symbol.extractor,
        extraction_id: def.extraction_id,
        ordinal: def.ordinal,
    });
}

fn add_pending_edges(edges: Vec<Edge>, builder: &mut GraphBuilder) -> Result<(), GraphError> {
    for edge in edges {
        if builder.edges_truncated() {
            break;
        }
        if !builder.contains_node(&edge.source) || !builder.contains_node(&edge.target) {
            continue;
        }
        if !builder.try_add_edge(edge)? {
            break;
        }
    }
    Ok(())
}
