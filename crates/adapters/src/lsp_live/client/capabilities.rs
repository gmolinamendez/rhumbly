//! Optional request providers advertised by the server at initialization.

use super::LiveLspClient;
use crate::lsp_live::LspLiveError;

impl LiveLspClient {
    pub(super) fn check_method_capability(&self, method: &str) -> Result<(), LspLiveError> {
        let provider = match method {
            "textDocument/prepareCallHierarchy" => "callHierarchyProvider",
            "textDocument/prepareTypeHierarchy" => "typeHierarchyProvider",
            "textDocument/prepareRename" | "textDocument/rename" => "renameProvider",
            "textDocument/codeAction" | "codeAction/resolve" => "codeActionProvider",
            "textDocument/formatting" => "documentFormattingProvider",
            "textDocument/rangeFormatting" => "documentRangeFormattingProvider",
            "textDocument/onTypeFormatting" => "documentOnTypeFormattingProvider",
            _ => return Ok(()),
        };
        let capability = &self.capabilities[provider];
        if capability == true || capability.is_object() {
            Ok(())
        } else {
            Err(LspLiveError::UnsupportedMethod)
        }
    }
}
