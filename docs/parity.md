# Rhumbly capability parity

Rhumbly is checked against the capabilities that coding agents expect from a code graph
server (`graph.*`) and from an IDE (`ide.*`). The [capability inventory](../eval/parity/capabilities.toml) names
each scoped capability, its Rhumbly mapping, and its target milestone. The
fixtures test that Rhumbly returns the expected facts for a small scenario in Rust,
C#, PHP, TypeScript, JavaScript, Python, and Go. The facts in each
[`expected.toml`](../eval/fixtures/parity/) were written from the fixture source.

Run the suite from the workspace root.

```sh
cargo test -p rhumbly-cli --test parity
```

The suite prints the matrix and reads the checked-in
[baseline](../eval/parity/baseline.toml). A baseline `pass` regresses if it becomes
`fail`, `missing`, `unsupported`, or `pass-heavy`. A missing optional server is `skip` and its
reason appears below the matrix. Existing failures stay visible in the baseline.
Language-server probes use the local Rhumbly server preset and its usual trust
checks on temporary copies of the dependency-free fixtures. Intelephense's
free tier lacks call hierarchy, rename, quick fixes and import organization.
When it reports one of these four PHP rows as unsupported, the probe runs again
with `--server phpactor` and the cell records that result; without `phpactor`
the cell is skipped as a missing server. No other row falls back. A failing LSP probe
is retried once on a fresh fixture, and the retry determines the cell result.
An indexer that is found but cannot launch on the host (exit 127, a missing
interpreter such as `php`; exit 150, a .NET host without `DOTNET_ROOT`) is a
skip with the reason, so a plain `cargo test --workspace` stays green on a
partially provisioned machine. Set `RHUMBLY_PARITY_REQUIRE_SCIP=1` to make those
cells failures; the macOS CI job sets it because its runner provisions every
indexer. Any other indexer failure (crash, timeout, bad output) is always `fail`.

Set `RHUMBLY_PARITY_REQUIRE_LSP=1` to record missing-server cells as failures
and fail the suite even when the baseline did not record a pass for those cells.

To refresh the checked-in [matrix](../eval/parity/matrix.md) after reviewing the
results, run:

```sh
PATH="$HOME/.dotnet:$HOME/.dotnet/tools:$HOME/.local/share/rhumbly-eval-tools/go/go1.26.6/go/bin:$HOME/.local/share/rhumbly-eval-tools/launchers:$PATH" \
DOTNET_ROOT="$HOME/.dotnet" \
XDG_CONFIG_HOME="$HOME/.local/share/rhumbly-eval-tools/xdg" \
RHUMBLY_PARITY_REQUIRE_SCIP=1 RHUMBLY_PARITY_WRITE=1 \
cargo test -p rhumbly-cli --test parity
```

The full eval PATH and config make the Go and C# SCIP probes available. Do not
update the baseline for unchanged or regressed cells; the matrix records the
fixture development signal, not release evaluation results.

## M2 indexed semantic rows

The four `rhumbly.verified_*` rows share one isolated semantic index per fixture
and run independently of the LSP probes. The harness runs
`rhumbly index --semantic --trust-tool --semantic-languages <language>` with a
60-second indexer deadline. Each row's `needs` table names the required SCIP
indexer for each language. Rhumbly uses its normal trusted PATH and user-level
`[semantic.tools]` resolution. See the [semantic tool setup](semantic.md#generate-scip-during-indexing)
for canonical tool paths and npm launchers. On the maintainer workstation and
the macOS runner the indexers come from `~/.local/share/rhumbly-eval-tools`:
launcher scripts in `launchers/`, a user-owned Go toolchain in
`go/go1.26.6/go/bin` on PATH, `DOTNET_ROOT=~/.dotnet` with `~/.dotnet` and
`~/.dotnet/tools` (for `csharp-ls`) first on PATH so an older system .NET SDK
cannot load the project, and an eval-only Rhumbly
config selected with `XDG_CONFIG_HOME=~/.local/share/rhumbly-eval-tools/xdg`
whose `[semantic.tools]` names each indexer. The C# fixture targets `net10.0`
because offline indexing needs a reference pack that ships with the SDK. The PHP fixture includes a
handwritten dependency-free Composer autoloader and package metadata for
`scip-php`.

The probes match the hand-labeled function and direct call by path, source range,
and position. References, callers and callees must return `verified_static`.
The definition probe checks the grounded definition of a `verified_static`
target returned by `rhumbly callees`. The structural `rhumbly symbol` report
carries syntactic provenance. A missing trusted indexer is reported as a skip
with the resolution reason. A failed or timed-out indexer fails the four cells
with the indexing reason. The M2 exit criterion requires all four rows to pass
for all seven languages.

The `graph.query_graph` probe uses this isolated semantic fixture. It requires a
verified direct-call edge and separately requires source-grounded
`candidate`/`inferred` `implements` or `extends` evidence linking the fixture
implementation to its base. It checks every result row; it never treats a
verified interface call as proof of runtime dispatch. The Rust fixture uses an
explicit trait implementation; the JavaScript fixture uses class inheritance.
Go's `scip-go` supplies an implementation relation for implicit interface
satisfaction, which Rhumbly projects as `candidate` type-hierarchy evidence.
Any `verified_static` `implements` or `extends` edge in the results fails the
probe in every language. This capability requires an available SCIP indexer
for the fixture language.

| Cell | Meaning |
|---|---|
| `pass` | Rhumbly returned the expected fixture facts. |
| `pass-heavy` | The facts matched and Rhumbly stdout exceeded the recorded reference size. |
| `fail` | The command or its result failed the fixture check. |
| `missing` | The inventory has no Rhumbly command for this capability. |
| `unsupported` | The language server reported an unsupported method. |
| `skip` | A required external executable was unavailable. |
| — | The capability is out of scope for that language. |

Numbers after a status are raw Rhumbly JSON stdout bytes and `rhumbly-code-v1` tokens.
Rows and columns have a fixed order. Payload sizes can vary with the fixture
temporary path, index elapsed time, and server responses. M1 records Rhumbly sizes
only. Optional `reference_bytes` entries are keyed by language and are empty in
M1, so `pass-heavy` is reserved for future reference captures. These fixture
results are development signals. Replacement requires the broader coverage and
size checks described in the plan.

## M4 code health

The inspections and lint rows exercise the same bounded diagnostic sweep.
They check whether the language server reports the labeled error, grouped by
file. The mapping covers the checks exposed by the configured language server.
Its scope is limited to LSP diagnostics.

Formatting deliberately introduces whitespace at a labeled call in an isolated
fixture copy. The probe checks the grounded edits and confirms that Rhumbly
preserves the file. The quick-fix probe asks for fixes on the unused import
line: the deliberate type error (a string assigned to an integer) has no quick
fix in rust-analyzer, gopls or tsserver, so it could never pass. gopls and
Pyright offered no quick fix for the unused import either, so those cells fail.
The import-organization probe requires an edit removing the unused import.
rust-analyzer's `source.organizeImports` sorts and merges but does not remove
unused imports (removal is its quick fix), so that cell fails. An available provider may return no matching edit
for a fixture. The matrix retains that failure, and command-only actions remain
metadata in Rhumbly. Pyright 1.1.414 exposes import organization through the
`pyright.organizeimports` command. It advertised the source-action kind and
returned no edit from `textDocument/codeAction` for the fixture. The
command-based operation is unsupported by Rhumbly previews. The parity probe
keeps the empty result visible because the server advertises the kind.
[Pyright command registration](https://github.com/microsoft/pyright/blob/main/packages/vscode-pyright/package.json)

C# (`csharp-ls` 0.30) displays hierarchy methods with their parameter list
(`parity_leaf()`), so the call-hierarchy probe compares names without a
trailing parameter list. Its rename returns minimal edits (only the differing
suffix), so the rename probe applies the preview and checks the renamed
definition and call lines. `csharp-ls` reports unused usings (`CS8019`) without
offering a fix; the quick-fix and organize-imports cells pass on the labeled
Rhumbly-synthesized preview (never for `global using`). A `using` inside an
`#if` region that is unused in the active configuration can still be proposed
for removal, so review previews for multi-target projects.

M6 `graph.delete_project` uses `rhumbly registry remove --purge`; the explicit
purge flag removes only Rhumbly-owned database files and never source files.
Ordinary registry removal remains registration-only. `graph.manage_adr` is
delegated to Chronicle, which owns architectural decision records; it is
intentionally out of scope for Rhumbly.

The TypeScript and JavaScript `graph.check_index_coverage` failures came from
manifest discovery omitting `tsconfig.json` and `jsconfig.json`; the structural
extraction counts were already available. Coverage now reports both
configuration files from the same ignore- and secret-filtered walk.

The `ide.list_directory_tree` mapping is a flat, bounded path listing,
not a nested tree object. It returns source-grounded path hits subject to ignore
and secret exclusions. The initial failing probe was caused by the preceding
`graph.compare_graphs` probe restoring source bytes after publishing a generation
for modified bytes, leaving the shared fixture stale. The comparison probe now
uses an isolated fixture; the directory check verifies the source, diagnostic
and manifest path hits. Search is backed by the ignore- and secret-filtered
index walk.

The `ide.git_status` probe uses `rhumbly status --git`. It stages a source
change and then makes a second unstaged edit to the same path; the validator
requires the path in both arrays, as well as the existing Rhumbly freshness
report. `graph.ingest_traces` ingests an OTLP JSON span and validates the separate
`observed_runtime` list against the fixture source location.

## M4 graph health

`rhumbly graph --mode health` finds symbols with no inbound calls, alongside graph fan-in, fan-out, call cycles and unused-import
suggestions. The `rhumbly.dead_code` row probes this distinct query on the Rust and
Go fixtures. The existing `graph.search_graph` row still probes symbol lookup.

The health report uses the published graph generation. `--limit` caps each
collection and `--depth` bounds call cycle length. `--path` limits reported
symbols, with inbound evidence from outside that scope still considered for
dead-code suggestions. `--min-certainty verified_static` restricts call
relationships and omits candidate suggestions. Fan counts deduplicate peers,
prefer their strongest edge, and report the weakest included peer certainty.

Dead-code candidates are plain unexported top-level Rust and Go functions.
The analysis excludes entry points, test declarations and paths, attached
attributes or Go directives, methods, and symbols with recorded call or
framework evidence. Other languages lack a conservative eligibility predicate
for this view. Unused-import candidates are simple private Rust bindings with
no other identifier spelling in the same file. Macro expansion, trait lookup,
dispatch and other implicit uses can affect these suggestions.

## M5 project model

The run-configuration row verifies source-grounded discovery with
[`rhumbly targets`](targets.md). The module row verifies the project manifest and
an SDK declaration. The dependency row indexes dedicated offline fixture
manifests so its lockfile dependencies do not change the live LSP and SCIP
fixtures. It checks project identity, a declared constraint, the resolved
version, and matching lockfile evidence. Configuration execution remains out
of scope.

M7a maps `ide.generate_psi_tree` to `rhumbly ast`. Each fixture probe checks for the language-specific declaration node and its name field at the expected source bytes. The edit probes accept a synthesized unused-import preview when it names Rhumbly as its source, carries the diagnostic code or tag, and identifies the edit as inferred.
