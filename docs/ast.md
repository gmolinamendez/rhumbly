# Syntax trees

Use `rhumbly ast src/lib.rs --byte-offset 40 --end-offset 120 --depth 8 --budget 4096` to inspect syntax in a workspace file (FR-11, FR-12). The MCP `ast` tool accepts the same options as `path`, `byte_offset`, `end_offset`, `depth` and `budget` parameters.

The `rhumbly.ast.v1` result includes the workspace-relative path, language, revision, BLAKE3 file hash and extractor. A flat pre-order list gives each node's kind, half-open UTF-8 byte range, named flag, field name and depth. Supplying only `--byte-offset` selects a point. A range includes intersecting nodes and their ancestors. All formats emit one JSON record. The byte budget covers the entire record and its newline. `truncated` signals a depth, node or output limit.

Rhumbly uses the configured Tree-sitter grammars for Rust, C#, PHP, TypeScript, JavaScript, Python and Go. The command reads current workspace bytes and requires no index or language server.
