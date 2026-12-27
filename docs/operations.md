# Index operations

Rhumbly provides local index diagnostics and cleanup under FR-14 and the CLI contract in PRODUCT.md §5. Both commands use standard workspace discovery and the private index for that worktree or plain directory.

```text
rhumbly doctor [--repo PATH] [--format compact|json|jsonl]
rhumbly gc [--repo PATH] [--keep-generations N] [--vacuum] [--dry-run] [--format compact|json|jsonl]
```

## Doctor

Doctor opens the database read-only. It checks the workspace and stored root binding, file presence and readability, SQLite integrity and journal mode, schema compatibility (currently version 12), publication, and page statistics. It runs `PRAGMA integrity_check(1)` with a two-second interruption budget. The report warns if the integrity check reaches that budget. With no WAL file, SQLite may inspect the main file in immutable mode and report that WAL sidecars are missing.

- `healthy` means all checks executed successfully. Exit 0.
- `degraded` indicates a warning such as a missing or unindexed database, an older schema, inactive generations, or incomplete integrity inspection. Exit 0.
- `unhealthy` indicates a failure such as corruption, a newer or incomplete current schema, or a root binding mismatch. The report is still printed. Exit 1.
- Fatal errors such as failed workspace discovery or an unsafe index path produce diagnostics on stderr and exit 1.

`rhumbly.doctor.v1` contains `status` and an ordered `checks` array. Each check has `name`, `status` (`ok`, `warn`, or `fail`), `message`, and nullable `hint`. The report also contains `sizes` (bytes for `database`, `wal`, and `shm`), `journal_mode`, `schema_version`, `expected_schema_version`, `generations` (`active` ID and `inactive` count), and `pages` (`freelist_count`, `page_count`, and `page_size` in bytes). Unavailable measurements are null. The inactive count combines all generations outside the active publication because schema 8 has no publication history.

## Garbage collection

GC requires an existing, compatible WAL index bound to the discovered workspace. It always protects the published generation. `--keep-generations` is a positive integer, defaults to 2, and reserves one slot for the active generation. Extra slots retain inactive generations in descending generation ID order. Index publication retains the two newest generations for `rhumbly diff`; explicit GC may remove them.

`--dry-run` reports the eligible generation and file row counts from one read-only snapshot. Real pruning runs in one SQLite write transaction under the workspace index lock. It also removes unreferenced content and its derived cache rows. Existing SQLite readers can finish using their pinned snapshots.

`--vacuum` runs a truncating WAL checkpoint and VACUUM after pruning commits, then checkpoints the WAL again. With `--dry-run`, both checkpoint and vacuum are skipped. A busy checkpoint or failed VACUUM is reported on stderr and exits 1 after printing the committed pruning results. Successful runs and previews exit 0.

`rhumbly.gc.v1` contains `dry_run`, `active_generation` (nullable), `keep_generations`, `generations` and `file_rows` (removed or eligible counts), `vacuum_ran`, and `warnings`. The counts cover generation and file rows. Counted deletions free pages for SQLite to reuse, and file sizes can remain the same until compaction.

## Registry removal and purge

`rhumbly registry remove ID --registry PATH` removes only the registration; it
does not touch the project or its index. Add `--purge` to also remove the
project's Rhumbly-owned `index.sqlite` and SQLite WAL/SHM sidecars:

```sh
rhumbly registry remove service-a --registry ~/.config/rhumbly/registry.json --purge
```

Purge is local, explicit, and never deletes source files. Rhumbly derives the
index location from the registered workspace's discovered per-worktree data
directory, rejects symlinked or unexpected index paths, and holds the
workspace index lock while removing only the known database files. Structural,
semantic, and observation indexes all live inside `index.sqlite`; WAL/SHM
sidecars are removed with it. Rhumbly retains
the lock file for future synchronization and leaves unrelated files in that
directory untouched. An absent database is a successful no-op. A locked index
or unsafe path is an error; Rhumbly leaves the registry entry in place.

## Git working-tree status

`rhumbly status --git` adds sorted `staged`, `unstaged`, and `untracked` path
arrays to `rhumbly.status.v1`. It reads HEAD and the per-worktree Git index with
gix, then hashes eligible regular files under the workspace's normal ignore
and secret exclusions. It performs no network access or Git writes. Hashing
has a 64 MiB total budget. Oversized files or files beyond that budget are
reported as unstaged with a note rather than failing the whole status request.
`--limit`
caps the combined changed-path output at 200 by default (maximum 1000), and
`git_truncated` reports omitted paths. Oversized files that cannot be hashed
within the workspace walk limit cause an explicit error rather than a guessed
status.

Staged and unstaged arrays may both contain a path when it has staged changes
and additional worktree edits. Staged deletions remain visible even though
they are absent from the index. `rhumbly status` without `--git` retains its
existing index-freshness behavior.

Compact is the default human-readable format. JSON prints one versioned object, and JSONL prints the same object on one line. Both commands reserve stdout for results and send diagnostics to stderr. Invalid command-line arguments use Clap's exit code 2.
