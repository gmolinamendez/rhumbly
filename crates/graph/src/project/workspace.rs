use super::app::{RouteFiles, collect_app_facts, collect_test_markers};
use super::dependencies::DependencyTrees;
use super::hierarchy::collect_php_clauses;
use super::nodes::{SymbolEntry, external_package_node_id, package_node_id};
use crate::{
    Edge, EdgeKind, Evidence, GraphBuilder, GraphError, GraphLimits, Node, NodeId, NodeKind,
};
use rhumbly_adapters::{
    ExtractLimits, TestMarkers, application as app,
    cross_repo::{self, CrossRepoLimits, Fact, FactKind},
};
use rhumbly_core::{ContentHash, Language, RelativePath, language_for_path};
use rhumbly_store::FileRecord;
use rhumbly_workspace::{WalkLimits, open_regular_file};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
};

pub(super) struct WorkspaceExtras {
    pub(super) pending_edges: Vec<Edge>,
    pub(super) test_symbols: BTreeSet<NodeId>,
    pub(super) php_clauses: BTreeMap<NodeId, Vec<rhumbly_adapters::PhpBase>>,
    pub(super) stale_extras: bool,
    pub(super) imports_truncated: bool,
    pub(super) unused_imports: Vec<(Evidence, String)>,
}

struct PendingDep {
    source_id: NodeId,
    fact: Fact,
    path: RelativePath,
    file_hash: ContentHash,
}

pub(super) fn collect_workspace_extras(
    root: &Path,
    files: &[FileRecord],
    dependencies: &DependencyTrees,
    symbols: &[SymbolEntry],
    limits: GraphLimits,
    builder: &mut GraphBuilder,
) -> Result<WorkspaceExtras, GraphError> {
    let mut extras = WorkspaceExtras {
        pending_edges: Vec::new(),
        test_symbols: BTreeSet::new(),
        php_clauses: BTreeMap::new(),
        stale_extras: false,
        unused_imports: Vec::new(),
        imports_truncated: false,
    };
    let symbols_by_path = group_symbols_by_path(symbols);
    let mut buffer = Vec::new();
    let mut routes = RouteFiles::read(root, files, dependencies);
    extras.stale_extras |= routes.timed_out;
    let mut pending_deps = Vec::new();
    let mut local_pkgs = BTreeMap::new();

    for file in files
        .iter()
        .filter(|file| dependencies.includes(&file.path))
    {
        let Some(hash) = file.content_hash else {
            continue;
        };
        let path_str = file.path.as_str();
        let wants_manifest = !builder.nodes_truncated() && is_manifest_file(path_str);
        let wants_app = !builder.nodes_truncated()
            && app::adapters()
                .iter()
                .any(|adapter| adapter.supports(path_str));
        let language = language_for_path(&file.path);
        let has_symbols = symbols_by_path.contains_key(&file.path);
        if !wants_manifest && !wants_app && !has_symbols && language != Some(Language::Rust) {
            continue;
        }
        if !read_verified(root, file, &hash, &mut buffer) {
            extras.stale_extras = true;
            continue;
        }
        if wants_manifest {
            collect_manifest(
                file,
                hash,
                &buffer,
                limits,
                builder,
                &mut local_pkgs,
                &mut pending_deps,
            )?;
        }
        if wants_app {
            collect_app_facts(
                file,
                hash,
                &buffer,
                symbols_by_path
                    .get(&file.path)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                limits,
                &mut routes,
                builder,
                &mut extras.pending_edges,
            )?;
        }
        let symbols = symbols_by_path
            .get(&file.path)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if let Some(language) = language {
            if language == Language::Php {
                collect_php_clauses(&buffer, symbols, &mut extras.php_clauses);
            }
            if let Ok(syntax) = TestMarkers::parse(language, &buffer, &ExtractLimits::default()) {
                if matches!(language, Language::Rust | Language::Go) {
                    super::health::collect(
                        file,
                        hash,
                        &syntax,
                        symbols,
                        limits,
                        builder,
                        &mut extras,
                    );
                }
                collect_test_markers(&syntax, symbols, limits, builder, &mut extras.test_symbols);
            }
        }
    }
    resolve_package_deps(
        pending_deps,
        &local_pkgs,
        limits,
        builder,
        &mut extras.pending_edges,
    )?;
    Ok(extras)
}

fn is_manifest_file(path: &str) -> bool {
    let Some(name) = path.rsplit('/').next() else {
        return false;
    };
    !matches!(
        name,
        "Cargo.lock" | "package-lock.json" | "composer.lock" | "packages.lock.json"
    ) && cross_repo::ecosystem(path).is_some()
}

pub(super) fn read_verified(
    root: &Path,
    record: &FileRecord,
    expected: &ContentHash,
    buffer: &mut Vec<u8>,
) -> bool {
    buffer.clear();
    let limit = record.size.min(WalkLimits::default().max_file_bytes);
    let Ok(Some(file)) = open_regular_file(root, &record.path) else {
        return false;
    };
    if file
        .take(limit.saturating_add(1))
        .read_to_end(buffer)
        .is_err()
    {
        return false;
    }
    u64::try_from(buffer.len()) == Ok(record.size)
        && blake3::hash(buffer).as_bytes() == expected.as_bytes()
}

#[allow(clippy::too_many_arguments)]
fn collect_manifest(
    file: &FileRecord,
    hash: ContentHash,
    bytes: &[u8],
    limits: GraphLimits,
    builder: &mut GraphBuilder,
    local_pkgs: &mut BTreeMap<String, NodeId>,
    pending_deps: &mut Vec<PendingDep>,
) -> Result<(), GraphError> {
    let Ok(extraction) =
        cross_repo::extract(file.path.as_str(), bytes, &CrossRepoLimits::default())
    else {
        return Ok(());
    };
    let mut source_pkg = None;
    for fact in &extraction.facts {
        if fact.kind != FactKind::Identity {
            continue;
        }
        let pkg_id = package_node_id(&file.path, &fact.name)?;
        let mut attributes = BTreeMap::new();
        if limits.max_attributes_per_node > 0 {
            attributes.insert(String::from("ecosystem"), fact.extractor.to_owned());
        }
        if limits.max_attributes_per_node > 1
            && let Some(version) = &fact.version
        {
            attributes.insert(String::from("version"), version.clone());
        }
        let node = Node {
            id: pkg_id.clone(),
            kind: NodeKind::Package,
            name: fact.name.clone(),
            qualified_name: Some(fact.name.clone()),
            language: language_for_path(&file.path),
            path: Some(file.path.clone()),
            file_hash: Some(hash),
            byte_range: Some(fact.byte_range),
            extractor: Some(fact.extractor.to_owned()),
            certainty: fact.certainty,
            attributes,
        };
        if builder.try_add_node(node)? {
            local_pkgs
                .entry(fact.name.clone())
                .or_insert_with(|| pkg_id.clone());
            source_pkg.get_or_insert(pkg_id);
        }
    }
    if let Some(source_id) = source_pkg {
        for fact in extraction.facts {
            if fact.kind == FactKind::Dependency {
                pending_deps.push(PendingDep {
                    source_id: source_id.clone(),
                    fact,
                    path: file.path.clone(),
                    file_hash: hash,
                });
            }
        }
    }
    Ok(())
}

fn resolve_package_deps(
    pending_deps: Vec<PendingDep>,
    local_pkgs: &BTreeMap<String, NodeId>,
    limits: GraphLimits,
    builder: &mut GraphBuilder,
    edges: &mut Vec<Edge>,
) -> Result<(), GraphError> {
    for dep in pending_deps {
        if !builder.contains_node(&dep.source_id) {
            continue;
        }
        let target_id = if let Some(local) = local_pkgs
            .get(&dep.fact.name)
            .or_else(|| dep.fact.package.as_ref().and_then(|p| local_pkgs.get(p)))
        {
            local.clone()
        } else {
            let ext_id = external_package_node_id(dep.fact.extractor, &dep.fact.name)?;
            let mut attributes = BTreeMap::new();
            if limits.max_attributes_per_node > 0 {
                attributes.insert(String::from("ecosystem"), dep.fact.extractor.to_owned());
            }
            if limits.max_attributes_per_node > 1
                && let Some(version) = &dep.fact.version
            {
                attributes.insert(String::from("version"), version.clone());
            }
            let added = builder.try_add_node(Node {
                id: ext_id.clone(),
                kind: NodeKind::Package,
                name: dep.fact.name.clone(),
                qualified_name: Some(dep.fact.name.clone()),
                language: None,
                path: None,
                file_hash: None,
                byte_range: None,
                extractor: Some(dep.fact.extractor.to_owned()),
                certainty: dep.fact.certainty,
                attributes,
            })?;
            if !added {
                continue;
            }
            ext_id
        };
        edges.push(Edge {
            source: dep.source_id,
            target: target_id,
            kind: EdgeKind::DependsOn,
            certainty: dep.fact.certainty,
            evidence: vec![Evidence {
                path: dep.path,
                file_hash: dep.file_hash,
                byte_range: dep.fact.byte_range,
                extractor: dep.fact.extractor.to_owned(),
                certainty: dep.fact.certainty,
            }],
            build_context: None,
        });
    }
    Ok(())
}

fn group_symbols_by_path(symbols: &[SymbolEntry]) -> BTreeMap<RelativePath, Vec<&SymbolEntry>> {
    let mut map = BTreeMap::<RelativePath, Vec<&SymbolEntry>>::new();
    for sym in symbols {
        map.entry(sym.path.clone()).or_default().push(sym);
    }
    map
}
