//! Live tool schemas and their mapping to the trust-gated CLI command.
use super::{
    Tool,
    arg::{Arg, Kind, LANGUAGE, PATH, arg},
};

const SEMANTIC_OPERATION: Arg = arg("operation", "operation", "", Kind::Choice);
const NEW_NAME: Arg = arg("new_name", "new_name", "new-name", Kind::Text);
const END_BYTE_OFFSET: Arg = arg(
    "end_byte_offset",
    "end_byte_offset",
    "end-offset",
    Kind::ByteOffset,
);
const SYMBOL: Arg = arg("symbol", "symbol", "symbol", Kind::Text);
const TRUST_LSP: Arg = arg("trust_lsp", "trust_lsp", "trust-lsp", Kind::True);
const SERVER: Arg = arg("server", "server", "server", Kind::Text);
const SERVER_ARGS: Arg = arg("server_args", "server_args", "server-arg", Kind::Strings);
const SEVERITY: Arg = arg("severity", "severity", "severity", Kind::Choice);
const DIRECTION: Arg = arg("direction", "direction", "direction", Kind::Choice);
const QUERY: Arg = arg("query", "query", "query", Kind::Text);
const WORKSPACE: Arg = arg("workspace", "workspace", "workspace", Kind::Bool);
const ALLOW_EXTERNAL_TARGETS: Arg = arg(
    "allow_external_targets",
    "allow_external_targets",
    "allow-external-targets",
    Kind::Bool,
);
const BYTE_OFFSET: Arg = arg(
    "byte_offset",
    "byte_offset",
    "byte-offset",
    Kind::ByteOffset,
);
const LINE: Arg = arg(
    "line",
    "line",
    "line",
    Kind::Integer {
        max: usize::MAX as u64,
    },
);
const COL: Arg = arg(
    "col",
    "col",
    "col",
    Kind::Integer {
        max: usize::MAX as u64,
    },
);
const TIMEOUT: Arg = arg(
    "timeout",
    "timeout",
    "timeout",
    Kind::Integer {
        max: crate::MAX_TIMEOUT_SECS,
    },
);
const LIVE_LIMIT: Arg = arg(
    "limit",
    "limit",
    "limit",
    Kind::Integer {
        max: crate::semantic::MAX_RESULTS as u64,
    },
);
const INCLUDE_DECLARATION: Arg = arg(
    "include_declaration",
    "include_declaration",
    "include-declaration",
    Kind::Bool,
);

pub(super) const SEMANTIC: Tool = Tool {
    name: "semantic",
    positionals: &[SEMANTIC_OPERATION],
    flags: &[
        PATH,
        LANGUAGE,
        SYMBOL,
        TRUST_LSP,
        SERVER,
        SERVER_ARGS,
        TIMEOUT,
        LIVE_LIMIT,
        BYTE_OFFSET,
        END_BYTE_OFFSET,
        NEW_NAME,
        LINE,
        COL,
        INCLUDE_DECLARATION,
        DIRECTION,
        QUERY,
        ALLOW_EXTERNAL_TARGETS,
    ],
    required_flags: &["trust_lsp"],
};

pub(super) const DIAGNOSTICS: Tool = Tool {
    name: "diagnostics",
    positionals: &[],
    flags: &[
        PATH,
        LANGUAGE,
        TRUST_LSP,
        SERVER,
        SERVER_ARGS,
        TIMEOUT,
        LIVE_LIMIT,
        SEVERITY,
        WORKSPACE,
        ALLOW_EXTERNAL_TARGETS,
    ],
    required_flags: &["trust_lsp"],
};
