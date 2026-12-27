# Runtime trace evidence

Rhumbly ingests local OTLP JSON files with `rhumbly traces ingest FILE` and lists
stored observations with `rhumbly traces list [--limit N] [--strict]`. It has no
network listener. Index the workspace before ingesting a trace.

The parser accepts the OTLP JSON `resourceSpans[].scopeSpans[].spans[]` shape.
Files are limited to 10 MiB, each input to 100,000 spans, and each span to
1,000 attributes. Only the span name, code filepath/function/line/byte range,
parent span ID, trace digest/source name, counts, timestamps and mapping
metadata are retained. Other attribute values are discarded. A span
name is kept only when it equals the name of an indexed symbol in the mapped
file, or is a dotted or `::`-separated identifier of at most 128 bytes whose
segments (at most 64 bytes each) do not start with a known token prefix or look
random. Every other name, including URL paths, becomes `[redacted]`. This check
is a heuristic, not a guarantee: secrets shaped like ordinary identifiers can
pass, mainly short ones (roughly 20 characters or fewer) and mixed-case strings
without digits. Do not ingest traces whose span names carry secrets. Control characters in OTLP text
fields are rejected or discarded. `redactions` counts discarded attributes and redacted names.

`code.filepath` is accepted only when it resolves inside the discovered
workspace and matches an eligible, indexed source path. Absolute paths are
converted to repository-relative paths. Source reads do not follow symlinks,
and Rhumbly applies its normal ignore and secret exclusions. Line numbers are
one-based; `code.start_byte`/`code.end_byte` (or camel-case equivalents) are
half-open byte offsets.

Mapping certainty describes the span-to-symbol match, not a call relationship:

- `inferred`: a supplied byte range or line resolves to exactly one symbol in
  the pinned generation and current file bytes match the generation's hash.
- `candidate`: a function-name-only match, or a location match where the hash
  does not match.
- `unresolved`: no unique symbol match.

The schema-11 `observation` table is separate from semantic and structural
edges. Its `evidence_kind` is always `observed_runtime`; observations never
promote, merge with, or change static edges. Re-ingesting the same trace digest into the same snapshot is a no-op
reported as `already_ingested`; duplicate span IDs inside one trace are stored
once. Observations for unchanged mapped file hashes are carried to each newly
published generation. Changed-file rows remain stale on their original
snapshot until it is garbage-collected. Each listed row includes its snapshot
and source revision when available, mapped file hash and canonical
byte range when known, extractor, and mapping certainty. A validated source
path and its pinned hash may still be retained for an `unresolved` row; the
certainty makes clear that no unique symbol mapping was established.
Ingest and listing refuse an index bound to another workspace root. Matching
spans to symbols has a 30-second limit; a trace that exceeds it fails and
records nothing.
If a trace's rows remain stale on an older retained generation, re-ingesting
that same trace is still a no-op; stale rows remain until collection. Re-run
ingest after GC to map the trace against the active generation.

Staleness is checked against both the active generation and current mapped
file bytes. A missing file, changed hash, or file too large to verify is
reported as `stale`. `--strict` refuses stale rows in `traces list`, callers,
callees, and impact. These query commands show observations in a distinct
`observed` section; static certainty counts and graph edges do not include
them. The trace list is bounded to 1,000 rows, with 200 by default, and current
file verification is capped at 64 MiB per listing.

For correlation, OTLP attributes may include `code.filepath`, `code.lineno`,
`code.function`, `code.start_byte`, `code.end_byte`, and optional
`code.filehash`. Unrecognized attributes are not retained. The trace digest
identifies the exact input file; Rhumbly stores only its basename as the source
label, not the supplied trace path.

The OTLP parser has bounded proptest coverage. A dedicated libFuzzer target is
deferred: the separate `fuzz/` workspace uses nightly Rust, while stable CI
does not build fuzz targets.
