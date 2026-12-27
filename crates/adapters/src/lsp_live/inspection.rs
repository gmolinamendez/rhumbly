//! Grounded hover and document symbol results.

use super::{
    LIVE_LSP_EXTRACTOR, LspLiveError, LspLocation, LspRange,
    documents::{LoadedSource, bounded_text},
    encoding::lsp_range_to_byte_range,
    external::{GroundedUri, read_grounded_file, resolve_uri_target},
};
use crate::ExtractorId;
use rhumbly_core::{ByteRange, Certainty, RelativePath};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, ops::Deref, path::Path};

const MAX_HOVER_BYTES: usize = 8 * 1024;
const MAX_SYMBOL_DEPTH: usize = 16;

#[derive(Clone, Debug, Serialize)]
/// Result of a hover query at a point in a workspace document.
pub struct LspHoverResult {
    pub hover: Option<LspHover>,
}

#[derive(Clone, Debug, Serialize)]
/// Normalized hover text and the source snapshot that grounds it.
pub struct LspHover {
    pub path: RelativePath,
    pub text: String,
    #[serde(serialize_with = "super::documents::serialize_optional_range")]
    pub byte_range: Option<ByteRange>,
    pub file_hash: String,
    pub extractor: ExtractorId,
    pub certainty: Certainty,
}

#[derive(Clone, Debug, Serialize)]
/// Grounded symbols from one document symbol request.
pub struct LspDocumentSymbolResult {
    pub symbols: Vec<LspDocumentSymbol>,
    pub rejected_symbols: usize,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Clone, Debug, Serialize)]
/// One grounded symbol, including any nested symbols supplied by the server.
pub struct LspDocumentSymbol {
    #[serde(flatten)]
    pub location: LspLocation,
    pub name: String,
    pub kind: u32,
    pub children: Vec<Self>,
}

impl Deref for LspDocumentSymbol {
    type Target = LspLocation;

    fn deref(&self) -> &Self::Target {
        &self.location
    }
}

pub(super) fn ground_hover(
    path: &RelativePath,
    source: LoadedSource,
    response: Value,
) -> Result<LspHoverResult, LspLiveError> {
    let contents = &response["contents"];
    let text = if let Some(items) = contents.as_array() {
        items
            .iter()
            .filter_map(hover_text)
            .collect::<Vec<_>>()
            .join("\n\n")
    } else {
        hover_text(contents).unwrap_or_default()
    };
    let text = bounded_text(&text, MAX_HOVER_BYTES);
    if text.is_empty() {
        return Ok(LspHoverResult { hover: None });
    }
    let byte_range = response
        .get("range")
        .filter(|value| !value.is_null())
        .map(|range| {
            let range = serde_json::from_value(range.clone())?;
            lsp_range_to_byte_range(&source.text, range).ok_or(LspLiveError::InvalidPosition)
        })
        .transpose()?;
    Ok(LspHoverResult {
        hover: Some(LspHover {
            path: path.clone(),
            text,
            byte_range,
            file_hash: source.hash,
            extractor: LIVE_LSP_EXTRACTOR,
            certainty: Certainty::VerifiedStatic,
        }),
    })
}

fn hover_text(value: &Value) -> Option<String> {
    let text = value.as_str().or_else(|| value["value"].as_str())?;
    Some(bounded_text(text, MAX_HOVER_BYTES))
}

pub(super) struct SymbolGrounder<'a> {
    pub root: &'a Path,
    pub path: &'a RelativePath,
    pub max_file_bytes: usize,
    pub max_symbols: usize,
    pub allow_external_targets: bool,
    pub files: BTreeMap<GroundedUri, LoadedSource>,
    pub visited: usize,
    pub rejected: usize,
    pub truncated: bool,
}

impl SymbolGrounder<'_> {
    pub(super) fn symbols(
        &mut self,
        items: &[Value],
        depth: usize,
    ) -> Result<Vec<LspDocumentSymbol>, LspLiveError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        if self.visited >= self.max_symbols {
            self.truncated = true;
            return Ok(Vec::new());
        }
        if depth >= MAX_SYMBOL_DEPTH {
            return Err(LspLiveError::Protocol(
                "document symbol depth exceeds limit".to_owned(),
            ));
        }
        let mut symbols = Vec::new();
        for item in items {
            if self.visited >= self.max_symbols {
                self.truncated = true;
                break;
            }
            self.visited += 1;
            let Some((location, name, kind)) = self.symbol(item) else {
                self.rejected += 1;
                continue;
            };
            let children = self.symbols(
                item["children"].as_array().map_or(&[], Vec::as_slice),
                depth + 1,
            )?;
            symbols.push(LspDocumentSymbol {
                location,
                name,
                kind,
                children,
            });
        }
        if items.iter().all(|item| item.get("location").is_some()) {
            symbols.sort_by(|left, right| symbol_key(left).cmp(&symbol_key(right)));
        }
        Ok(symbols)
    }

    fn symbol(&mut self, item: &Value) -> Option<(LspLocation, String, u32)> {
        let (target, range) = if let Some(location) = item.get("location") {
            (
                resolve_uri_target(
                    self.root,
                    location["uri"].as_str()?,
                    self.allow_external_targets,
                )
                .ok()?,
                &location["range"],
            )
        } else {
            (GroundedUri::Workspace(self.path.clone()), &item["range"])
        };
        let range: LspRange = serde_json::from_value(range.clone()).ok()?;
        if !self.files.contains_key(&target) {
            let text = read_grounded_file(self.root, &target, self.max_file_bytes).ok()?;
            let primary = GroundedUri::Workspace(self.path.clone());
            self.files.retain(|cached, _| *cached == primary);
            self.files.insert(target.clone(), LoadedSource::new(text));
        }
        let location = self.files.get(&target)?.target_location(&target, range)?;
        let name = bounded_text(item["name"].as_str()?, 512);
        let kind = u32::try_from(item["kind"].as_u64()?).ok()?;
        Some((location, name, kind))
    }
}

fn symbol_key(symbol: &LspDocumentSymbol) -> (bool, &str, u64, u64, &str, u32) {
    (
        symbol.external,
        symbol.display_path(),
        symbol.byte_range.start(),
        symbol.byte_range.end(),
        &symbol.name,
        symbol.kind,
    )
}
