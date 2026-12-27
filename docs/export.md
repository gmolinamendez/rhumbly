# Snapshot export

`rhumbly export [--format jsonl|json] [--repo PATH] [--rev REV] [--limit N] [--timeout MS] [--strict]`

Rhumbly reads one published generation in a read-only SQLite transaction. `--rev`
accepts a Git revision that resolves to the revision recorded by that
generation. The generation can include indexed working-tree edits. A different
revision fails with an error. An uninitialized workspace or missing publication
is unavailable and exits nonzero with a diagnostic on stderr.

## Schema `rhumbly.export.v1`

JSON contains a versioned envelope with `snapshot`, `results`, and `truncation`.
JSONL is the default. Its first line has `type: "snapshot"`, `snapshot`, and
`truncation`. Each later line contains one result. Every JSONL line carries the
same `schema` identifier.

The snapshot identifies the `generation`, Git `revision` (null for plain
directories or an unborn Git HEAD), and `freshness`. Its `coverage` counts indexed
files, supported-language files, extracted files, partial extractions (a subset
of extracted files), and failed extractions before applying export bounds.

Results are ordered by repository-relative path in byte order. Each file record
precedes its symbols and references, which are ordered by stored extractor and
ordinal. Every record carries `path`, `file_hash` (BLAKE3), and `language`.

| `type` | Additional fields |
|---|---|
| `file` | `size` in bytes. The hash is null for oversized or unstable files. The language is null for unsupported extensions. |
| `symbol` | Document-scoped `id`, `qualified_name`, `kind`, `range`, `extractor`, and `certainty`. |
| `reference` | Call-site `name`, nullable `enclosing_symbol` ID, `kind`, `range`, `extractor`, and `certainty`. |

Ranges are half-open byte offsets in the indexed file. Symbol IDs are opaque
and scoped to the snapshot. Schema 8 stores definitions and call sites as
`explicit` syntactic observations. A callee spelling carries no resolved target
or runtime dispatch claim.

## Bounds, freshness, and scope

`--limit` counts all result records together and defaults to 10,000. The header
is outside the limit. `truncation.truncated` and `truncation.reason` report
whether collection stopped early because of `limit` or `query_timeout`. The
default timeout is 10,000 ms. Rhumbly checks the deadline between files and
records and can interrupt a running SQLite query. If the deadline expires
before snapshot metadata is available, the command exits nonzero.

The freshness check compares the worktree against the pinned generation.
`fresh` means the check matched, `partial` means the check was incomplete, and
`stale` means a difference was found. Strict mode requires verified freshness
before returning results. A non-strict stale export describes the indexed
bytes, with records limited to paths still eligible in the current workspace.
When the scope check times out, a non-strict export can return a partial header
with zero records.

Rhumbly reuses its workspace ignore and secret exclusions, validates
repository-relative paths, and omits symlinks and files outside the workspace.
The wire format contains metadata and extracted names. It includes no source
bodies, snippets, secret-file records, or absolute workspace paths. Export
performs no indexing, migration, or network access.
