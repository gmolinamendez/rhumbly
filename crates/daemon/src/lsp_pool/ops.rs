use crate::{
    DaemonError,
    wire::{DiagnosticsParams, SemanticParams, WireSemanticOperation},
};
use rhumbly_adapters::lsp_live::{
    HierarchyDirection, LiveLspClient, LspDiagnosticSeverity, LspDocumentSymbol, LspLimits,
    LspLiveError, LspServerPreset, ServerTrust, read_workspace_file,
};
use rhumbly_core::{Language, RelativePath};
use std::{path::Path, str::FromStr, time::Duration};

use super::{LspRequestConfig, LspSessionKey};

const MAX_LSP_LIMIT: usize = 1024;

pub(super) fn authorize_lsp(
    config: &LspRequestConfig<'_>,
    server: Option<&str>,
    server_args: &[String],
    allow_external_targets: bool,
) -> Result<(), DaemonError> {
    if !config.trust_lsp {
        return Err(DaemonError::Unauthorized(
            "language server execution requires daemon --trust-lsp".to_owned(),
        ));
    }
    if (server.is_some() || !server_args.is_empty()) && !config.allow_lsp_server_override {
        return Err(DaemonError::Unauthorized(
            "server overrides require daemon --allow-lsp-server-override".to_owned(),
        ));
    }
    if allow_external_targets && !config.allow_external_targets {
        return Err(DaemonError::Unauthorized(
            "external targets require daemon --allow-external-targets".to_owned(),
        ));
    }
    Ok(())
}

pub(super) fn normalize_limit(limit: Option<usize>) -> Result<usize, DaemonError> {
    match limit {
        Some(0) => Err(DaemonError::InvalidRequest(
            "limit must be at least 1".to_owned(),
        )),
        Some(value) => Ok(value.min(MAX_LSP_LIMIT)),
        None => Ok(MAX_LSP_LIMIT),
    }
}

pub(super) fn resolve_target_and_preset(
    path: Option<&str>,
    language: Option<&str>,
    allow_language_only: bool,
) -> Result<(Option<RelativePath>, LspServerPreset), DaemonError> {
    let parsed_lang = language
        .map(|text| {
            Language::from_str(text).map_err(|err| DaemonError::InvalidRequest(err.to_string()))
        })
        .transpose()?;
    match path {
        Some(raw) => {
            let rel = RelativePath::new(raw)?;
            if let (Some(lang), Some(path_lang)) = (parsed_lang, Language::for_path(&rel))
                && lang != path_lang
            {
                return Err(DaemonError::InvalidRequest(format!(
                    "language `{}` conflicts with path `{rel}`",
                    lang.as_str()
                )));
            }
            Ok((Some(rel.clone()), LspServerPreset::for_path(&rel)))
        }
        None if allow_language_only => {
            let Some(lang) = parsed_lang else {
                return Err(DaemonError::InvalidRequest(
                    "workspace operation requires path or language".to_owned(),
                ));
            };
            Ok((None, LspServerPreset::for_language(lang)))
        }
        None => Err(DaemonError::InvalidRequest(
            "operation requires path".to_owned(),
        )),
    }
}

pub(super) fn resolve_trust_for_preset(
    preset: LspServerPreset,
    server: Option<&str>,
    server_args: &[String],
    repo_root: &Path,
) -> Result<(LspSessionKey, ServerTrust), DaemonError> {
    let trust = preset.approve(server, server_args.to_vec(), repo_root)?;
    Ok((session_key(preset, &trust)?, trust))
}

pub(super) fn session_key(
    preset: LspServerPreset,
    trust: &ServerTrust,
) -> Result<LspSessionKey, DaemonError> {
    let ServerTrust::ExplicitlyApproved { command, args, .. } = trust else {
        return Err(DaemonError::Lsp(LspLiveError::UntrustedServer));
    };
    Ok(LspSessionKey {
        language_id: preset.language_id.to_owned(),
        command: command.clone(),
        args: args.clone(),
    })
}

pub(super) fn effective_lsp_timeout(
    requested_ms: Option<u64>,
    config_timeout: Duration,
) -> Duration {
    match requested_ms {
        Some(ms) if ms > 0 => Duration::from_millis(ms).min(config_timeout),
        _ => config_timeout,
    }
}

pub(super) fn run_semantic_op(
    client: &mut LiveLspClient,
    rel_path: Option<&RelativePath>,
    source: Option<&str>,
    params: &SemanticParams,
    limit: usize,
) -> Result<serde_json::Value, LspLiveError> {
    if params.operation == WireSemanticOperation::Rename && !client.supports_rename() {
        return Ok(crate::unavailable_lsp_result(
            Some(params.operation),
            rhumbly_adapters::lsp_live::LspReason::UnsupportedMethod,
        ));
    }
    client.reconcile_opened_docs(rel_path)?;
    if let (Some(path), Some(text)) = (rel_path, source) {
        client.sync_document(path, text)?;
    }
    let value = match (params.operation, rel_path, params.byte_offset) {
        (WireSemanticOperation::WorkspaceSymbols, _, _) => {
            let query = params.query.as_deref().unwrap_or("");
            let mut result = client.workspace_symbols(query)?;
            if result.symbols.len() > limit {
                result.truncated = true;
                result.symbols.truncate(limit);
            }
            serde_json::to_value(result)?
        }
        (WireSemanticOperation::Symbols, Some(path), _) => {
            let mut result = client.document_symbols(path)?;
            let mut remaining = limit;
            if limit_symbols(&mut result.symbols, &mut remaining) {
                result.truncated = true;
            }
            serde_json::to_value(result)?
        }
        (WireSemanticOperation::Hover, Some(path), Some(offset)) => {
            serde_json::to_value(client.hover(path, offset)?)?
        }
        (WireSemanticOperation::CallHierarchy, Some(path), Some(offset)) => {
            let dir: HierarchyDirection = params
                .direction
                .map_or(HierarchyDirection::Both, Into::into);
            let mut result = client.call_hierarchy(path, offset, dir)?;
            limit_pair(
                &mut result.incoming,
                &mut result.outgoing,
                &mut result.truncated,
                limit,
            );
            serde_json::to_value(result)?
        }
        (WireSemanticOperation::TypeHierarchy, Some(path), Some(offset)) => {
            let dir: HierarchyDirection = params
                .direction
                .map_or(HierarchyDirection::Both, Into::into);
            let mut result = client.type_hierarchy(path, offset, dir)?;
            limit_pair(
                &mut result.supertypes,
                &mut result.subtypes,
                &mut result.truncated,
                limit,
            );
            serde_json::to_value(result)?
        }
        (WireSemanticOperation::Rename, Some(path), Some(offset)) => {
            let name = params
                .new_name
                .as_deref()
                .ok_or(LspLiveError::InvalidNewName)?;
            serde_json::to_value(client.rename_preview(path, offset, name, limit)?)?
        }
        (WireSemanticOperation::CodeActions, Some(path), Some(offset)) => {
            let end = params.end_byte_offset.unwrap_or(offset);
            serde_json::to_value(client.code_actions_preview(path, offset, end, limit)?)?
        }
        (WireSemanticOperation::QuickFix, Some(path), Some(offset)) => {
            let end = params.end_byte_offset.unwrap_or(offset);
            serde_json::to_value(client.quick_fix_preview(path, offset, end, limit)?)?
        }
        (WireSemanticOperation::OrganizeImports, Some(path), _) => {
            serde_json::to_value(client.organize_imports_preview(path, limit)?)?
        }
        (WireSemanticOperation::Format, Some(path), _) => {
            serde_json::to_value(client.format_preview(path, limit)?)?
        }
        (op, Some(path), Some(offset)) => {
            let mut result = match op {
                WireSemanticOperation::Definition => client.definition(path, offset)?,
                WireSemanticOperation::References => {
                    client.references(path, offset, params.include_declaration)?
                }
                WireSemanticOperation::Implementation => client.implementation(path, offset)?,
                WireSemanticOperation::TypeDefinition => client.type_definition(path, offset)?,
                _ => return Err(LspLiveError::InvalidPosition),
            };
            if result.locations.len() > limit {
                result.truncated = true;
                result.locations.truncate(limit);
            }
            serde_json::to_value(result)?
        }
        _ => return Err(LspLiveError::InvalidPosition),
    };
    if let (Some(path), Some(text)) = (rel_path, source) {
        verify_source_unchanged(client.workspace_root(), path, text)?;
    }
    Ok(crate::annotate_lsp_result(
        value,
        client.server_reported_no_project(),
    ))
}

pub(super) fn run_diagnostics_op(
    client: &mut LiveLspClient,
    rel_path: Option<&RelativePath>,
    source: Option<&str>,
    params: &DiagnosticsParams,
    limit: usize,
) -> Result<serde_json::Value, LspLiveError> {
    let mut result = if params.workspace {
        client.reconcile_opened_docs(None)?;
        client.workspace_diagnostics()?
    } else {
        let path = rel_path.ok_or(LspLiveError::InvalidPosition)?;
        let text = source.ok_or(LspLiveError::InvalidPosition)?;
        client.reconcile_opened_docs(Some(path))?;
        client.sync_document(path, text)?;
        let res = client.diagnostics(path)?;
        verify_source_unchanged(client.workspace_root(), path, text)?;
        res
    };
    if let Some(sev) = params.severity {
        let target: LspDiagnosticSeverity = sev.into();
        result.diagnostics.retain(|item| item.severity == target);
    }
    if result.diagnostics.len() > limit {
        result.truncated = true;
        result.diagnostics.truncate(limit);
    }
    Ok(crate::annotate_lsp_result(
        serde_json::to_value(result)?,
        client.server_reported_no_project(),
    ))
}

fn verify_source_unchanged(
    root: &Path,
    rel_path: &RelativePath,
    source: &str,
) -> Result<(), LspLiveError> {
    let current = read_workspace_file(root, rel_path, LspLimits::default().max_message_bytes)?;
    if current != source {
        return Err(LspLiveError::SourceChanged);
    }
    Ok(())
}

fn limit_symbols(symbols: &mut Vec<LspDocumentSymbol>, remaining: &mut usize) -> bool {
    let mut truncated = false;
    symbols.retain_mut(|symbol| {
        if *remaining == 0 {
            truncated = true;
            return false;
        }
        *remaining -= 1;
        if limit_symbols(&mut symbol.children, remaining) {
            truncated = true;
        }
        true
    });
    truncated
}

fn limit_pair<A, B>(first: &mut Vec<A>, second: &mut Vec<B>, truncated: &mut bool, limit: usize) {
    if first.len() > limit {
        first.truncate(limit);
        second.clear();
        *truncated = true;
    } else {
        let remaining = limit - first.len();
        if second.len() > remaining {
            second.truncate(remaining);
            *truncated = true;
        }
    }
}
