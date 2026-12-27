use rhumbly_store::{GenerationEdge, GenerationSymbol};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn compare_symbols(
    before: &[GenerationSymbol],
    after: &[GenerationSymbol],
    limit: usize,
) -> (Vec<Value>, Vec<Value>, Vec<Value>, bool) {
    let before_map = symbol_groups(before);
    let after_map = symbol_groups(after);
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    for key in before_map
        .keys()
        .chain(after_map.keys())
        .collect::<BTreeSet<_>>()
    {
        match (before_map.get(key), after_map.get(key)) {
            (None, Some(after_group)) => {
                added.extend(after_group.iter().map(|symbol| symbol_value(symbol)));
            }
            (Some(before_group), None) => {
                removed.extend(before_group.iter().map(|symbol| symbol_value(symbol)));
            }
            (Some(before_group), Some(after_group))
                if before_group.len() == 1 && after_group.len() == 1 =>
            {
                let previous = before_group[0];
                let symbol = after_group[0];
                if symbol_changed(previous, symbol) {
                    changed.push(json!({
                        "before": symbol_value(previous),
                        "after": symbol_value(symbol),
                        "range_changed": previous.start_byte != symbol.start_byte || previous.end_byte != symbol.end_byte,
                        "signature_changed": previous.signature != symbol.signature,
                        "file_hash_changed": previous.file_hash != symbol.file_hash,
                    }));
                }
            }
            (Some(before_group), Some(after_group)) => {
                removed.extend(before_group.iter().map(|symbol| symbol_value(symbol)));
                added.extend(after_group.iter().map(|symbol| symbol_value(symbol)));
            }
            (None, None) => {}
        }
    }
    let truncated = added.len() > limit || removed.len() > limit || changed.len() > limit;
    added.truncate(limit);
    removed.truncate(limit);
    changed.truncate(limit);
    (added, removed, changed, truncated)
}

fn symbol_groups(symbols: &[GenerationSymbol]) -> BTreeMap<Vec<String>, Vec<&GenerationSymbol>> {
    let mut groups = BTreeMap::new();
    for symbol in symbols {
        groups
            .entry(symbol_key(symbol))
            .or_insert_with(Vec::new)
            .push(symbol);
    }
    groups
}

fn symbol_key(symbol: &GenerationSymbol) -> Vec<String> {
    vec![
        symbol.path.clone(),
        symbol.language.clone(),
        symbol.kind.clone(),
        symbol.container.clone().unwrap_or_default(),
        symbol.name.clone(),
    ]
}

fn symbol_changed(before: &GenerationSymbol, after: &GenerationSymbol) -> bool {
    before.start_byte != after.start_byte
        || before.end_byte != after.end_byte
        || before.file_hash != after.file_hash
        || before.signature != after.signature
}

fn symbol_value(symbol: &GenerationSymbol) -> Value {
    json!({
        "path": symbol.path,
        "language": symbol.language,
        "extractor": symbol.extractor,
        "kind": symbol.kind,
        "name": symbol.name,
        "container": symbol.container,
        "file_hash": symbol.file_hash,
        "revision": symbol.revision,
        "byte_range": {"start": symbol.start_byte, "end": symbol.end_byte},
        "signature": symbol.signature,
        "certainty": "explicit",
        "evidence_kind": "static",
    })
}

pub(super) fn compare_edges(
    before: &[GenerationEdge],
    after: &[GenerationEdge],
    limit: usize,
) -> (Vec<Value>, Vec<Value>, bool) {
    let before_map = before
        .iter()
        .map(|edge| (edge_key(edge), edge))
        .collect::<BTreeMap<_, _>>();
    let after_map = after
        .iter()
        .map(|edge| (edge_key(edge), edge))
        .collect::<BTreeMap<_, _>>();
    let added = after_map
        .iter()
        .filter(|(key, _)| !before_map.contains_key(*key))
        .map(|(_, edge)| edge_value(edge))
        .collect::<Vec<_>>();
    let removed = before_map
        .iter()
        .filter(|(key, _)| !after_map.contains_key(*key))
        .map(|(_, edge)| edge_value(edge))
        .collect::<Vec<_>>();
    let truncated = added.len() > limit || removed.len() > limit;
    (
        added.into_iter().take(limit).collect(),
        removed.into_iter().take(limit).collect(),
        truncated,
    )
}

type EdgeKey = (
    String,
    u64,
    u64,
    String,
    String,
    Option<String>,
    Option<u64>,
    Option<u64>,
    String,
);

fn edge_key(edge: &GenerationEdge) -> EdgeKey {
    (
        edge.source_path.clone(),
        edge.source_start,
        edge.source_end,
        edge.kind.clone(),
        edge.target_symbol.clone(),
        edge.target_path.clone(),
        edge.target_start,
        edge.target_end,
        edge.certainty.clone(),
    )
}

pub(super) fn edge_value(edge: &GenerationEdge) -> Value {
    json!({
        "source_path": edge.source_path,
        "source_file_hash": edge.source_file_hash,
        "revision": edge.revision,
        "extractor": edge.extractor,
        "source_symbol": edge.source_symbol,
        "source_byte_range": {"start": edge.source_start, "end": edge.source_end},
        "kind": edge.kind,
        "target_symbol": edge.target_symbol,
        "target_path": edge.target_path,
        "target_file_hash": edge.target_file_hash,
        "target_byte_range": edge.target_start.zip(edge.target_end).map(|(start, end)| json!({"start": start, "end": end})),
        "certainty": edge.certainty,
        "evidence_kind": "static",
    })
}

#[derive(Default)]
pub(super) struct FileSummary {
    pub(super) added_symbols: usize,
    pub(super) removed_symbols: usize,
    pub(super) changed_symbols: usize,
    pub(super) added_edges: usize,
    pub(super) removed_edges: usize,
}

impl serde::Serialize for FileSummary {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("FileSummary", 5)?;
        state.serialize_field("added_symbols", &self.added_symbols)?;
        state.serialize_field("removed_symbols", &self.removed_symbols)?;
        state.serialize_field("changed_symbols", &self.changed_symbols)?;
        state.serialize_field("added_edges", &self.added_edges)?;
        state.serialize_field("removed_edges", &self.removed_edges)?;
        state.end()
    }
}
