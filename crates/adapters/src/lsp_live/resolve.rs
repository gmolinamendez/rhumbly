//! LSP result types, JSON-RPC response parsing, and workspace grounding.

use super::{
    documents::{LoadedSource, bounded_text},
    external::{GroundedUri, TargetScope, read_grounded_file},
};
use crate::{
    ExtractorId,
    lsp_live::{LspLimits, LspLiveError, LspRange},
};
use rhumbly_core::{ByteRange, Certainty, RelativePath};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;

/// Stable extractor identifier for facts obtained via the live LSP adapter.
pub const LIVE_LSP_EXTRACTOR: ExtractorId = ExtractorId("rhumbly.lsp.live/1");

/// Configuration for a [`crate::lsp_live::LiveLspClient`] session.
#[derive(Clone, Debug)]
pub struct LspClientConfig {
    /// LSP `languageId` sent with `textDocument/didOpen` (e.g. `"rust"`, `"csharp"`, `"php"`).
    pub language_id: String,
    /// Framing, notification, and wall-clock timeout bounds.
    pub limits: LspLimits,
    /// Optional server-specific `initializationOptions` JSON payload.
    pub initialization_options: Option<Value>,
    /// Allow read-only grounding of regular files outside the workspace root.
    pub allow_external_targets: bool,
}

impl LspClientConfig {
    /// Creates a client config with default [`LspLimits`] for `language_id`.
    pub fn new(language_id: impl Into<String>) -> Self {
        Self {
            language_id: language_id.into(),
            limits: LspLimits::default(),
            initialization_options: None,
            allow_external_targets: false,
        }
    }
}

/// A workspace-grounded (or opt-in external read-only) target location returned by a live LSP query.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LspLocation {
    /// Canonical repository-relative path inside the workspace, or `None` when `external` is `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<RelativePath>,
    /// Canonical external filesystem path when `external` is `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_path: Option<String>,
    /// `true` when this location was grounded read-only outside the workspace root.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
    /// Canonical UTF-8 byte range in the grounded file.
    #[serde(serialize_with = "super::documents::serialize_range")]
    pub byte_range: ByteRange,
    /// BLAKE3 digest of the grounded file.
    pub file_hash: String,
    /// One-based line.
    pub line: usize,
    /// One-based Unicode scalar column.
    pub column: usize,
    /// Extractor identity (`rhumbly.lsp.live/1`).
    pub extractor: ExtractorId,
    /// Fact certainty reported by the operation.
    pub certainty: Certainty,
}

impl LspLocation {
    /// Returns the repository-relative path, or canonical external path when `external` is `true`.
    pub fn display_path(&self) -> &str {
        self.path
            .as_ref()
            .map(RelativePath::as_str)
            .or(self.external_path.as_deref())
            .unwrap_or("")
    }
}

/// Outcome of a live LSP navigation request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LspNavigationResult {
    /// Validated in-workspace locations in deterministic order.
    pub locations: Vec<LspLocation>,
    /// Number of server-returned locations rejected for escaping workspace scope or invalid ranges.
    pub rejected_targets: usize,
    /// Overall query certainty, including `unresolved` when no target can be grounded.
    pub certainty: Certainty,
    /// Whether the result was capped by `max_targets`.
    #[serde(default)]
    pub truncated: bool,
}

pub(crate) struct RawTarget {
    pub(crate) uri: String,
    pub(crate) range: LspRange,
}

pub(crate) fn extract_rpc_result(mut msg: Value) -> Result<Value, LspLiveError> {
    if let Some(err_obj) = msg.get("error").filter(|e| !e.is_null()) {
        let code = err_obj
            .get("code")
            .and_then(Value::as_i64)
            .unwrap_or(-32603);
        let message = err_obj
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("unknown LSP error");
        let cause = message
            .strip_prefix("Exception [RuntimeException] ")
            .unwrap_or(message);
        if let Some(detail) = cause.strip_prefix("Dirty index file path ")
            && (detail.trim_end().ends_with(" cannot be created")
                || detail.contains(" cannot be created at "))
        {
            return Err(LspLiveError::ServerCacheUnwritable);
        }
        let message = bounded_text(message, 2048).replace(['\n', '\t'], " ");
        return Err(LspLiveError::RpcError { code, message });
    }
    Ok(msg
        .as_object_mut()
        .and_then(|obj| obj.remove("result"))
        .unwrap_or(Value::Null))
}

pub(crate) fn ground_locations(
    canonical_root: &Path,
    limits: &LspLimits,
    response: Value,
    target_certainty: Certainty,
    scope: TargetScope,
) -> Result<LspNavigationResult, LspLiveError> {
    ground_locations_with(
        canonical_root,
        limits,
        response,
        target_certainty,
        scope,
        read_grounded_file,
    )
}

fn ground_locations_with<F>(
    canonical_root: &Path,
    limits: &LspLimits,
    response: Value,
    target_certainty: Certainty,
    scope: TargetScope,
    mut read_file: F,
) -> Result<LspNavigationResult, LspLiveError>
where
    F: FnMut(&Path, &GroundedUri, usize) -> Result<String, LspLiveError>,
{
    let raw_cap = limits.max_targets.saturating_mul(4).max(4096);
    let (mut raw_targets, mut truncated) =
        parse_raw_targets(response, limits.max_targets, raw_cap)?;
    raw_targets.sort_by(|a, b| {
        a.uri
            .cmp(&b.uri)
            .then(a.range.start.line.cmp(&b.range.start.line))
            .then(a.range.start.character.cmp(&b.range.start.character))
            .then(a.range.end.line.cmp(&b.range.end.line))
            .then(a.range.end.character.cmp(&b.range.end.character))
    });
    let raw_count = raw_targets.len();
    let mut rejected_targets = 0_usize;
    let mut resolved = Vec::new();
    let mut file_cache = None;

    for target in raw_targets {
        match resolve_single_target(
            canonical_root,
            limits.max_message_bytes,
            scope,
            &mut file_cache,
            &mut read_file,
            &target,
        ) {
            Some(pair) => resolved.push(pair),
            None => rejected_targets += 1,
        }
    }

    resolved.sort_by(|a, b| {
        a.external
            .cmp(&b.external)
            .then(a.display_path().cmp(b.display_path()))
            .then(a.byte_range.start().cmp(&b.byte_range.start()))
            .then(a.byte_range.end().cmp(&b.byte_range.end()))
    });
    resolved.dedup();

    let certainty = classify_certainty(resolved.len(), raw_count, target_certainty);
    if resolved.len() > limits.max_targets {
        resolved.truncate(limits.max_targets);
        truncated = true;
    }
    for location in &mut resolved {
        location.certainty = certainty;
    }
    let locations = resolved;

    Ok(LspNavigationResult {
        locations,
        rejected_targets,
        certainty,
        truncated,
    })
}

fn resolve_single_target<F>(
    canonical_root: &Path,
    max_file_bytes: usize,
    scope: TargetScope,
    file_cache: &mut Option<(GroundedUri, Option<LoadedSource>)>,
    read_file: &mut F,
    target: &RawTarget,
) -> Option<LspLocation>
where
    F: FnMut(&Path, &GroundedUri, usize) -> Result<String, LspLiveError>,
{
    let grounded = scope.resolve(canonical_root, &target.uri).ok()?;
    if file_cache
        .as_ref()
        .is_none_or(|(cached, _)| *cached != grounded)
    {
        let source = read_file(canonical_root, &grounded, max_file_bytes)
            .ok()
            .map(LoadedSource::new);
        *file_cache = Some((grounded.clone(), source));
    }
    file_cache
        .as_ref()?
        .1
        .as_ref()?
        .target_location(&grounded, target.range)
}

fn parse_raw_targets(
    response: Value,
    max_targets: usize,
    raw_cap: usize,
) -> Result<(Vec<RawTarget>, bool), LspLiveError> {
    match response {
        Value::Null => Ok((Vec::new(), false)),
        Value::Object(_) => {
            if max_targets == 0 {
                Ok((Vec::new(), true))
            } else {
                Ok((vec![parse_target_object(&response)?], false))
            }
        }
        Value::Array(items) => {
            if max_targets == 0 {
                return Ok((Vec::new(), !items.is_empty()));
            }
            let truncated = items.len() > raw_cap;
            let targets = items
                .iter()
                .take(raw_cap)
                .map(parse_target_object)
                .collect::<Result<Vec<_>, _>>()?;
            Ok((targets, truncated))
        }
        _ => Err(LspLiveError::Protocol(
            "expected Location, Location[], or null".to_owned(),
        )),
    }
}

fn parse_target_object(obj: &Value) -> Result<RawTarget, LspLiveError> {
    if let (Some(uri), Some(range_val)) = (obj.get("uri").and_then(Value::as_str), obj.get("range"))
    {
        let range: LspRange = serde_json::from_value(range_val.clone())?;
        return Ok(RawTarget {
            uri: uri.to_owned(),
            range,
        });
    }
    if let Some(uri) = obj.get("targetUri").and_then(Value::as_str)
        && let Some(range_val) = obj
            .get("targetSelectionRange")
            .or_else(|| obj.get("targetRange"))
    {
        let range: LspRange = serde_json::from_value(range_val.clone())?;
        return Ok(RawTarget {
            uri: uri.to_owned(),
            range,
        });
    }
    Err(LspLiveError::Protocol(
        "LSP target object missing uri/range".to_owned(),
    ))
}

pub(super) const fn classify_certainty(
    resolved_count: usize,
    raw_count: usize,
    target_certainty: Certainty,
) -> Certainty {
    if resolved_count == 0 {
        Certainty::Unresolved
    } else if matches!(target_certainty, Certainty::Inferred)
        && (raw_count > 1 || resolved_count > 1)
    {
        Certainty::Candidate
    } else {
        target_certainty
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use crate::lsp_live::uri::path_to_file_uri;
    use serde_json::json;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn ground_locations_caches_file_reads_and_caps_target_count() {
        let dir = TempDir::new().expect("tempdir");
        fs::create_dir_all(dir.path().join("src")).expect("mkdir");
        let file_path = dir.path().join("src/lib.rs");
        fs::write(&file_path, "pub fn a() {}\npub fn b() {}\n").expect("write");
        let canon = fs::canonicalize(dir.path()).expect("canon");
        let rel = RelativePath::new("src/lib.rs").expect("rel");
        let uri = path_to_file_uri(&canon, Some(&rel)).expect("uri");

        let response = json!([
            {"uri": uri, "range": {"start": {"line": 0, "character": 7}, "end": {"line": 0, "character": 8}}},
            {"uri": uri, "range": {"start": {"line": 1, "character": 7}, "end": {"line": 1, "character": 8}}},
            {"uri": uri, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}},
        ]);

        let scope = TargetScope::new(&canon, &rel, false);
        let mut reads = 0_usize;
        let limits = LspLimits::default();
        let result = ground_locations_with(
            &canon,
            &limits,
            response.clone(),
            Certainty::Inferred,
            scope,
            |r, p, m| {
                reads += 1;
                read_grounded_file(r, p, m)
            },
        )
        .expect("grounded");
        assert_eq!(reads, 1, "expected cached read across 3 targets");
        assert_eq!(result.locations.len(), 3);
        assert!(!result.truncated);

        let capped = LspLimits {
            max_targets: 2,
            ..LspLimits::default()
        };
        let capped_result = ground_locations_with(
            &canon,
            &capped,
            response,
            Certainty::Inferred,
            scope,
            read_grounded_file,
        )
        .expect("graceful truncation");
        assert!(capped_result.truncated);
        assert_eq!(capped_result.locations.len(), 2);
    }
}
