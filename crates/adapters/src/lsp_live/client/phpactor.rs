//! Startup options that keep Phpactor from running repository code.

use serde_json::{Value, json};

/// Replaces the repository's `[lsp.init_options.php]` table for Phpactor and for any PHP
/// server Rhumbly does not recognize. Other servers ignore these Phpactor-specific keys.
///
/// Phpactor merges these options over every parameter, including the paths of tools it
/// runs, so repository values are never forwarded. By default it also loads the project's
/// generated Composer maps with `require`; its own index finds classes without them.
/// Diagnostics and code actions stay in the server process because Phpactor's worker
/// processes do not inherit these options and would load the Composer maps again.
pub(super) fn startup_options() -> Value {
    json!({
        "composer.enable": false,
        "language_server.diagnostic_outsource": false,
        "language_server.code_action_outsource": false,
        "language_server_configuration.auto_config": false,
    })
}
