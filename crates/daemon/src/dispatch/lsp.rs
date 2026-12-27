use super::{DispatchContext, errors::map_daemon};
use crate::wire::{DiagnosticsParams, ResponseEnvelope, SemanticParams};

pub(super) fn run_semantic(
    ctx: &DispatchContext<'_>,
    req_id: &str,
    params: &SemanticParams,
) -> ResponseEnvelope {
    match ctx.lsp_pool.execute_semantic(&ctx.config.lsp(), params) {
        Ok(payload) => ResponseEnvelope::success(req_id, None, payload),
        Err(err) => ResponseEnvelope::error(req_id, map_daemon(&err), err.to_string()),
    }
}

pub(super) fn run_diagnostics(
    ctx: &DispatchContext<'_>,
    req_id: &str,
    params: &DiagnosticsParams,
) -> ResponseEnvelope {
    match ctx.lsp_pool.execute_diagnostics(&ctx.config.lsp(), params) {
        Ok(payload) => ResponseEnvelope::success(req_id, None, payload),
        Err(err) => ResponseEnvelope::error(req_id, map_daemon(&err), err.to_string()),
    }
}
