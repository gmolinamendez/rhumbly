# Rhumbly evaluation

From the Rhumbly workspace, run these commands with a fresh output directory.

```sh
rhumbly eval corpus check
rhumbly eval holdout check
rhumbly eval run --suite dev --out /tmp/rhumbly-eval-dev
```

Omit `--out` to write under `eval/results/<UTC date>-<short sha>/`. Use `--tools`, `--budget`, and `--seed` to select tools, set the shared source-byte limit, and reproduce bootstrap sampling. `--rg-path` accepts a trusted absolute executable path. `commands.txt` records the invocation and its working directory. A replay needs a fresh output destination. The run records the working directory relative to the repository and replaces home-directory path prefixes with `~`. Review artifacts for sensitive content before committing any results.

The development suite uses handwritten labels on bounded snapshots of the fixture source. Rhumbly builds a fresh temporary index per fixture. Ripgrep merges overlapping or adjacent lexical context windows per file. It packs denser windows first by matches per byte, with path and starting offset as tie-breakers. Ripgrep reports unsupported structural queries. The shared packer charges source bytes, and the token estimate is labeled with its method. The summary reports query latency, separate Rhumbly index timing, coverage, failures, micro and macro scores, breakdowns, and paired intervals. Unsupported attempts have no scores. Failed supported attempts contribute zero matches and use the expected quantity as their precision denominator. A successful query with no relevant or returned items has perfect precision, recall, and F1. Such a query contributes to macro scores. For micro scores it has no weight alongside queries with nonempty denominators, and a group with only empty denominators uses its macro value. Byte precision measures unique returned source bytes. Each returned caller span without an enclosing symbol counts as an unmatched result.

Rhumbly extraction observes the index setup deadline cooperatively. Any index setup that finishes after the deadline is recorded as a timeout once control returns. Rhumbly query deadlines are cooperative, and a successful response that returns after its deadline is classified as a timeout. The ripgrep deadline terminates its Unix process group. Latency percentiles include successful queries only. With few samples, nearest-rank p99 is the maximum. Bootstrap confidence intervals are withheld below the minimum cluster count recorded in the summary.

For Rhumbly caller and call-site queries, `raw/<tool>/<query>.json` includes `output.truncation_reasons` when the call engine reports a non-timeout truncation, such as `budget`, `limit`, `candidate_cap`, or `path_cap`. The raw output retains the returned spans after shared budget packing. Scoring uses those spans, so omitted matches still reduce recall. In `summary.json`, each tool's overall, kind, language, and tag aggregates count these queries once in `truncated`, alongside `failures`. Truncated results count as successes, and timeouts count as failures. Both fields are additive to the existing v1 schemas.

The development fixtures cover Rust, C#, PHP, TypeScript, JavaScript, Python, and Go. The dispatch fixture adds context, definition, and caller queries for TypeScript, JavaScript, Python, and Go. Each file pairs same-name methods with distinct receivers to exercise receiver narrowing. The fixture tags also describe overloads, generic definitions, aliases, and a renamed entry point. The `broken-build` fixture has Rust, C#, TypeScript, and Python files with syntax errors and unresolvable imports (tags `broken-build`, `unresolved-import`). The `multi-service` fixture has two independently packaged services, a Go `orders-service` with its own `go.mod` and a TypeScript `billing-service` with its own `package.json`, linked only by an HTTP route (tag `multi-repo-services`). It models separately built services in one workspace, not separate Git repositories. The development suite accepts up to 64 queries. The holdout is empty and digest-locked. Running it requires the documented protocol.

## Pinned corpus and generated truth

The manifest in `eval/corpus/repos.toml` lists 72 pinned public repositories across the seven target languages: C# 10, PHP 13, Python 10, Rust 10, Go 12, JavaScript 9, and TypeScript 8. All carry permissive licenses recorded per entry. `corpus check` validates the manifest locally without cloning.

`loc_band` counts newline-terminated lines in Git-tracked files with the repository's primary-language extensions, excluding `vendor/`, `node_modules/`, and `third_party/` paths. Tests and fixtures are included. Bands were measured on the fetched pins: `<10k` 8, `10k` 31, `100k` 27, `1M+` 6 (aspnetcore, symfony, vscode, kubernetes, nx, webpack).

The manifest has no trait fields. Traits verified on the fetched pins:

- Polyglot (each with more than 20 tracked files in a second target language): nx, tauri, prometheus, gitea, full-stack-fastapi-template, aspnetcore, bookstack, vscode.
- Checked-in generated code: kubernetes (`zz_generated*` and `.pb.go`), grpc-gateway (`.pb.go`, `.pb.gw.go`), full-stack-fastapi-template (`frontend/src/client/*.gen.ts` from `@hey-api/openapi-ts`).
- Framework applications and frameworks: ASP.NET Core, Laravel, Symfony, Slim, NestJS, Express, Koa, Fastify, Flask, Django, FastAPI, Starlette, Gin, Echo, Fiber, chi, gorilla/mux, Axum, and Actix.

Broken builds and multi-service layouts are covered by the `broken-build` and `multi-service` fixtures, not by corpus pins. Corpus scoring uses truth from independent SCIP indexers.

```sh
rhumbly eval corpus fetch --allow-network
DOTNET_ROOT=$HOME/.dotnet PATH=$HOME/.dotnet:$PATH \
  rhumbly eval truth build --trust-tool --allow-network
rhumbly eval run --suite dev --corpus --out /tmp/rhumbly-eval-corpus
```

- `corpus fetch` makes a shallow fetch of each pinned commit into the cache, then checks that `HEAD` matches the pin and the tree is clean. Git runs without hooks, symlinks, submodules, system or global config, and with HTTPS as the only protocol. Fetch never deletes or modifies an existing checkout; it reports a mismatched one as failed.
- `truth build` runs the indexer for each repository in a disposable `git worktree`, so the pinned checkout stays clean. Indexers run project build logic and may download dependencies, so the command requires both `--trust-tool` and `--allow-network`.
  - Rust uses `rust-analyzer scip`.
  - C# uses `scip-dotnet index`. It needs `DOTNET_ROOT` pointing at an SDK that matches each repository's `global.json`.
  - PHP drops `require-dev` and enables the lock file in the worktree copy of `composer.json`, then runs `composer install --no-dev --no-scripts --no-plugins --ignore-platform-reqs` followed by `scip-php`.
  - TypeScript and JavaScript use `scip-typescript 0.6.2` (Apache-2.0) with `--infer-tsconfig` for JavaScript. Rhumbly builds truth without installing dependencies to avoid executing or fetching repository-controlled package code. Metadata records `skipped_policy_no_node_install`.
  - Python uses `scip-python 0.6.8` (MIT). It receives the corpus repository ID and pinned commit as project name and version. Rhumbly records that it skipped pip installation. The indexer can inspect packages already visible to its Python environment.
  - Go uses `scip-go 0.2.10` (Apache-2.0) from the root containing `go.mod`. Rhumbly disables CGO, direct VCS access, user Go configuration, global and system Git configuration, and workspace discovery. Go dependency and checksum requests use the public Go module proxy. Metadata records `GOTOOLCHAIN=local` and the selected module mode. Rhumbly uses `-mod=readonly` when `go.sum` exists and `-mod=mod` when it is missing.
  - Missing indexers report `unavailable` before checkout validation. These builds produce no truth for scoring.
- Put trusted indexers on `PATH` or configure `RHUMBLY_EVAL_SCIP_TYPESCRIPT`, `RHUMBLY_EVAL_SCIP_PYTHON`, and `RHUMBLY_EVAL_SCIP_GO` with absolute executable paths. Rhumbly resolves symlinks and requires a regular file outside the eval cache and Rhumbly worktree with no group or world write permission. Invalid overrides report `unavailable`. Rhumbly uses the version reported by the executable.
- Each built repository writes queries to `eval/queries/dev-generated/<id>.jsonl` and provenance to `<id>.meta.json` (tool, version, SCIP BLAKE3, seed, exclusion counts, and dependency setup for the new indexers). The directory is gitignored. `--per-repo` (default 25) and `--seed` (default 42) control the deterministic sample.
- `run --corpus` runs only the generated queries. Before scoring a repository it re-checks the pin and the clean tree. Rhumbly indexes the checkout in place, under `.git/rhumbly`. The run writes `corpus.json`, which records every selected repository with its pin, a status (`scored`, `skipped_no_truth` or `skipped_no_queries`) and the provenance of the truth that was scored. Each index time records `warm`, which says whether an earlier Rhumbly generation already existed. Report cold and warm timings separately.

The cache root comes from `--cache`, then `$XDG_CACHE_HOME/rhumbly-eval`, then `~/.cache/rhumbly-eval`. Go dependency caches are stored per repository under `go/`. The TypeScript, JavaScript, Python and Go indexers use fresh private HOME and TMPDIR locations in the cache. They receive PATH, LANG and explicit tool settings. This is not an OS sandbox. Go can download modules via the public Go module proxy, and PHP still runs Composer with scripts and plugins disabled. Indexers and build tools run with the current user’s filesystem and network permissions. Fetch and truth build are Unix-only.

Known gaps in generated truth:

- Definitions produced by Rust macros are labeled but invisible to Tree-sitter.
- PHP `@method` docblock methods are labeled by scip-php.
- scip-php can omit a namespaced class when a global stub shares its name.
- JavaScript configuration inference uses TypeScript's project analysis. It can miss dynamically resolved modules and properties or files outside the inferred project. Repository-specific workspace setup and generated sources can also affect TypeScript coverage.
- TypeScript and JavaScript truth builds skip dependency installation, so cross-package types from npm dependencies may be unresolved.
- Without installed Python dependencies, scip-python can leave imports unresolved and omit references that depend on them.
- scip-go indexes the root module. Independent nested modules require separate indexing. The installed Go toolchain must satisfy the module's version requirement.
- Generated call-site queries use static SCIP references to callable symbols defined in the repository. They can include non-invocation references and omit calls that an indexer cannot resolve.

None of these labels are adjudicated. Corpus runs are development signals.

## Claim gate

A publishable comparison requires a locked heldout set, independent truth, matched tool conditions, reported failures, a paired clustered confidence interval supporting the claim, and reproducible artifacts. This expansion closes 0 of 12 release gates. The corpus count requirement (at least 60 pinned repositories, at least 10 C# and 10 PHP) is met by the manifest. The release protocol still requires a populated locked holdout, comparisons with other tools, the agent study, cache conditions, and ablations described in [PRODUCT.md](../PRODUCT.md). Every artifact from this suite is a development signal.
