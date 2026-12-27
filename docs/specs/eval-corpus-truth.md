# Slice 7 spec: eval corpus fetch, SCIP truth, corpus runs

Status: implementation spec. Requirements: PRODUCT.md §7 (benchmark protocol: pinned corpora, independent compiler/static-analyzer truth), FR-03 (definitions), FR-12 (headless CI/CLI), FR-14 (operations). All output stays a **development signal** (rhumbly-eval skill). Nothing here touches the holdout.

## Goal

Turn the pinned corpus manifest into real, independently labeled definition queries and score Rhumbly and ripgrep on them:

```
rhumbly eval corpus fetch --allow-network [--repo ID]... [--cache ABS_DIR]
rhumbly eval truth build --trust-tool --allow-network [--repo ID]... [--cache ABS_DIR] [--per-repo N] [--seed S]
rhumbly eval run --suite dev --corpus [--repo ID]... [--cache ABS_DIR] [existing flags]
```

Without `--corpus`, `eval run` behaves exactly as today.

## A. Manifest (`eval/corpus/repos.toml`)

Keep the three existing entries. Append (schema unchanged):

| id | url | sha | language | loc_band | license |
|---|---|---|---|---|---|
| polly | https://github.com/App-vNext/Polly | c1ef2cfe03998ea6f62747e02d60b1337f2046aa | csharp | 100k | BSD-3-Clause |
| fluentvalidation | https://github.com/FluentValidation/FluentValidation | 5903fa65863ec66dabf10646b9c09b33130a03e8 | csharp | 10k | Apache-2.0 |
| guzzle | https://github.com/guzzle/guzzle | d86665b8a65bcc39f59d92dc075a0b95cfb8e367 | php | 10k | MIT |
| monolog | https://github.com/Seldaek/monolog | daf2f4f652e85687434322173714cb8968c35ef0 | php | 10k | MIT |
| serde-json | https://github.com/serde-rs/json | fb0e0849a5f39efdf2847519d762fd130ec9f290 | rust | 10k | MIT OR Apache-2.0 |
| bytes | https://github.com/tokio-rs/bytes | 67edc2b999d669eb4f471aff576e213dbcb58871 | rust | 10k | MIT |

Language values in use: `rust`, `csharp`, `php` (validate against this set now; `check_corpus` must reject others). Expose a crate-internal `load_manifest(root) -> Vec<Repository>` reused by fetch/truth/run; `check_corpus` stays the validator.

## B. Cache layout

Cache root: `--cache` (must be absolute; canonicalized; created if missing) else `$XDG_CACHE_HOME/rhumbly-eval` (absolute only) else `$HOME/.cache/rhumbly-eval`. Layout:

```
<cache>/repos/<id>/          pinned checkout (its .git/rhumbly holds the Rhumbly index)
<cache>/work/<id>/           temporary `git worktree` used by indexers; removed after
<cache>/target/<id>/         CARGO_TARGET_DIR for rust-analyzer
<cache>/scip/<id>-<sha12>.scip  indexer output
<cache>/logs/<id>-truth.log  indexer stderr (bounded, 1 MiB)
```

Cache paths are built only from validated ids (`valid_id`). Refuse to operate if `<cache>/repos/<id>` (or any parent we create) is a symlink.

## C. `corpus fetch` (network opt-in)

- Without `--allow-network`: typed error, nonzero exit, no process spawned.
- `--repo` selects ids (unknown id → error before any work). Default: all.
- Per repo: if `<cache>/repos/<id>` exists → verify pin (D); status `cached` if valid else `failed` with reason (never delete or modify existing dirs). Else: create dir; run git (discovered on absolute PATH entries via `process::executable`):
  1. `git init --quiet --object-format=sha1 <dir>`
  2. `git -C <dir> fetch --depth 1 --no-tags --quiet <url> <sha>`
  3. `git -C <dir> checkout --quiet --detach FETCH_HEAD`
  4. verify pin (D). On any failure after creating the dir, leave it but report `failed` (next run reports it as invalid cache; user removes it).
- Every git invocation: no shell; args vector; env `GIT_TERMINAL_PROMPT=0`, `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null` (NUL on Windows not required; unix only is fine, document), `GIT_ASKPASS` removed; config flags `-c core.hooksPath=/dev/null -c core.symlinks=false -c core.fsmonitor=false -c protocol.allow=never -c protocol.https.allow=always -c submodule.recurse=false`. Bounded timeout (fetch 10 min, others 60 s) and bounded captured output using existing `process::capture`. A test-only constructor may allow the `file` protocol so tests can fetch from a local bare repo.
- Output: one record per repo `{id, status: fetched|cached|failed, path, reason?}`; schema `rhumbly.eval.corpus_fetch.v1`. Any failed → nonzero exit after printing all records (stderr diagnostic).

## D. Pin verification (shared)

`verify_checkout(dir, sha)`: dir is a real directory (not symlink), `git rev-parse HEAD` == sha, and `git status --porcelain --untracked-files=all` is empty. Same hardened git env.

## E. SCIP decoder (`crates/eval/src/scip/`, `pub mod scip` for the fuzz target)

Hand-written protobuf wire decoder, no new dependency. Decode only:

- `Index`: 1 metadata, 2 documents (repeated). Skip 3 (external_symbols).
- `Metadata`: 2 tool_info (`ToolInfo`: 1 name, 2 version), 3 project_root, 4 text_document_encoding.
- `Document`: 1 relative_path, 2 occurrences, 4 language, 6 position_encoding (0 unspecified, 1 UTF-8, 2 UTF-16, 3 UTF-32).
- `Occurrence`: 1 range (packed or unpacked int32), 2 symbol, 3 symbol_roles, 7 enclosing_range.
- Skip unknown fields for wire types 0/1/2/5; reject 3/4 (groups) and malformed varints (>10 bytes, overflow), truncated lengths, invalid UTF-8 in strings.
- Limits (typed `ScipError::Limit`): input ≤ 512 MiB (checked before reading), documents ≤ 200_000, occurrences per document ≤ 2_000_000, string ≤ 64 KiB, range length must be 3 or 4 (else the occurrence is kept but marked invalid → counted and dropped later), int32 values must be ≥ 0 for ranges.
- Typed errors with `thiserror`; no panics/unwraps on input; no recursion beyond the fixed message depth.
- `fuzz/fuzz_targets/scip_decode.rs` (add `rhumbly-eval` dependency + `[[bin]]` in `fuzz/Cargo.toml`). Unit tests plus a proptest round trip via a small test-only encoder.

### Symbols (`scip/symbol.rs`)

Parse the SCIP symbol grammar: `local <id>` → local; else `<scheme> <manager> <package-name> <version> <descriptors>` where the four header fields are space-separated and a literal space inside them is escaped as two spaces. Descriptors: `name/` namespace, `name#` type, `name.` term, `name(disambiguator).` method, `[name]` type parameter, `(name)` parameter, `name:` meta, `name!` macro. Names are simple identifiers (`[A-Za-z0-9_+\-$]+`) or backtick-escaped (`` `...` `` with doubled backticks for a literal backtick). Invalid symbol → typed error (counted, dropped).

## F. Position conversion (adapter boundary)

`byte_range(text, range, encoding) -> Result<Range<usize>, PositionError>`: lines split on `\n` only (document); character offsets counted in UTF-8 bytes, UTF-16 code units or Unicode scalars of the line. Offsets past line end or invalid line → error. Unspecified encoding: compute UTF-8 and UTF-16 interpretations; if they disagree → `PositionError::Ambiguous` (dropped, counted). (rust-analyzer 1.100 emits unspecified per-document encoding while metadata says UTF-8; do not trust metadata.) Result must land on char boundaries. Proptest: for random strings, ASCII-only lines give equal results across encodings; converting a known char index gives the right byte offset.

## G. `truth build` (requires `--trust-tool` AND `--allow-network`)

Indexers execute project build logic (cargo build scripts and proc macros, dotnet restore/build, composer) and may download dependencies, so both flags are required; otherwise typed error, nothing spawned.

Per selected repo (default all fetched repos; unfetched → `failed: not fetched`):

1. `verify_checkout`. Create `git -C repos/<id> worktree add --detach --quiet <cache>/work/<id> <sha>` (remove a stale one first with `worktree remove --force` only if it is registered for this repo; prune). Always remove the worktree afterwards (also on failure).
2. Indexer by language (discovered on absolute PATH entries; missing → status `unavailable`, reason `"<tool> not found"`, never scored):
   - rust: `rust-analyzer scip <work> --output <scip>` with `CARGO_TARGET_DIR=<cache>/target/<id>`. Tool id `rust-analyzer`.
   - csharp: `scip-dotnet index --working-directory <work> --output <scip>`. Tool id `scip-dotnet`.
   - php: requires `composer` and `scip-php`: `composer install --no-interaction --no-scripts --no-plugins --prefer-dist` in work, then `scip-php` with cwd work (writes `index.scip`; move it to `<scip>`). Tool id `scip-php`.
   Timeout 20 min per step; stdout discarded, stderr captured bounded to the log file. Record tool version via `<tool> --version` (bounded, 10 s; absent → `unknown`).
3. Decode the SCIP file. For each document: `relative_path` must parse as `RelativePath` and be a regular, non-symlink file inside the **pinned checkout** `repos/<id>` (read source from the checkout, not the worktree), size ≤ 4 MiB, valid UTF-8 (else count `unreadable`). For each occurrence with role bit `0x1` (Definition) and a non-local symbol whose last descriptor is type, term, method or macro:
   - target = `<container>.<name>` or `<name>`: name = last descriptor name. container = name of the nearest preceding **type** descriptor; if that type descriptor is named `impl` (rust-analyzer convention `impl#[Type][Trait]`), use the first following type-parameter name instead, truncated at the first `<`. Namespace descriptors are not part of the target. Targets whose segments are not simple identifiers (`[A-Za-z0-9_$]+`, at least one non-digit start) are excluded (`non_identifier`). Exclude the name `impl` itself.
   - span = occurrence `range` converted per F (identifier range; the definition metric is overlap-based).
   - Count exclusions by reason: `local`, `descriptor_kind`, `non_identifier`, `invalid_symbol`, `invalid_range`, `ambiguous_encoding`, `missing_file`, `unreadable`.
4. Group spans by target (dedupe identical spans). Drop groups with > 50 spans (`too_many_definitions`). Order targets by `blake3(seed.to_le_bytes() || id || 0x00 || target)`; take the first `--per-repo` (default 25, max 200). seed default 42.
5. Write `eval/queries/dev-generated/<id>.jsonl` (directory gitignored; write via temp file + rename; refuse if the destination is a symlink) with one query per target:
   `{"schema":"rhumbly.eval.query.v1","id":"<id>-def-<nnn>","suite":"dev","repo":"<id>","task":"Locate the definition of <target>","kind":"definition","target":"<target>","relevant":[{path,start_byte,end_byte,grade:2}...],"truth":{"source":"static:<tool id>","author":"<tool id> <version>","adjudicated":false},"tags":["generated","scip"(, "multiple-definitions" if >1 span)]}`
   and `eval/queries/dev-generated/<id>.meta.json`: `{schema:"rhumbly.eval.generated_truth.v1", repo, sha, language, tool, tool_version, scip_blake3, seed, per_repo, definitions_seen, candidates, sampled, excluded:{reason:count}}`.
6. Output schema `rhumbly.eval.truth_build.v1`: one record per repo `{id, status: built|unavailable|failed, tool?, queries?, reason?}`. Any `failed` → nonzero exit; `unavailable` alone → exit 0 with stderr warning.

Independence note (document in `eval/truth/README.md`): truth comes from the indexer, never Rhumbly. If Rhumbly later ingests SCIP from a tool, that tool stops being independent truth for that language.

## H. `eval run --corpus`

- Load every `eval/queries/dev-generated/<id>.jsonl` for selected manifest repos (missing file → that repo is skipped with a stderr note; zero queries overall → error). Limits: 4 MiB per file, 5000 queries total. Each query validated (`repo` scope, `suite: dev`, unique ids, id must start with `<repo>-`). Load and check `.meta.json`: `repo` and `sha` equal the manifest pin.
- Before scoring a repo: `verify_checkout(repos/<id>, sha)`. Failure → error (do not score stale data).
- A `Source` abstraction (shared by fixture and corpus) provides `root()`, `truth(query)` (validates path exists, range in bounds, UTF-8 boundaries; reads files lazily, ≤ 4 MiB each) and `languages(query)`.
- Rhumbly indexes the checkout in place (index lives in `.git/rhumbly`; worktree stays clean). Corpus index setup timeout 300 s (fixtures keep 30 s). `IndexTime.fixture` renamed in JSON to `scope` only if trivially compatible; otherwise keep the field and put the repo id in it.
- Ripgrep runs with the checkout as root, same budget.
- dev.jsonl fixture queries are not run with `--corpus` (corpus run = generated queries only) — keeps artifacts focused.
- Summary/bootstrap cluster by repo as today (`query.scope()`).

## I. Docs and hygiene

- `.gitignore`: `eval/queries/dev-generated/`.
- `eval/README.md`: corpus workflow section (fetch → truth build → run --corpus), trust/network flags, cache layout, "dev signal" notice.
- `eval/truth/README.md`: generated SCIP truth rules, exclusions, encoding policy, independence note.
- `docs/fuzzing.md`: add `scip_decode`.

## J. Tests (focused)

- scip decode: valid minimal index; packed/unpacked ranges; unknown-field skipping; truncated/overlong varint; group wire type rejected; limit errors; proptest round trip; fuzz target builds (`cargo +nightly fuzz build scip_decode` if nightly present — otherwise report not run).
- symbol parse: rust-analyzer samples (`rust-analyzer cargo bytes 1.12.2 buf/buf_impl/Buf#remaining().`, `... bytes/impl#[Bytes][\`From<Box<[u8]>>\`]from().`, `local 3`), C#/PHP style (`scip-dotnet nuget Polly 8.0.0 Polly/ResiliencePipeline#Execute(+1).`), escaped spaces in package, backticks.
- target derivation table tests (impl rule, nested types, namespaces dropped, non-identifier excluded).
- position conversion incl. ambiguity and proptests.
- truth build pure core: given SCIP bytes + a temp checkout dir → queries/meta (no process spawn).
- fetch/verify with a local bare repo via the test-only file-protocol constructor; existing-dir refusal; no-network-flag refusal.
- run --corpus end-to-end on a temp cache with a tiny git repo + generated query file (Rhumbly only; ripgrep if available).

## Non-goals

Holdout changes, published numbers, caller truth from SCIP (references/callers: next slice), C#/PHP verification on this machine (tools absent: report the gap), Windows support for fetch/truth (return `Unsupported` on non-unix).

## Addendum (verified on this machine, 2026-12-13)

Indexers were run by hand against the pinned repos; these replace the corresponding details in G.2:

- **Environment.** Indexer steps (not git steps) inherit the parent environment (PATH reduced to absolute entries). scip-dotnet needs `DOTNET_ROOT` pointing at an SDK matching each repo's `global.json` (Polly pins 11.0.101, FluentValidation 10.0). Document: run `truth build` with `DOTNET_ROOT=$HOME/.dotnet PATH=$HOME/.dotnet:$PATH`.
- **csharp.** `scip-dotnet index --working-directory <work> --output <scip>` (it finds the single `.sln`/`.slnx` in the working dir and runs `dotnet restore` itself). Version: first line of `scip-dotnet --version` (metadata says `0.1.0-SNAPSHOT`; ignore metadata). No `enclosing_range`; constructors are `` `.ctor` `` (non-identifier → excluded). Package header is `nuget . .`.
- **php.** Composer resolution of dev requirements fails on both repos (root-package conflicts, security-advisory blocks), and Monolog sets `config.lock=false` while scip-php needs `composer.lock` and `vendor/composer/installed.php`. Recipe, in the throwaway worktree only:
  1. Rewrite `<work>/composer.json` with `serde_json`: remove `require-dev`; set `config.lock = true`. (Bounded read ≤ 1 MiB; must be a regular non-symlink file; write in place: it is scratch.)
  2. `composer install --no-dev --no-interaction --no-scripts --no-plugins --prefer-dist --ignore-platform-reqs` (cwd work).
  3. `scip-php` (no args, cwd work) → `<work>/index.scip` → move to `<scip>`.
  Version: scip-php has no `--version`; record `unknown` unless metadata `tool_info.version` is present (it is `0.0.1`); for php, use metadata tool_info version. scip-php sets per-document position_encoding = 1 (UTF-8) and emits 4-element ranges; PHP property names start with `$` (keep `$` in the identifier charset).
- **rust.** As specified. rust-analyzer emits per-document encoding unspecified, metadata UTF-8, 3-element ranges, and `enclosing_range`.
- Never interpret `Document.language` (scip-php writes an unexpected value there); take language from the manifest.
- Timings observed: rust-analyzer on bytes about 5 s, scip-dotnet on FluentValidation 12 s and on Polly 34 s, scip-php about 3 s.

## Addendum 2: engine changes driven by the first corpus run (FR-03)

The first corpus run (dev signal, 223 generated definition queries, Rhumbly hit@1 187/223) showed four classes of miss. The three engine classes were fixed generally, not per query. The fourth was a truth-derivation fix.

1. **Rust struct and union fields** are now `Field` symbols, contained by their type. Enum-variant fields and tuple fields are still not symbols. Extractor id `rhumbly.treesitter.rust/6`.
2. **PHP promoted constructor parameters** (`__construct(public array $extra)`) are `Property` symbols of the enclosing class. This applies only inside a method named `__construct`. Extractor id `rhumbly.treesitter.php/6`.
3. **Symbol queries accept a PHP `$` sigil** on the final segment (`LogRecord::$extra` → `LogRecord.extra`). Extracted property names never carry the sigil.
4. **Ranking.** For an unqualified query, type members (method, constructor, property, field, event) rank below free declarations with the same name. A qualified query is unaffected. Call-graph roots only consider invocable kinds.
5. **Truth derivation.** rust-analyzer `impl#[`&'a mut Serializer<W, F>`]` self types are reduced to the type name instead of being excluded.

The run after these changes scored 208/223 hit@1 (dev signal; same queries except where the truth fix changed a label). Remaining misses are documented gaps:

- 13 Rust definitions generated by macros (need macro expansion: semantic adapter).
- 1 PHP `@method` docblock method.
- 1 enum struct-variant field.
- 1 scip-php truth omission (a namespaced class shadowed by a global stub).

These are tuned against the development corpus only. The holdout is untouched.
