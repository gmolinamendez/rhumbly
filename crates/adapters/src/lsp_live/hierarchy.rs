//! Grounded LSP call hierarchy and type hierarchy types and resolvers.

use super::{
    LspLimits, LspLiveError, LspLocation, LspRange,
    documents::{LoadedSource, bounded_text},
    external::{GroundedUri, read_grounded_file, resolve_uri_target},
    resolve::classify_certainty,
};
use rhumbly_core::Certainty;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{ops::Deref, path::Path};

const MAX_ITEM_TEXT_BYTES: usize = 512;

/// Direction selector for call hierarchy and type hierarchy queries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HierarchyDirection {
    /// Incoming call hierarchy edges (`callHierarchy/incomingCalls`).
    Incoming,
    /// Outgoing call hierarchy edges (`callHierarchy/outgoingCalls`).
    Outgoing,
    /// Supertypes (`typeHierarchy/supertypes`).
    Supertypes,
    /// Subtypes (`typeHierarchy/subtypes`).
    Subtypes,
    /// Both directions for the selected hierarchy kind.
    Both,
}

impl HierarchyDirection {
    pub(crate) const fn wants_incoming(self) -> bool {
        matches!(self, Self::Incoming | Self::Both)
    }

    pub(crate) const fn wants_outgoing(self) -> bool {
        matches!(self, Self::Outgoing | Self::Both)
    }

    pub(crate) const fn wants_supertypes(self) -> bool {
        matches!(self, Self::Supertypes | Self::Both)
    }

    pub(crate) const fn wants_subtypes(self) -> bool {
        matches!(self, Self::Subtypes | Self::Both)
    }
}

/// A grounded call-hierarchy or type-hierarchy symbol item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LspHierarchyItem {
    /// Grounded source location of the item (`selectionRange`, falling back to `range`).
    #[serde(flatten)]
    pub location: LspLocation,
    /// Symbol name reported by the server.
    pub name: String,
    /// LSP `SymbolKind` numeric tag.
    pub kind: u32,
    /// Optional server-supplied detail string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Deref for LspHierarchyItem {
    type Target = LspLocation;

    fn deref(&self) -> &Self::Target {
        &self.location
    }
}

/// One grounded incoming or outgoing call edge from `callHierarchy/*`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LspCallHierarchyCall {
    /// Caller (for `incoming`) or callee (for `outgoing`) item.
    pub item: LspHierarchyItem,
    /// Grounded call-site ranges inside the caller document.
    pub call_sites: Vec<LspLocation>,
    /// Certainty of this call edge.
    pub certainty: Certainty,
}

/// Outcome of a `textDocument/prepareCallHierarchy` + incoming/outgoing query.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LspCallHierarchyResult {
    /// Prepared hierarchy target items at the queried position.
    pub items: Vec<LspHierarchyItem>,
    /// Grounded incoming callers.
    pub incoming: Vec<LspCallHierarchyCall>,
    /// Grounded outgoing callees.
    pub outgoing: Vec<LspCallHierarchyCall>,
    /// Number of returned items or call sites rejected during grounding.
    pub rejected_targets: usize,
    /// Overall certainty (`unresolved` when no calls could be grounded).
    pub certainty: Certainty,
    /// Whether results were bounded by `max_targets`.
    #[serde(default)]
    pub truncated: bool,
}

/// Outcome of a `textDocument/prepareTypeHierarchy` + supertypes/subtypes query.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LspTypeHierarchyResult {
    /// Prepared hierarchy target items at the queried position.
    pub items: Vec<LspHierarchyItem>,
    /// Grounded supertypes.
    pub supertypes: Vec<LspHierarchyItem>,
    /// Grounded subtypes (always classified as `candidate`).
    pub subtypes: Vec<LspHierarchyItem>,
    /// Number of returned items rejected during grounding.
    pub rejected_targets: usize,
    /// Overall certainty (`candidate` when subtypes are present, `unresolved` when empty).
    pub certainty: Certainty,
    /// Whether results were bounded by `max_targets`.
    #[serde(default)]
    pub truncated: bool,
}

pub(crate) struct SourceCache {
    last: Option<(GroundedUri, Option<LoadedSource>)>,
}

impl SourceCache {
    pub(crate) const fn new() -> Self {
        Self { last: None }
    }

    pub(crate) fn load<'a>(
        &'a mut self,
        canonical_root: &Path,
        target: &GroundedUri,
        max_bytes: usize,
    ) -> Option<&'a LoadedSource> {
        if self
            .last
            .as_ref()
            .is_none_or(|(cached, _)| cached != target)
        {
            let loaded = read_grounded_file(canonical_root, target, max_bytes)
                .ok()
                .map(LoadedSource::new);
            self.last = Some((target.clone(), loaded));
        }
        self.last.as_ref()?.1.as_ref()
    }
}

pub(crate) struct GroundedHierarchyItem {
    pub(crate) item: LspHierarchyItem,
    pub(crate) uri: GroundedUri,
    pub(crate) raw: Value,
}

pub(crate) fn parse_prepared_items(
    canonical_root: &Path,
    limits: &LspLimits,
    allow_external: bool,
    response: Value,
    cache: &mut SourceCache,
) -> Result<(Vec<GroundedHierarchyItem>, usize, bool), LspLiveError> {
    let items = match response {
        Value::Null => return Ok((Vec::new(), 0, false)),
        Value::Array(items) => items,
        _ => {
            return Err(LspLiveError::Protocol(
                "expected hierarchy item array or null".to_owned(),
            ));
        }
    };
    if limits.max_targets == 0 {
        return Ok((Vec::new(), 0, !items.is_empty()));
    }
    let mut truncated = items.len() > limits.max_targets;
    let mut grounded = Vec::new();
    let mut rejected = 0_usize;
    for raw in items.into_iter().take(limits.max_targets) {
        match ground_hierarchy_item(
            canonical_root,
            limits.max_message_bytes,
            allow_external,
            &raw,
            cache,
        ) {
            Some((item, uri)) => grounded.push(GroundedHierarchyItem { item, uri, raw }),
            None => rejected += 1,
        }
    }
    if grounded.len() > limits.max_targets {
        grounded.truncate(limits.max_targets);
        truncated = true;
    }
    Ok((grounded, rejected, truncated))
}

pub(crate) fn ground_hierarchy_item(
    canonical_root: &Path,
    max_bytes: usize,
    allow_external: bool,
    raw: &Value,
    cache: &mut SourceCache,
) -> Option<(LspHierarchyItem, GroundedUri)> {
    let uri_str = raw.get("uri").and_then(Value::as_str)?;
    let grounded_uri = resolve_uri_target(canonical_root, uri_str, allow_external).ok()?;
    let range_val = raw
        .get("selectionRange")
        .filter(|v| !v.is_null())
        .or_else(|| raw.get("range"))?;
    let range: LspRange = serde_json::from_value(range_val.clone()).ok()?;
    let name = bounded_text(
        raw.get("name").and_then(Value::as_str)?,
        MAX_ITEM_TEXT_BYTES,
    );
    let kind = u32::try_from(raw.get("kind").and_then(Value::as_u64)?).ok()?;
    let detail = raw
        .get("detail")
        .and_then(Value::as_str)
        .map(|text| bounded_text(text, MAX_ITEM_TEXT_BYTES))
        .filter(|text| !text.is_empty());
    let source = cache.load(canonical_root, &grounded_uri, max_bytes)?;
    let location = source.target_location(&grounded_uri, range)?;
    Some((
        LspHierarchyItem {
            location,
            name,
            kind,
            detail,
        },
        grounded_uri,
    ))
}

pub(crate) fn ground_call_list(
    canonical_root: &Path,
    limits: &LspLimits,
    allow_external: bool,
    response: Value,
    site_target_override: Option<&GroundedUri>,
    item_field: &str,
    cache: &mut SourceCache,
) -> Result<(Vec<LspCallHierarchyCall>, usize, usize, bool), LspLiveError> {
    let entries = match response {
        Value::Null => return Ok((Vec::new(), 0, 0, false)),
        Value::Array(entries) => entries,
        _ => {
            return Err(LspLiveError::Protocol(
                "expected call hierarchy array or null".to_owned(),
            ));
        }
    };
    let raw_cap = limits.max_targets.saturating_mul(4).max(4096);
    let mut truncated = entries.len() > raw_cap;
    let bounded_len = entries.len().min(raw_cap);
    let mut rejected = 0_usize;
    let mut calls = Vec::new();

    for entry in entries.into_iter().take(bounded_len) {
        let Some(raw_item) = entry.get(item_field) else {
            rejected += 1;
            continue;
        };
        let Some((item, item_uri)) = ground_hierarchy_item(
            canonical_root,
            limits.max_message_bytes,
            allow_external,
            raw_item,
            cache,
        ) else {
            rejected += 1;
            continue;
        };
        let site_uri = site_target_override.unwrap_or(&item_uri);
        let (call_sites, site_rejected, site_truncated) = ground_from_ranges(
            canonical_root,
            limits,
            site_uri,
            entry.get("fromRanges"),
            cache,
        )?;
        rejected += site_rejected;
        truncated |= site_truncated;
        calls.push(LspCallHierarchyCall {
            item,
            call_sites,
            certainty: Certainty::Inferred,
        });
    }
    Ok((calls, bounded_len, rejected, truncated))
}

fn ground_from_ranges(
    canonical_root: &Path,
    limits: &LspLimits,
    site_uri: &GroundedUri,
    from_ranges: Option<&Value>,
    cache: &mut SourceCache,
) -> Result<(Vec<LspLocation>, usize, bool), LspLiveError> {
    let Some(ranges) = from_ranges.and_then(Value::as_array) else {
        return Ok((Vec::new(), 0, false));
    };
    if limits.max_targets == 0 {
        return Ok((Vec::new(), 0, !ranges.is_empty()));
    }
    let raw_cap = limits.max_targets.saturating_mul(4).max(4096);
    let mut truncated = ranges.len() > raw_cap;
    let mut sites = Vec::new();
    let mut rejected = 0_usize;
    let Some(source) = cache.load(canonical_root, site_uri, limits.max_message_bytes) else {
        return Ok((Vec::new(), ranges.len().min(raw_cap), truncated));
    };
    for raw_range in ranges.iter().take(raw_cap) {
        let Ok(range) = serde_json::from_value::<LspRange>(raw_range.clone()) else {
            rejected += 1;
            continue;
        };
        match source.target_location(site_uri, range) {
            Some(loc) => sites.push(loc),
            None => rejected += 1,
        }
    }
    sort_and_dedup_locations(&mut sites);
    if sites.len() > limits.max_targets {
        sites.truncate(limits.max_targets);
        truncated = true;
    }
    Ok((sites, rejected, truncated))
}

pub(crate) fn finalize_calls(
    calls: &mut Vec<LspCallHierarchyCall>,
    raw_count: usize,
    max_items: usize,
    truncated: &mut bool,
) {
    calls.sort_by(|a, b| hierarchy_item_key(&a.item).cmp(&hierarchy_item_key(&b.item)));
    calls.dedup_by(|a, b| a.item == b.item && a.call_sites == b.call_sites);
    let certainty = classify_certainty(calls.len(), raw_count, Certainty::Inferred);
    if calls.len() > max_items {
        calls.truncate(max_items);
        *truncated = true;
    }
    for call in calls {
        call.certainty = certainty;
        call.item.location.certainty = certainty;
        for site in &mut call.call_sites {
            site.certainty = certainty;
        }
    }
}

pub(crate) fn ground_type_list(
    canonical_root: &Path,
    limits: &LspLimits,
    allow_external: bool,
    response: Value,
    cache: &mut SourceCache,
) -> Result<(Vec<LspHierarchyItem>, usize, usize, bool), LspLiveError> {
    let entries = match response {
        Value::Null => return Ok((Vec::new(), 0, 0, false)),
        Value::Array(entries) => entries,
        _ => {
            return Err(LspLiveError::Protocol(
                "expected type hierarchy array or null".to_owned(),
            ));
        }
    };
    let raw_cap = limits.max_targets.saturating_mul(4).max(4096);
    let truncated = entries.len() > raw_cap;
    let bounded_len = entries.len().min(raw_cap);
    let mut items = Vec::new();
    let mut rejected = 0_usize;
    for raw in entries.iter().take(bounded_len) {
        match ground_hierarchy_item(
            canonical_root,
            limits.max_message_bytes,
            allow_external,
            raw,
            cache,
        ) {
            Some((item, _)) => items.push(item),
            None => rejected += 1,
        }
    }
    Ok((items, bounded_len, rejected, truncated))
}

pub(crate) fn finalize_hierarchy_items(
    items: &mut Vec<LspHierarchyItem>,
    certainty: Certainty,
    max_items: usize,
    truncated: &mut bool,
) {
    items.sort_by(|a, b| hierarchy_item_key(a).cmp(&hierarchy_item_key(b)));
    items.dedup();
    if items.len() > max_items {
        items.truncate(max_items);
        *truncated = true;
    }
    for item in items {
        item.location.certainty = certainty;
    }
}

pub(crate) fn hierarchy_item_key(item: &LspHierarchyItem) -> (bool, &str, u64, u64, &str, u32) {
    (
        item.location.external,
        item.location.display_path(),
        item.location.byte_range.start(),
        item.location.byte_range.end(),
        &item.name,
        item.kind,
    )
}

fn sort_and_dedup_locations(locations: &mut Vec<LspLocation>) {
    locations.sort_by(|a, b| {
        a.external
            .cmp(&b.external)
            .then(a.display_path().cmp(b.display_path()))
            .then(a.byte_range.start().cmp(&b.byte_range.start()))
            .then(a.byte_range.end().cmp(&b.byte_range.end()))
    });
    locations.dedup();
}
