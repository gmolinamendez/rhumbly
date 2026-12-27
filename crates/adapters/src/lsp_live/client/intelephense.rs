//! Intelephense keeps a cache per workspace and indexes the workspace after the handshake.
//!
//! It rewrites the cache in place while other servers of the same workspace may read it. A server
//! that reads a half-written cache treats the missing files as indexed and reports existing types
//! as undefined. A cache of its own for each server is the only safe setup.

use super::LiveLspClient;
use crate::lsp_live::LspLiveError;
use serde_json::{Value, json};
use tempfile::TempDir;

/// Creates a private cache folder and points `options` to it. The folder lives as long as the
/// returned guard.
pub(super) fn use_private_cache(options: &mut Option<Value>) -> Result<TempDir, LspLiveError> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("rhumbly-intelephense-");
    // The cache describes the source code, and other users can read a shared temporary folder.
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let cache = builder.tempdir()?;
    let options = options.get_or_insert_with(|| json!({}));
    if !options.is_object() {
        *options = json!({});
    }
    options["storagePath"] = json!(cache.path());
    Ok(cache)
}

impl LiveLspClient {
    /// Drops reports from before the end of the index: they miss types that were not indexed yet.
    /// The server reports every open file again after this message.
    pub(super) fn drop_reports_before_index(&mut self, method: &str, params: &Value) {
        let index_finished = method == "window/logMessage"
            && params["message"]
                .as_str()
                .is_some_and(|message| message.starts_with("Indexer: Indexing finished"));
        if index_finished && self.readiness.indexes_workspace {
            self.published.clear();
        }
    }
}
