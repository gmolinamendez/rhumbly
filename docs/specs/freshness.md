# Slice 11 spec: continuous indexing (FR-10, first increment)

## Goal

`rhumbly watch` keeps the published lexical and structural index current while a worktree changes. It detects edits, deletions, renames, branch switches, and watcher events that never arrived.

The one-shot `rhumbly index` command stays the way to publish a generation without a long-running process. There is no daemon in this increment (PRODUCT.md: the daemon is optional; the CLI must work without it).

Out of scope:
- semantic adapters, dependency or build invalidation, and the p95 freshness gate (PRODUCT.md §7). This increment always reports `semantic_not_updated`.
- a `daemon` crate, warm adapters, and MCP. `rhumbly watch` is a foreground process. MCP stays request/response.
- a schema migration. Publication still replaces one generation atomically through `publish_with_extractions`.
- symbol lineage. A rename updates the path. The watch event may say `renamed`; the store stays path-keyed.
- hashing every unchanged file. Status today skips a file whose size and mtime match. Watch keeps that shortcut for files the watcher did not mention.

## What exists

`rhumbly index` walks the workspace, hashes files, reuses extractions by content hash and extractor id, and publishes a new generation in one immediate SQLite transaction. The previous generation is deleted in that same transaction. Readers see the old generation or the new one.

`rhumbly status` walks metadata and classifies added, modified, and deleted paths. A size or mtime change is confirmed by a content hash, except for oversized files. A matching size and mtime is treated as unchanged, so an edit that preserves both can stay invisible. Unstable records stay stale until a later index. A Git revision change marks the report stale even when no path changed. A second writer gets `IndexLocked`.

## Command

```
rhumbly watch [--debounce MS] [--reconcile S]
```

- Foreground. It runs until SIGINT or SIGTERM, then exits 0 after releasing the writer lock. A publish in flight rolls back with the transaction. A failed publish exits non-zero and leaves the last committed generation in place.
- `--debounce` defaults to 200 ms and is capped at 60 s. Events inside the window become one reconcile.
- `--reconcile` defaults to 2 s and is capped at 60 s. Each interval runs a metadata compare even when no event arrived.
- `--repo` and `--format` stay the global options. `compact` prints one human line per published generation. `json` and `jsonl` print the versioned event. stdout carries events only.
- The process holds the existing index writer lock for its whole life. A concurrent `rhumbly index` or second `rhumbly watch` exits with the existing locked error. Queries do not take that lock.
- No published generation, or a root mismatch, exits non-zero with the same remedy as `rhumbly status` (`rhumbly init` / delete the foreign index). Watch does not create a workspace.

## Loop

1. **Hint.** A recursive directory watcher feeds paths into a coalesced set. The crate is `notify`, pinned, with default features reduced to what the watcher needs. Add it only after the supply-chain audit and `cargo deny`. If the watcher cannot start, watch exits non-zero rather than silently polling. The reconcile interval still runs when the watcher is up, so a missed event is not the only signal.
2. **Truth.** On debounce or interval, compare the worktree with the published generation the way `status` does, plus the Git revision. Paths the watcher hinted are hashed even when size and mtime match. Other paths keep the metadata shortcut.
3. **Skip.** When nothing was added, modified, deleted, or revision-changed, and every hinted path hashed equal, publish nothing and write nothing.
4. **Assemble.** Build the full file list for the next generation:
   - unchanged hashed files are copied from the published records, without reading bytes;
   - added and modified files go through the existing hasher and extractor, which already reuse a cache hit;
   - deleted paths are omitted;
   - unstable and unreadable files keep today's states and are retried on the next cycle.
5. **Publish.** Call `publish_with_extractions` once. The revision is the revision observed at the start of that cycle. Extraction ids do not change in this increment.
6. **Report.** Emit one event for that generation.

A branch switch is a revision change plus whatever paths differ. It uses the same assemble step. It does not walk a second indexing pipeline.

## Renames

Inside one cycle, a deleted path and an added path with the same content hash are one rename in the event (`from`, `to`). The published generation contains only `to`. Two adds with the same hash, or a delete whose hash matches a file that also changed, stay add and delete. Rename pairing is deterministic: sort by path, pair each deleted hash with the first unused add of that hash.

## Event

Schema `rhumbly.watch.v1`. One JSON object per line in `jsonl`. Field order is fixed.

- `schema`
- `generation`
- `revision` (string or null)
- `revision_changed` (bool)
- `added`, `modified`, `deleted`, `renamed` (path lists, sorted; `renamed` is `{from, to}`)
- `added_count`, `modified_count`, `deleted_count`, `renamed_count` (exact totals; the lists may be shorter)
- `unstable` (count)
- `extraction` (the existing extraction counters)
- `elapsed_ms`
- `semantic_not_updated` (always true in this increment)
- `reconcile` (`event` or `interval`, the reason this cycle ran)
- `truncated` (class names cut at the cap, or an empty list)

Lists are capped at 1,000 paths per class. `truncated` lists every class that exceeded the cap, in the order `added`, `modified`, `deleted`, `renamed`. It is an empty list when nothing is cut. Counts stay exact.

A cycle that only finishes an extraction skipped earlier still publishes and emits, with empty path lists. A modification-time change with the same bytes publishes once, also with empty path lists, so the next cycle can skip the file. A retry that leaves a file unstable does not publish.

`compact` prints `generation`, the four counts, `revision_changed`, and `elapsed_ms`.

## Bounds and failure

- Walk, hash, extraction, and total-byte limits stay the `rhumbly index` defaults. A cycle that would exceed the total byte limit fails the process; it does not publish a partial generation.
- The extraction deadline remains 120 s from the start of the cycle. Files not extracted in time stay for the next cycle, as they do for `rhumbly index`.
- Watcher errors after startup are written to stderr and the loop continues. The next interval reconcile covers the gap. Ten consecutive reconcile failures exit non-zero.
- The watcher drops on process exit (RAII). The lock file handle drops with it. This increment starts no indexer child process.
- Same-size, same-mtime edits that the watcher never reports stay invisible, which is the current status limit. The next `rhumbly index` still hashes those files.

## Tests

- An edit publishes one new generation and does not re-extract an unchanged file (cache counter).
- A delete removes the path. A same-bytes rename emits `renamed` and keeps one extraction cache hit.
- A revision change with no path change still publishes and sets `revision_changed`.
- A metadata change with no watcher event is published on the interval.
- A hinted path whose size and mtime match, but whose bytes differ, is hashed and published.
- An unhinted path whose size and mtime match is not read.
- A second writer gets the locked error. After a clean stop, `rhumbly index` can lock and publish.
- A failed publish leaves the previous generation queryable.
- `rhumbly index` behavior is unchanged when watch is not running.

No freshness latency number is claimed here. Measuring the §7 incremental gate waits for `rhumbly-eval` and a fixture built for that purpose.
