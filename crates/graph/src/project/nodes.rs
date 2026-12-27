use crate::{GraphError, GraphLimits, Node, NodeId, NodeKind};
use rhumbly_core::{
    ByteRange, Certainty, ContentHash, Language, RelativePath, SymbolKind, language_for_path,
    split_arity, split_global,
};
use rhumbly_store::{CallDefinition, FileRecord, PublishedGeneration};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const INVOCABLE: &[SymbolKind] = &[
    SymbolKind::Function,
    SymbolKind::Method,
    SymbolKind::Constructor,
    SymbolKind::Macro,
    SymbolKind::Delegate,
    SymbolKind::Class,
    SymbolKind::Struct,
    SymbolKind::Record,
];

pub(super) struct SymbolEntry {
    pub(super) id: NodeId,
    pub(super) language: Language,
    pub(super) kind: SymbolKind,
    pub(super) name: String,
    pub(super) container: Option<String>,
    pub(super) qualified_name: String,
    pub(super) path: RelativePath,
    pub(super) file_hash: ContentHash,
    pub(super) range: Option<ByteRange>,
    pub(super) name_range: Option<ByteRange>,
    pub(super) extractor: String,
    pub(super) extraction_id: i64,
    pub(super) ordinal: u32,
}

#[derive(Clone, Eq, PartialEq)]
pub(super) struct FileExtraction {
    pub(super) path: RelativePath,
    pub(super) extraction_id: i64,
    pub(super) file_hash: ContentHash,
    pub(super) extractor: String,
    pub(super) language: Language,
}

impl Ord for FileExtraction {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (
            &self.path,
            self.extraction_id,
            self.file_hash.as_bytes(),
            &self.extractor,
            self.language,
        )
            .cmp(&(
                &other.path,
                other.extraction_id,
                other.file_hash.as_bytes(),
                &other.extractor,
                other.language,
            ))
    }
}

impl PartialOrd for FileExtraction {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

pub(super) struct LookupIndex {
    type_by_qualified: BTreeMap<(Language, String), Vec<NodeId>>,
    type_by_short: BTreeMap<(Language, String), Vec<NodeId>>,
    pub(super) invocable_by_name: BTreeMap<(Language, String), Vec<usize>>,
    /// Go package-level names that are declared as something other than a function.
    pub(super) go_declarations: BTreeMap<String, Vec<usize>>,
}

impl LookupIndex {
    pub(super) fn build(symbols: &[SymbolEntry]) -> Self {
        let mut type_by_qualified = BTreeMap::<_, Vec<_>>::new();
        let mut type_by_short = BTreeMap::<_, Vec<_>>::new();
        let mut invocable_by_name = BTreeMap::<_, Vec<usize>>::new();
        let mut go_declarations = BTreeMap::<_, Vec<usize>>::new();
        for (idx, entry) in symbols.iter().enumerate() {
            if entry.language == Language::Go
                && entry.container.is_none()
                && entry.kind != SymbolKind::Function
            {
                go_declarations
                    .entry(entry.name.clone())
                    .or_default()
                    .push(idx);
            }
            if SymbolKind::BASE_TYPES.contains(&entry.kind) {
                let qk = normalize_key(entry.language, &entry.qualified_name);
                type_by_qualified
                    .entry((entry.language, qk))
                    .or_default()
                    .push(entry.id.clone());
                let sk = normalize_key(entry.language, &entry.name);
                type_by_short
                    .entry((entry.language, sk))
                    .or_default()
                    .push(entry.id.clone());
            }
            if INVOCABLE.contains(&entry.kind) {
                let nk = normalize_key(entry.language, &entry.name);
                invocable_by_name
                    .entry((entry.language, nk))
                    .or_default()
                    .push(idx);
            }
        }
        Self {
            type_by_qualified,
            type_by_short,
            invocable_by_name,
            go_declarations,
        }
    }

    /// Types declared under this full name.
    pub(super) fn declared(&self, language: Language, qualified: &str) -> Vec<&NodeId> {
        self.type_by_qualified
            .get(&(language, normalize_key(language, qualified)))
            .into_iter()
            .flatten()
            .collect()
    }

    pub(super) fn match_base(&self, language: Language, base: &str) -> Vec<&NodeId> {
        let (stripped, _) = split_global(base);
        let (bare, _) = split_arity(stripped);
        let mut matches = BTreeSet::new();
        for candidate in [base, stripped, bare] {
            let key = normalize_key(language, candidate);
            if let Some(ids) = self.type_by_qualified.get(&(language, key.clone())) {
                matches.extend(ids.iter());
            }
            if let Some(ids) = self.type_by_short.get(&(language, key)) {
                matches.extend(ids.iter());
            }
        }
        matches.into_iter().collect()
    }
}

pub(super) fn file_node_id(path: &RelativePath) -> Result<NodeId, GraphError> {
    NodeId::new(format!("file:{}", path.as_str()))
}

pub(super) fn symbol_node_id(
    path: &RelativePath,
    extractor: &str,
    ordinal: u32,
) -> Result<NodeId, GraphError> {
    NodeId::new(format!("sym:{}:{extractor}:{ordinal}", path.as_str()))
}

pub(super) fn package_node_id(path: &RelativePath, name: &str) -> Result<NodeId, GraphError> {
    NodeId::new(format!("pkg:{}:{name}", path.as_str()))
}

pub(super) fn external_package_node_id(ecosystem: &str, name: &str) -> Result<NodeId, GraphError> {
    NodeId::new(format!("pkg:ext:{ecosystem}:{name}"))
}

pub(super) fn route_node_id(
    path: &RelativePath,
    range: ByteRange,
    name: &str,
) -> Result<NodeId, GraphError> {
    NodeId::new(format!(
        "route:{}:{}..{}:{name}",
        path.as_str(),
        range.start(),
        range.end()
    ))
}

pub(super) fn service_node_id(path: &RelativePath, name: &str) -> Result<NodeId, GraphError> {
    NodeId::new(format!("svc:{}:{name}", path.as_str()))
}

pub(super) fn file_node(id: NodeId, file: &FileRecord, limits: GraphLimits) -> Node {
    let name = file
        .path
        .as_str()
        .rsplit('/')
        .next()
        .unwrap_or(file.path.as_str())
        .to_owned();
    let mut attributes = BTreeMap::new();
    if limits.max_attributes_per_node > 0 {
        let state = match file.file_state {
            rhumbly_store::FileState::Hashed => "hashed",
            rhumbly_store::FileState::Oversized => "oversized",
            rhumbly_store::FileState::Unstable => "unstable",
        };
        attributes.insert(String::from("file_state"), String::from(state));
    }
    Node {
        id,
        kind: NodeKind::File,
        name,
        qualified_name: Some(file.path.as_str().to_owned()),
        language: language_for_path(&file.path),
        path: Some(file.path.clone()),
        file_hash: file.content_hash,
        byte_range: None,
        extractor: None,
        certainty: Certainty::Explicit,
        attributes,
    }
}

pub(super) fn symbol_node(
    id: &NodeId,
    def: &CallDefinition,
    qualified: &str,
    language: Language,
    limits: GraphLimits,
) -> Node {
    let mut attributes = BTreeMap::new();
    if limits.max_attributes_per_node > 0 {
        attributes.insert(
            String::from("symbol_kind"),
            String::from(def.symbol.kind.as_str()),
        );
    }
    if limits.max_attributes_per_node > 1
        && let Some(container) = &def.symbol.container
    {
        attributes.insert(String::from("container"), container.clone());
    }
    Node {
        id: id.clone(),
        kind: NodeKind::Symbol,
        name: def.symbol.name.clone(),
        qualified_name: Some(qualified.to_owned()),
        language: Some(language),
        path: Some(def.symbol.path.clone()),
        file_hash: Some(def.symbol.file_hash),
        byte_range: def.symbol.range,
        extractor: Some(def.symbol.extractor.clone()),
        certainty: Certainty::Explicit,
        attributes,
    }
}

pub(super) fn qualified_name(def: &CallDefinition) -> String {
    match &def.symbol.container {
        Some(container) => format!("{container}.{}", def.symbol.name),
        None => def.symbol.name.clone(),
    }
}

pub(super) fn normalize_key(language: Language, value: &str) -> String {
    if language == Language::Php {
        value.to_ascii_lowercase()
    } else {
        value.to_owned()
    }
}

pub(super) fn copy_generation(generation: &PublishedGeneration) -> PublishedGeneration {
    PublishedGeneration {
        id: generation.id,
        revision: generation.revision.clone(),
        created_at_ms: generation.created_at_ms,
        file_count: generation.file_count,
    }
}
