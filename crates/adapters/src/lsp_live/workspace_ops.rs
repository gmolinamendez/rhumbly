//! Grounded `workspace/symbol` and `workspace/diagnostic` response handling.

use super::{
    LspDiagnostic, LspDiagnosticOrigin, LspDiagnosticsResult, LspLimits, LspLiveError, LspLocation,
    LspPosition, LspRange,
    diagnostics::{diagnostic_key, ground_one},
    documents::bounded_text,
    external::resolve_uri_target,
    hierarchy::SourceCache,
    laravel_auth::forwarded_call_note,
};
use serde::Serialize;
use serde_json::Value;
use std::{ops::Deref, path::Path};

const MAX_WORKSPACE_SYMBOL_TEXT_BYTES: usize = 512;

/// One grounded symbol returned by `workspace/symbol`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LspWorkspaceSymbol {
    /// Grounded source location of the symbol.
    #[serde(flatten)]
    pub location: LspLocation,
    /// Symbol name.
    pub name: String,
    /// LSP `SymbolKind` numeric tag.
    pub kind: u32,
    /// Optional enclosing container symbol name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container_name: Option<String>,
}

impl Deref for LspWorkspaceSymbol {
    type Target = LspLocation;

    fn deref(&self) -> &Self::Target {
        &self.location
    }
}

/// Outcome of a `workspace/symbol` request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LspWorkspaceSymbolResult {
    /// Grounded workspace symbols in deterministic order.
    pub symbols: Vec<LspWorkspaceSymbol>,
    /// Number of returned symbols rejected during grounding.
    pub rejected_targets: usize,
    /// Whether results were bounded by `max_targets`.
    #[serde(default)]
    pub truncated: bool,
}

struct RawWorkspaceSymbol<'a> {
    name: String,
    kind: u32,
    container_name: Option<String>,
    uri: &'a str,
    range: LspRange,
}

pub(crate) fn ground_workspace_symbols(
    canonical_root: &Path,
    limits: &LspLimits,
    allow_external: bool,
    response: Value,
) -> Result<LspWorkspaceSymbolResult, LspLiveError> {
    let items = match &response {
        Value::Null => {
            return Ok(LspWorkspaceSymbolResult {
                symbols: Vec::new(),
                rejected_targets: 0,
                truncated: false,
            });
        }
        Value::Array(items) => items.as_slice(),
        _ => {
            return Err(LspLiveError::Protocol(
                "expected workspace symbol array or null".to_owned(),
            ));
        }
    };
    if limits.max_targets == 0 {
        return Ok(LspWorkspaceSymbolResult {
            symbols: Vec::new(),
            rejected_targets: 0,
            truncated: !items.is_empty(),
        });
    }

    let raw_cap = limits.max_targets.saturating_mul(4).max(4096);
    let mut truncated = items.len() > raw_cap;
    let mut rejected_targets = 0_usize;
    let mut parsed = Vec::new();
    for item in items.iter().take(raw_cap) {
        match parse_workspace_symbol(item) {
            Some(raw) => parsed.push(raw),
            None => rejected_targets += 1,
        }
    }
    parsed.sort_by(|a, b| {
        a.uri
            .cmp(b.uri)
            .then(a.range.start.line.cmp(&b.range.start.line))
            .then(a.range.start.character.cmp(&b.range.start.character))
            .then(a.name.cmp(&b.name))
            .then(a.kind.cmp(&b.kind))
    });

    let mut cache = SourceCache::new();
    let mut symbols = Vec::new();
    for raw in parsed {
        let Ok(target) = resolve_uri_target(canonical_root, raw.uri, allow_external) else {
            rejected_targets += 1;
            continue;
        };
        let Some(source) = cache.load(canonical_root, &target, limits.max_message_bytes) else {
            rejected_targets += 1;
            continue;
        };
        let Some(location) = source.target_location(&target, raw.range) else {
            rejected_targets += 1;
            continue;
        };
        symbols.push(LspWorkspaceSymbol {
            location,
            name: raw.name,
            kind: raw.kind,
            container_name: raw.container_name,
        });
    }

    symbols.sort_by(|a, b| workspace_symbol_key(a).cmp(&workspace_symbol_key(b)));
    symbols.dedup();
    if symbols.len() > limits.max_targets {
        symbols.truncate(limits.max_targets);
        truncated = true;
    }

    Ok(LspWorkspaceSymbolResult {
        symbols,
        rejected_targets,
        truncated,
    })
}

fn parse_workspace_symbol(item: &Value) -> Option<RawWorkspaceSymbol<'_>> {
    let name = bounded_text(
        item.get("name").and_then(Value::as_str)?,
        MAX_WORKSPACE_SYMBOL_TEXT_BYTES,
    );
    let kind = u32::try_from(item.get("kind").and_then(Value::as_u64)?).ok()?;
    let container_name = item
        .get("containerName")
        .and_then(Value::as_str)
        .map(|text| bounded_text(text, MAX_WORKSPACE_SYMBOL_TEXT_BYTES))
        .filter(|text| !text.is_empty());
    let location = item.get("location")?;
    let uri = location.get("uri").and_then(Value::as_str)?;
    let range = match location.get("range").filter(|v| !v.is_null()) {
        Some(range_val) => serde_json::from_value(range_val.clone()).ok()?,
        None => LspRange {
            start: LspPosition {
                line: 0,
                character: 0,
            },
            end: LspPosition {
                line: 0,
                character: 0,
            },
        },
    };
    Some(RawWorkspaceSymbol {
        name,
        kind,
        container_name,
        uri,
        range,
    })
}

fn workspace_symbol_key(
    sym: &LspWorkspaceSymbol,
) -> (bool, &str, u64, u64, &str, u32, Option<&str>) {
    (
        sym.location.external,
        sym.location.display_path(),
        sym.location.byte_range.start(),
        sym.location.byte_range.end(),
        &sym.name,
        sym.kind,
        sym.container_name.as_deref(),
    )
}

pub(crate) fn ground_workspace_diagnostics(
    canonical_root: &Path,
    limits: &LspLimits,
    allow_external: bool,
    response: Value,
) -> Result<LspDiagnosticsResult, LspLiveError> {
    if response.is_null() {
        return Ok(LspDiagnosticsResult {
            diagnostics: Vec::new(),
            rejected_diagnostics: 0,
            source: None,
            truncated: false,
            unsupported: false,
        });
    }
    let reports = response
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            LspLiveError::Protocol("expected workspace diagnostic report with items".to_owned())
        })?;
    if limits.max_targets == 0 {
        let has_any = reports.iter().any(|r| {
            r.get("items")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
        });
        return Ok(LspDiagnosticsResult {
            diagnostics: Vec::new(),
            rejected_diagnostics: 0,
            source: Some(LspDiagnosticOrigin::Pull),
            truncated: has_any,
            unsupported: false,
        });
    }

    let raw_cap = limits.max_targets.saturating_mul(4).max(4096);
    let mut truncated = reports.len() > raw_cap;
    let mut sorted_reports: Vec<(&str, &Value)> = Vec::new();
    let mut rejected_diagnostics = 0_usize;
    for report in reports.iter().take(raw_cap) {
        if let Some(uri) = report.get("uri").and_then(Value::as_str) {
            sorted_reports.push((uri, report));
        } else {
            rejected_diagnostics += report
                .get("items")
                .and_then(Value::as_array)
                .map_or(1, |items| items.len().max(1));
        }
    }
    sorted_reports.sort_by_key(|(a, _)| *a);

    let mut cache = SourceCache::new();
    let mut diagnostics: Vec<LspDiagnostic> = Vec::new();
    let mut examined = 0_usize;

    for (uri, report) in sorted_reports {
        if report.get("kind").and_then(Value::as_str) == Some("unchanged") {
            continue;
        }
        let Some(items) = report.get("items").and_then(Value::as_array) else {
            continue;
        };
        let Ok(target) = resolve_uri_target(canonical_root, uri, allow_external) else {
            rejected_diagnostics += items.len();
            continue;
        };
        let Some(source) = cache.load(canonical_root, &target, limits.max_message_bytes) else {
            rejected_diagnostics += items.len();
            continue;
        };
        for item in items {
            if examined >= raw_cap {
                truncated = true;
                break;
            }
            examined += 1;
            match ground_one(&target, source, item) {
                Some(mut diag) => {
                    diag.note = forwarded_call_note(canonical_root, &source.text, &diag);
                    diagnostics.push(diag);
                }
                None => rejected_diagnostics += 1,
            }
        }
        if examined >= raw_cap {
            break;
        }
    }

    diagnostics.sort_by(|left, right| diagnostic_key(left).cmp(&diagnostic_key(right)));
    if diagnostics.len() > limits.max_targets {
        diagnostics.truncate(limits.max_targets);
        truncated = true;
    }

    Ok(LspDiagnosticsResult {
        diagnostics,
        rejected_diagnostics,
        source: Some(LspDiagnosticOrigin::Pull),
        truncated,
        unsupported: false,
    })
}
