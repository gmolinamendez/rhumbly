//! Warm semantic requests and the alternate PHP rename session.

use super::{
    LspPool, LspRequestConfig, LspSessionKey, describe_outcome,
    ops::{
        authorize_lsp, effective_lsp_timeout, normalize_limit, resolve_target_and_preset,
        resolve_trust_for_preset, run_semantic_op, session_key,
    },
    validate::validate_semantic_params,
};
use crate::{DaemonError, ResponsePayload, SemanticParams, WireSemanticOperation};
use rhumbly_adapters::lsp_live::{
    LspLimits, LspLiveError, ServerTrust, byte_offset_to_utf16_position, read_workspace_file,
};
use rhumbly_core::RelativePath;
use serde_json::json;
use std::path::Path;

impl LspPool {
    /// Executes a trusted semantic request using a warm session.
    pub fn execute_semantic(
        &self,
        config: &LspRequestConfig<'_>,
        params: &SemanticParams,
    ) -> Result<ResponsePayload, DaemonError> {
        self.ensure_repo_root(config.repo_root)?;
        authorize_lsp(
            config,
            params.server.as_deref(),
            &params.server_args,
            params.allow_external_targets,
        )?;
        let limit = normalize_limit(params.limit)?;
        validate_semantic_params(params)?;
        let (rel_path, preset) = resolve_target_and_preset(
            params.path.as_deref(),
            params.language.as_deref(),
            params.operation == crate::wire::WireSemanticOperation::WorkspaceSymbols,
        )?;
        let source = load_source(config.repo_root, params, rel_path.as_ref())?;
        let (key, trust) = resolve_trust_for_preset(
            preset,
            params.server.as_deref(),
            &params.server_args,
            config.repo_root,
        )?;
        let timeout = effective_lsp_timeout(params.timeout_ms, config.request_timeout);
        let run = |key: &LspSessionKey, trust: &ServerTrust| {
            describe_outcome(
                self.with_session(
                    key,
                    trust,
                    config.repo_root,
                    timeout,
                    params.allow_external_targets,
                    |client| {
                        run_semantic_op(client, rel_path.as_ref(), source.as_deref(), params, limit)
                    },
                ),
                Some(params.operation),
            )
        };
        let mut result = run(&key, &trust)?;
        if params.operation == WireSemanticOperation::Rename
            && result["unsupported"] == true
            && let Some(trust) =
                preset.php_rename_fallback(params.server.as_deref(), config.repo_root)?
        {
            result = run(&session_key(preset, &trust)?, &trust)?;
            result["server"] = json!("phpactor");
        }
        Ok(ResponsePayload::Semantic { result })
    }
}

fn load_source(
    root: &Path,
    params: &SemanticParams,
    path: Option<&RelativePath>,
) -> Result<Option<String>, DaemonError> {
    let Some(path) = path.filter(|_| params.operation != WireSemanticOperation::WorkspaceSymbols)
    else {
        return Ok(None);
    };
    let text = read_workspace_file(root, path, LspLimits::default().max_message_bytes)?;
    if params
        .byte_offset
        .is_some_and(|offset| byte_offset_to_utf16_position(&text, offset).is_none())
    {
        return Err(LspLiveError::InvalidPosition.into());
    }
    Ok(Some(text))
}
