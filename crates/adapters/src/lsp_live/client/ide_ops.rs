//! Call hierarchy, type hierarchy, workspace symbols, and workspace diagnostics on [`LiveLspClient`].

use super::LiveLspClient;
use crate::lsp_live::{
    HierarchyDirection, LspCallHierarchyCall, LspCallHierarchyResult, LspHierarchyItem,
    LspLiveError, LspLocation, LspTypeHierarchyResult, LspWorkspaceSymbolResult,
    encoding::byte_offset_to_utf16_position,
    hierarchy::{
        SourceCache, finalize_calls, finalize_hierarchy_items, ground_call_list, ground_type_list,
        parse_prepared_items,
    },
    resolve::classify_certainty,
    uri::{path_to_file_uri, read_workspace_file},
    workspace_ops::ground_workspace_symbols,
};
use rhumbly_core::{Certainty, RelativePath};
use serde_json::json;

const MAX_PREPARED_ITEMS: usize = 16;

impl LiveLspClient {
    /// Queries `textDocument/prepareCallHierarchy` and `callHierarchy/incomingCalls` / `outgoingCalls`.
    pub fn call_hierarchy(
        &mut self,
        path: &RelativePath,
        byte_offset: usize,
        direction: HierarchyDirection,
    ) -> Result<LspCallHierarchyResult, LspLiveError> {
        if matches!(
            direction,
            HierarchyDirection::Supertypes | HierarchyDirection::Subtypes
        ) {
            return Err(LspLiveError::Protocol(
                "invalid direction for call hierarchy; expected incoming, outgoing, or both"
                    .to_owned(),
            ));
        }
        let (source, input_hash, uri, position) = self.prepare_point_query(path, byte_offset)?;
        let _ = &source;
        let deadline = self.request_deadline()?;
        let prep_resp = self.send_request_until(
            "textDocument/prepareCallHierarchy",
            json!({ "textDocument": { "uri": uri }, "position": position }),
            deadline,
        )?;

        let mut cache = SourceCache::new();
        let allow_external = self.config.allow_external_targets;
        let limits = self.config.limits;
        let (prepared, mut rejected_targets, mut truncated) = parse_prepared_items(
            &self.canonical_root,
            &limits,
            allow_external,
            prep_resp,
            &mut cache,
        )?;
        let raw_items_count = prepared.len();
        let mut items: Vec<LspHierarchyItem> = prepared.iter().map(|p| p.item.clone()).collect();

        let mut incoming = Vec::new();
        let mut outgoing = Vec::new();
        let mut raw_incoming_count = 0_usize;
        let mut raw_outgoing_count = 0_usize;

        if prepared.len() > MAX_PREPARED_ITEMS {
            truncated = true;
        }
        for prep in prepared.iter().take(MAX_PREPARED_ITEMS) {
            if incoming.len() + outgoing.len() >= limits.max_targets {
                truncated = true;
                break;
            }
            if direction.wants_incoming() {
                let resp = self.send_request_until(
                    "callHierarchy/incomingCalls",
                    json!({ "item": prep.raw }),
                    deadline,
                )?;
                let (calls, raw_len, rej, trunc) = ground_call_list(
                    &self.canonical_root,
                    &limits,
                    allow_external,
                    resp,
                    None,
                    "from",
                    &mut cache,
                )?;
                raw_incoming_count += raw_len;
                rejected_targets += rej;
                truncated |= trunc;
                incoming.extend(calls);
            }
            if direction.wants_outgoing() {
                if incoming.len() + outgoing.len() >= limits.max_targets {
                    truncated = true;
                    break;
                }
                let resp = self.send_request_until(
                    "callHierarchy/outgoingCalls",
                    json!({ "item": prep.raw }),
                    deadline,
                )?;
                let (calls, raw_len, rej, trunc) = ground_call_list(
                    &self.canonical_root,
                    &limits,
                    allow_external,
                    resp,
                    Some(&prep.uri),
                    "to",
                    &mut cache,
                )?;
                raw_outgoing_count += raw_len;
                rejected_targets += rej;
                truncated |= trunc;
                outgoing.extend(calls);
            }
        }

        let incoming_budget = limits.max_targets;
        finalize_calls(
            &mut incoming,
            raw_incoming_count,
            incoming_budget,
            &mut truncated,
        );
        let outgoing_budget = limits.max_targets.saturating_sub(incoming.len());
        finalize_calls(
            &mut outgoing,
            raw_outgoing_count,
            outgoing_budget,
            &mut truncated,
        );

        let item_certainty = classify_certainty(items.len(), raw_items_count, Certainty::Inferred);
        finalize_hierarchy_items(
            &mut items,
            item_certainty,
            limits.max_targets,
            &mut truncated,
        );

        let total_calls = incoming.len() + outgoing.len();
        let total_raw = raw_incoming_count + raw_outgoing_count;
        let certainty = classify_certainty(total_calls, total_raw, Certainty::Inferred);

        let result = LspCallHierarchyResult {
            items,
            incoming,
            outgoing,
            rejected_targets,
            certainty,
            truncated,
        };
        self.verify_call_hierarchy_fresh(path, &input_hash, &result)?;
        Ok(result)
    }

    /// Queries `textDocument/prepareTypeHierarchy` and `typeHierarchy/supertypes` / `subtypes`.
    pub fn type_hierarchy(
        &mut self,
        path: &RelativePath,
        byte_offset: usize,
        direction: HierarchyDirection,
    ) -> Result<LspTypeHierarchyResult, LspLiveError> {
        if matches!(
            direction,
            HierarchyDirection::Incoming | HierarchyDirection::Outgoing
        ) {
            return Err(LspLiveError::Protocol(
                "invalid direction for type hierarchy; expected supertypes, subtypes, or both"
                    .to_owned(),
            ));
        }
        let (source, input_hash, uri, position) = self.prepare_point_query(path, byte_offset)?;
        let _ = &source;
        let deadline = self.request_deadline()?;
        let prep_resp = self.send_request_until(
            "textDocument/prepareTypeHierarchy",
            json!({ "textDocument": { "uri": uri }, "position": position }),
            deadline,
        )?;

        let mut cache = SourceCache::new();
        let allow_external = self.config.allow_external_targets;
        let limits = self.config.limits;
        let (prepared, mut rejected_targets, mut truncated) = parse_prepared_items(
            &self.canonical_root,
            &limits,
            allow_external,
            prep_resp,
            &mut cache,
        )?;
        let raw_items_count = prepared.len();
        let mut items: Vec<LspHierarchyItem> = prepared.iter().map(|p| p.item.clone()).collect();

        let mut supertypes = Vec::new();
        let mut subtypes = Vec::new();
        let mut raw_super_count = 0_usize;

        if prepared.len() > MAX_PREPARED_ITEMS {
            truncated = true;
        }
        for prep in prepared.iter().take(MAX_PREPARED_ITEMS) {
            if supertypes.len() + subtypes.len() >= limits.max_targets {
                truncated = true;
                break;
            }
            if direction.wants_supertypes() {
                let resp = self.send_request_until(
                    "typeHierarchy/supertypes",
                    json!({ "item": prep.raw }),
                    deadline,
                )?;
                let (found, raw_len, rej, trunc) = ground_type_list(
                    &self.canonical_root,
                    &limits,
                    allow_external,
                    resp,
                    &mut cache,
                )?;
                raw_super_count += raw_len;
                rejected_targets += rej;
                truncated |= trunc;
                supertypes.extend(found);
            }
            if direction.wants_subtypes() {
                if supertypes.len() + subtypes.len() >= limits.max_targets {
                    truncated = true;
                    break;
                }
                let resp = self.send_request_until(
                    "typeHierarchy/subtypes",
                    json!({ "item": prep.raw }),
                    deadline,
                )?;
                let (found, _, rej, trunc) = ground_type_list(
                    &self.canonical_root,
                    &limits,
                    allow_external,
                    resp,
                    &mut cache,
                )?;
                rejected_targets += rej;
                truncated |= trunc;
                subtypes.extend(found);
            }
        }

        let sup_certainty =
            classify_certainty(supertypes.len(), raw_super_count, Certainty::Inferred);
        finalize_hierarchy_items(
            &mut supertypes,
            sup_certainty,
            limits.max_targets,
            &mut truncated,
        );
        let sub_budget = limits.max_targets.saturating_sub(supertypes.len());
        finalize_hierarchy_items(
            &mut subtypes,
            Certainty::Candidate,
            sub_budget,
            &mut truncated,
        );

        let item_certainty = classify_certainty(items.len(), raw_items_count, Certainty::Inferred);
        finalize_hierarchy_items(
            &mut items,
            item_certainty,
            limits.max_targets,
            &mut truncated,
        );

        let certainty = if supertypes.is_empty() && subtypes.is_empty() {
            Certainty::Unresolved
        } else if !subtypes.is_empty() {
            Certainty::Candidate
        } else {
            sup_certainty
        };

        let result = LspTypeHierarchyResult {
            items,
            supertypes,
            subtypes,
            rejected_targets,
            certainty,
            truncated,
        };
        self.verify_type_hierarchy_fresh(path, &input_hash, &result)?;
        Ok(result)
    }

    /// Queries `workspace/symbol` and grounds returned locations bounded by `limits.max_targets`.
    pub fn workspace_symbols(
        &mut self,
        query: &str,
    ) -> Result<LspWorkspaceSymbolResult, LspLiveError> {
        let response = self.send_request("workspace/symbol", json!({ "query": query }))?;
        let result = ground_workspace_symbols(
            &self.canonical_root,
            &self.config.limits,
            self.config.allow_external_targets,
            response,
        )?;
        self.verify_locations_fresh(result.symbols.iter().map(|s| &s.location), None)?;
        Ok(result)
    }

    fn prepare_point_query(
        &self,
        path: &RelativePath,
        byte_offset: usize,
    ) -> Result<(String, String, String, crate::lsp_live::LspPosition), LspLiveError> {
        let max_bytes = self.config.limits.max_message_bytes;
        let source = read_workspace_file(&self.canonical_root, path, max_bytes)?;
        self.check_opened_source(path, &source)?;
        let position = byte_offset_to_utf16_position(&source, byte_offset)
            .ok_or(LspLiveError::InvalidPosition)?;
        let uri = path_to_file_uri(&self.canonical_root, Some(path))?;
        let input_hash = blake3::hash(source.as_bytes()).to_hex().to_string();
        Ok((source, input_hash, uri, position))
    }

    fn verify_call_hierarchy_fresh(
        &self,
        path: &RelativePath,
        input_hash: &str,
        result: &LspCallHierarchyResult,
    ) -> Result<(), LspLiveError> {
        let iter = result
            .items
            .iter()
            .map(|i| &i.location)
            .chain(call_locations(&result.incoming))
            .chain(call_locations(&result.outgoing));
        self.verify_locations_fresh(iter, Some((path, input_hash)))
    }

    fn verify_type_hierarchy_fresh(
        &self,
        path: &RelativePath,
        input_hash: &str,
        result: &LspTypeHierarchyResult,
    ) -> Result<(), LspLiveError> {
        let iter = result
            .items
            .iter()
            .chain(result.supertypes.iter())
            .chain(result.subtypes.iter())
            .map(|i| &i.location);
        self.verify_locations_fresh(iter, Some((path, input_hash)))
    }

    pub(super) fn verify_locations_fresh<'a>(
        &self,
        locations: impl Iterator<Item = &'a LspLocation>,
        primary: Option<(&RelativePath, &str)>,
    ) -> Result<(), LspLiveError> {
        for location in locations {
            let Some(loc_path) = location.path.as_ref() else {
                continue;
            };
            if let Some((path, input_hash)) = primary
                && loc_path == path
                && location.file_hash != input_hash
            {
                return Err(LspLiveError::SourceChanged);
            }
            if self
                .opened_docs
                .get(loc_path)
                .is_some_and(|doc| location.file_hash != doc.hash.to_hex().as_str())
            {
                return Err(LspLiveError::SourceChanged);
            }
        }
        Ok(())
    }
}

fn call_locations(calls: &[LspCallHierarchyCall]) -> impl Iterator<Item = &LspLocation> {
    calls
        .iter()
        .flat_map(|c| std::iter::once(&c.item.location).chain(c.call_sites.iter()))
}
