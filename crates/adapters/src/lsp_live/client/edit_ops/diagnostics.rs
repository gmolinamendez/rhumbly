//! LSP-native diagnostic context for code actions.

use super::{EditDocument, LiveLspClient, LspLiveError, LspRange};
use crate::lsp_live::{client::rpc::IncomingCounters, lsp_range_to_byte_range};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const MAX_PUSH_WAIT: Duration = Duration::from_secs(2);

const MAX_DIAGNOSTIC_BYTES: usize = 128 * 1024;

impl LiveLspClient {
    pub(super) fn action_diagnostics(
        &mut self,
        doc: &EditDocument<'_>,
        deadline: Instant,
        wait_for_push: bool,
        diagnostic_filter: Option<&dyn Fn(&Value) -> bool>,
    ) -> Result<Vec<Value>, LspLiveError> {
        let mut counters = IncomingCounters::default();
        while let Ok(message) = self.rx.try_recv() {
            self.handle_incoming(message?, None, deadline, &mut counters)?;
        }
        let pulled = if self.edit_capabilities.pull_diagnostics {
            match self.send_request_until(
                "textDocument/diagnostic",
                json!({"textDocument": {"uri": doc.uri}}),
                deadline,
            ) {
                Ok(response) => Some(response),
                Err(LspLiveError::RpcError { code: -32601, .. }) => None,
                Err(err) => return Err(err),
            }
        } else {
            None
        };
        let pulled_items = pulled
            .as_ref()
            .and_then(|report| report["items"].as_array());
        let use_pulled = pulled_items.is_some_and(|items| {
            diagnostic_filter.is_none_or(|predicate| items.iter().any(predicate))
        });
        let pushed = if !use_pulled && wait_for_push && self.opened_docs.contains_key(doc.path) {
            let now = Instant::now();
            let cap = if diagnostic_filter.is_some() {
                MAX_PUSH_WAIT * 2
            } else {
                MAX_PUSH_WAIT
            };
            let wait = (deadline.saturating_duration_since(now) / 2).min(cap);
            self.receive_published_matching(doc.path, now + wait, diagnostic_filter)?
        } else {
            None
        };
        let items = if use_pulled {
            pulled_items
        } else {
            pushed.as_ref()
        }
        .or_else(|| self.published.get(doc.path).map(|entry| &entry.items));
        select_diagnostics(doc, items, self.config.limits.max_targets)
    }
}

fn select_diagnostics(
    doc: &EditDocument<'_>,
    items: Option<&Vec<Value>>,
    limit: usize,
) -> Result<Vec<Value>, LspLiveError> {
    let selected =
        lsp_range_to_byte_range(&doc.source, doc.range).ok_or(LspLiveError::InvalidPosition)?;
    let mut remaining = MAX_DIAGNOSTIC_BYTES;
    let mut diagnostics = Vec::new();
    for item in items.into_iter().flatten() {
        if diagnostics.len() == limit {
            break;
        }
        let Ok(range) = serde_json::from_value::<LspRange>(item["range"].clone()) else {
            continue;
        };
        let Some(range) = lsp_range_to_byte_range(&doc.source, range) else {
            continue;
        };
        let overlaps = if selected.start() == selected.end() {
            range.start() <= selected.start() && selected.start() <= range.end()
        } else if range.start() == range.end() {
            selected.start() <= range.start() && range.start() < selected.end()
        } else {
            range.start() < selected.end() && selected.start() < range.end()
        };
        if overlaps {
            let mut item = item.clone();
            if let Some(fields) = item.as_object_mut() {
                fields.retain(|_, value| !value.is_null());
            }
            let bytes = serde_json::to_vec(&item)?.len() + 1;
            if bytes <= remaining {
                remaining -= bytes;
                diagnostics.push(item);
            }
        }
    }
    Ok(diagnostics)
}
