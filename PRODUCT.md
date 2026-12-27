# Rhumbly — Product Specification

**Status:** Target specification for the complete product, not an MVP  
**Name:** Rhumbly · **Core:** Rust · **Interface:** CLI-first · **Deployment:** Local-first  
**Research baseline:** 2026-12-11

## 1. Product definition

Rhumbly is an agent-agnostic code-intelligence and context-retrieval engine for large, polyglot repositories. It combines lexical search, compiler-backed symbol resolution, structural analysis, and a persistent, version-aware relationship index to deliver the smallest sufficient, verifiable context for a coding task.

**Mission:** improve coding-agent task completion, navigation accuracy and context efficiency while reducing total token consumption, latency and repeated source reads. A larger graph is not a success metric.

**Users:** developers, coding agents (Codex, Claude Code, Copilot and others), CI systems, and teams working across monorepos, multiple services and parallel Git worktrees.

**Boundary:** Rhumbly owns current code and architecture intelligence; Chronicle owns historical decisions, engineering events and session memory. Rhumbly is not a coding agent, editor, memory platform, code generator or hosted vector database.

## 2. Design responses

| Need | Rhumbly design response |
|---|---|
| Structural answers from a persistent index | Reuse compiler-native semantics through adapters, score each relationship type independently, isolate worktree overlays, and optimize task-specific context rather than graph size. |
| Explainable relationships and architecture | Precise semantic identities, typed evidence, bounded retrieval and snapshot-consistent source verification. |
| Direct source access and language-aware navigation | Preserve direct search and combine exact navigation with cross-language, cross-service and budgeted retrieval without requiring an IDE. |

## 3. Functional requirements

All requirements below describe the finished product. Optional capabilities must not be prerequisites for the core engine.

| ID | Requirement | Acceptance behavior |
|---|---|---|
| FR-01 | Workspace discovery | Detect Git roots, worktrees, nested projects, monorepo packages, manifests, submodules and language/build configurations. Support explicit registration of multiple repositories and non-Git directories. |
| FR-02 | Hybrid search | Exact names, paths, literals, regex, full-text ranking, AST patterns and optional local semantic search. Route simple queries directly to the fastest correct retrieval method. |
| FR-03 | Precise navigation & diagnostics | Definitions, declarations, references, types, hover/inferred signatures, implementations, overrides, callers, callees, call/type hierarchies, document symbols, compiler/LSP diagnostics, and source ranges. Disambiguate overloads, namespaces and build targets. Report unresolved and ambiguous targets explicitly. |
| FR-04 | Relationship graph | Typed, directed, attributed multigraph covering code, packages, services, documents, schemas, tests and infrastructure. Support filtered traversal, bounded path search, neighborhood expansion and expressive read-only Cypher graph queries (`MATCH`, bidirectional/variable-length paths, `WHERE`, `RETURN`, `COUNT`, `ORDER BY`, `LIMIT`). |
| FR-05 | Application understanding | Discover routes, clients, DI registrations, middleware, database mappings, migrations, queues, config keys, event handlers and deployment dependencies through versioned framework adapters. |
| FR-06 | Cross-repo intelligence | Resolve dependencies using package/project identities, lockfiles, declared versions, explicit service mappings and API contracts. Never silently connect similarly named symbols or services. |
| FR-07 | Context compilation | Return ranked, deduplicated source snippets, signatures, dependency paths, tests and supporting documents within a strict caller-defined output budget. Include omissions, evidence and expansion handles. |
| FR-08 | Architecture discovery | Produce module/service maps, dependency cycles, subsystem communities, entrypoints and bounded graph views. Treat inferred communities as suggestions, not authoritative boundaries. |
| FR-09 | Change intelligence | Compare revisions and working trees; identify changed symbols, transitive dependents, potentially affected contracts and relevant tests. Explain impact paths and flag uncertainty; never claim a complete safe test subset without evidence. |
| FR-10 | Continuous indexing | Incrementally update files, semantic dependencies and derived views. Detect edits, deletions, renames, branch changes, missed watcher events and dependency/build changes. |
| FR-11 | Source grounding | Attach revision, file hash, source range, extractor and certainty class to every returned fact. Validate current snippets against the selected snapshot. |
| FR-12 | Integrations | Standalone CLI, reusable Rust API, optional MCP transport, agent skills, optional IDE bridge and headless CI. Export/import versioned snapshots, JSON/JSONL and graph views. |
| FR-13 | Project knowledge | Index Markdown/ADRs, OpenAPI, GraphQL, Protobuf, SQL and structured configuration; link explicit symbol references and citations. Support optional PDF/text extraction and model-assisted document enrichment, separate from verified code facts. |
| FR-14 | Operations | Install, configure, inspect coverage, diagnose, cancel, rebuild, purge and upgrade indexes. Provide a local graph explorer with filtering, evidence drill-down and aggregated large-graph views. |

### Supported languages and ecosystems

- **Target language matrix (7 languages — fixed scope for v1.0):** Rust, C#/.NET, PHP, TypeScript, JavaScript, Python, and Go. Every target language ships both structural Tree-sitter extraction (definitions, bases, call sites, receiver-type narrowing, test markers, AST search, manifest dependencies) and compiler/LSP-backed semantic navigation (`verified_static`) + diagnostics. Ship tested semantic adapters or explicitly mark missing capabilities; compiler availability is not a promise of complete runtime resolution.
- **Framework & infra tier:** ASP.NET Core/EF Core, Laravel/Symfony, Docker/Compose, and CI workflows (GitHub Actions), plus Go/Cargo/Composer/.NET/npm manifests and explicit service contracts. Publish supported constructs and versions per adapter.
- New languages/frameworks plug into a versioned adapter contract without modifying the retrieval core.

## 4. System architecture

```text
CLI / Rust API / MCP adapter / IDE bridge / local explorer
                           |
                 Query + context engine
     exact lookup | lexical | structural | graph | semantic
                           |
               Snapshot-aware fact store
    SQLite + FTS5 | typed adjacency | optional vector sidecar
                           |
              Incremental indexing coordinator
       Git/worktrees | content hashing | invalidation DAG
                           |
    Tree-sitter | SCIP | LSP | compiler | framework adapters
                           |
           source files + build inputs + Git state
```

### Engineering decisions

- Rust Cargo workspace: `cli`, `core`, `workspace`, `index`, `store`, `search`, `graph`, `context`, `adapters`, `protocol`, `daemon`, `ui` and `eval`. Keep interfaces between crates narrow and testable; do not distribute internal services unnecessarily.
- SQLite/WAL with transactional publication, indexed forward/reverse edges and FTS5 for identifier-aware ranking. Use Rust ripgrep libraries for direct text search, Tree-sitter for AST extraction, SCIP for portable semantic occurrences, and LSP/compiler adapters for live or richer analysis. [ripgrep][4], [Tree-sitter][5], [SCIP][6], [LSP][7], [SQLite FTS5][8] A graph database is not required; revisit storage only after measured bottlenecks.
- C# uses `scip-dotnet` for portable indexing and a Roslyn helper for semantic call extraction beyond SCIP. PHP evaluates `scip-php` and suitable static analyzers before selecting an authoritative adapter. [C# indexer][9], [PHP indexer][10] External language runtimes are optional for structural search but required where the semantic adapter needs them. The core remains Rust.
- Build the resolver coordination, typed fact model, invalidation, query planner, framework extraction, ranking, budget allocator and evaluation harness. Reuse mature parsers, compilers, search libraries, storage and protocols; do not recreate a compiler unnecessarily.
- Use an optional local daemon to keep expensive adapters and indexes warm. One-shot CLI must remain functional without an always-running service. Bound concurrency, memory, disk, traversal depth, output and adapter execution time.

### Data contract and correctness

```text
Snapshot { repo_id, worktree_id, revision, overlay_digest, build_digest,
           generation, adapter_versions, coverage }
Symbol   { id, qualified_name, kind, language, package, signature }
Location { symbol_id, snapshot_id, path, byte_range, file_hash, role }
Edge     { source_id, target_id, kind, snapshot_id, evidence[],
           resolution, resolver, build_context }
```

Global identities use compiler/SCIP identifiers where available, scoped by repository/package/build identity. Local symbols use document-scoped IDs; renames and signature changes may produce new identities, with explicit lineage rather than fictional permanent IDs. Store canonical byte offsets and convert protocol-specific encodings at adapter boundaries.

Every edge is `verified_static`, `explicit`, `inferred`, `candidate` or `unresolved` (unknown targets are represented separately). A compiler-resolved static target is not proof of runtime dispatch. Record possible virtual targets separately, preserve conflicting evidence, and never silently promote model-generated relationships. The graph is a rebuildable projection of source/build evidence, not independent truth.

### Observed runtime evidence (amendment 2026-12-22, decision 2 of the replacement plan)

Static facts and runtime observations are different kinds of evidence and stay separate.

```text
Observation { id, snapshot_id, evidence_kind: observed_runtime,
              source_id, target_id?, kind, trace_source, trace_digest,
              span_count, first_seen, last_seen, mapping, redactions }
```

- Every piece of evidence carries `evidence_kind`: `static` (source, build or compiler evidence; the default for every existing fact) or `observed_runtime` (ingested traces). The certainty enum is unchanged.
- Observations are stored apart from static edges and never merge into, upgrade or downgrade them. A runtime observation is not proof that a static relationship exists, and a static edge is not proof that the code ran. Queries that report both show them as separate evidence; static certainty counts never include observations.
- For an observation, `certainty` describes the span-to-symbol `mapping`, not the relationship: `inferred` when the span's file and byte range (or line) resolve to exactly one symbol in the pinned snapshot with a matching file hash; `candidate` when the mapping relies on names only or the file hash differs; `unresolved` when no symbol matches. Observations are never `verified_static` and never `explicit` (`explicit` keeps meaning "declared in source or configuration").
- Ingest is local and opt-in: files only (OTLP JSON first), no network listener, bounded file size and span count, attribute values redacted by the same secret rules as indexing, and only span names, code locations, parent links, counts and timestamps are kept.
- Observations are tied to the snapshot they were mapped against and become `stale` when the mapped files change; strict mode refuses stale observations.
- In evaluation (§7), observed runtime evidence is the "observed runtime" truth slot. It is never used to score the adapter that produced the trace mapping.

### Freshness and concurrency

Share immutable committed snapshots by content hash; isolate dirty overlays per worktree and build configuration. Cache extraction by content + language + adapter version; invalidate reverse dependencies when semantic inputs change. Re-run a project-level analyzer when necessary rather than pretending all updates are file-local. Publish atomic generations, reconcile watcher events with filesystem state, and detect files modified during indexing. Queries pin a generation and return `fresh`, `partial`, `stale` or `unavailable`; strict mode refuses stale results. Query-time checks reconcile relevant current source and index state. Historical queries read historical content, never mismatched current snippets.

## 5. Agent and CLI contract

```bash
rhumbly init
rhumbly index [--repo PATH] [--rev REV]
rhumbly status [--coverage]
rhumbly watch
rhumbly search 'token refresh' --mode auto
rhumbly symbol PaymentService.Refresh
rhumbly refs SYMBOL_ID
rhumbly callers SYMBOL_ID --depth 2
rhumbly callees SYMBOL_ID
rhumbly implementations SYMBOL_ID
rhumbly path FROM TO --max-depth 5
rhumbly query --match '...'
rhumbly architecture --level module
rhumbly impact --diff HEAD
rhumbly tests --affected --diff HEAD
rhumbly context 'Fix token refresh races' --budget 5000
rhumbly expand HANDLE --budget 1000
rhumbly export --format jsonl
rhumbly doctor
rhumbly gc
rhumbly eval run --suite all
```

Common options: `--repo`, `--rev`, `--format compact|json|jsonl`, `--limit`, `--timeout`, `--strict`, and `--budget` on bounded retrieval commands. Stable versioned schemas; stdout is result-only, stderr is diagnostics. Explicit errors, nonzero failure exits, deterministic ordering and no surprise source edits. Skills teach agents to prefer direct search for literals, exact symbol navigation for known identifiers, and context packs for task-level discovery. MCP/IDE integrations reuse the same core, not separate retrieval implementations.

Context compilation: parse intent and scope → retrieve lexical/structural/semantic candidates in parallel where useful → fuse ranks (exact identity takes priority) → expand relevant typed relationships → rerank by evidence, freshness, proximity and novelty → select source ranges under budget. Deduplicate overlapping snippets and penalize high-degree generic utilities. Local embeddings and rerankers are optional and must demonstrate value in ablations. Use a named tokenizer for hard token limits; when unavailable, expose conservative byte limits/estimated tokens, not an exact token guarantee. Expansion handles bind to snapshot and scope, and reject invalidated generations.

Return a versioned envelope with snapshot, coverage, results, evidence, uncertainty, truncation, usage and expansion handles. Chronicle may store Rhumbly symbol locators and Git evidence and request revalidation; it is never a dependency of the code-intelligence engine. [11]

## 6. Production requirements

- Local/offline core; no mandatory account, cloud service, model or GPU. Explicit opt-in for network access, external model providers and telemetry. No indexing of secrets by default; respect Git ignore plus Rhumbly-specific exclusions, redact sensitive output, and enforce repository scope on imports, queries and graph exports.
- Treat source, docs and tool output as untrusted data, not instructions. Deny symlink escapes and arbitrary shell execution. Semantic tools that evaluate project files or run builds require trust/approval and isolated, resource-bounded execution. Local IPC uses OS access controls; local web UI binds to loopback with access protection.
- Support macOS arm64/x64, Linux x64/arm64, Windows x64 and WSL2. Provide signed/checksummed releases, reproducible build instructions, dependency license inventory/SBOM, install/upgrade/uninstall, schema migrations and rollback/rebuild recovery.
- Publish language/feature compatibility, configuration, troubleshooting, structured logs, index statistics and reproducible benchmark results. Work under concurrent agents, cancellation, crashes, disk exhaustion and corrupt caches without silent data loss.
- Independently implement Rhumbly; do not fork another tool as the architectural foundation. Audit licenses of all reused components and preserve required notices. Product license is provisional; perform availability and license review before publishing.

## 7. Evaluation and release gates

Evaluation is a product subsystem, not a post-release demonstration. All targets below are proposed requirements, **not measured Rhumbly results**. Version fixtures, scripts, tool versions, hardware, models and results under `eval/`; run deterministic unit/integration/property tests in PR CI, larger suites regularly, and full comparisons before stable releases.

### Benchmark protocol

1. **Corpora:** at least 60 pinned real repositories spanning the semantic-tier languages, including at least 10 C# and 10 PHP projects; include polyglot monorepos, multi-repo services, broken builds, generated code and 10k/100k/1M+ LOC size bands. Add adversarial fixtures for overloads, generics, virtual dispatch, reflection, DI, aliases, renames, build targets, encodings and worktree races.
2. **Truth:** independently generated compiler/static-analyzer references plus manually adjudicated samples (especially for framework/dynamic edges); separate direct call targets, possible dispatch targets and observed runtime behavior. Use independently labeled held-out relevance queries and real pre-fix issue snapshots with hidden tests; no future commit/patch leakage. Do not score an adapter solely against its own output.
3. **Baselines:** native agent tools (grep/read), ripgrep, comparable code-intelligence tools at pinned versions, and relevant IDE/compiler navigation. Test equivalent scopes and features; unsupported is reported, never scored as silently correct. Run cold/warm and dirty-tree cases; account for index setup, model use and amortization separately.
4. **Agent study:** at least 100 held-out tasks (navigation, architecture, bug fixes, feature changes and impact/test selection), at least two agent/model configurations and three independent runs per condition. Match prompts, tools other than the intervention, permissions, budgets and starting revisions. Measure all tool overhead and total input/output tokens; judge code tasks by hidden tests and regression checks, not agent self-reports.
5. **Analysis:** report per-language, per-edge and per-task breakdowns, micro/macro precision/recall/F1, coverage and abstentions, p50/p95/p99, failure counts, and paired bootstrap 95% confidence intervals clustered by task/repo. Count timeouts and failed runs. Keep a locked holdout, run ablations (lexical only, +AST, +semantic, +graph, +embeddings, context packing), publish regressions and all reproducible commands.

### Acceptance thresholds

Reference workstation for absolute targets: 8+ CPU cores, 24 GB RAM, SSD; record exact CPU/OS and cache state. Compare against baselines on identical hardware. Corpus sizes exclude ignored dependencies and generated outputs unless explicitly included. Separate indexing, semantic build and query timing.

| Metric | Stable-release target |
|---|---|
| Definition/reference accuracy | ≥95% precision and ≥90% recall in C# and PHP on independently labeled resolvable cases; publish whole-corpus coverage and unresolved cases. |
| Direct call graph | C# and PHP ≥95% precision and ≥85% recall; macro-F1 across matched supported languages at least 5 percentage points above the strongest comparable tool on the same truth set; no target language regression >2 points without a documented exception. |
| Framework relations | ≥90% precision and ≥85% recall on each declared supported relation family; unknown runtime links clearly marked. |
| Context retrieval | At 5,000 tokens, ≥90% recall of annotated essential context; ≥10 percentage-point improvement over strongest comparable baseline at equal budget, or equal recall with ≥25% fewer tokens. |
| Agent effectiveness | Against best applicable baseline: ≥5-point absolute pass-rate improvement, or noninferior success (95% CI lower bound >−2 points) with ≥25% fewer median total tokens. Require confidence intervals supporting the claimed advantage. |
| Test selection | ≥95% recall of independently identified impacted tests; measure reduction and missed failures separately; uncertainty triggers a conservative full-suite recommendation. |
| Warm queries | p95 ≤100 ms exact lookup; ≤250 ms bounded traversal; ≤1 s context retrieval without remote inference on 1M LOC reference corpus. |
| Lexical performance | p95 ≤2× ripgrep for equivalent search/output semantics; publish cold and warm measurements. |
| Indexing & resources | 1M LOC structural index ≤120 s, peak RSS ≤4 GB; complete semantic indexing reported separately, including prerequisite builds, with no >25% runtime overhead vs equivalent native adapter alone. |
| Incremental freshness | p95 ≤300 ms for single-file lexical/structural updates; p95 ≤2 s semantic updates for supported body-only edit fixtures with warm adapters. Measure signature/build invalidations separately; no unsupported universal latency promise. |
| Correctness & recovery | Zero silently stale results, cross-worktree leakage, invalid evidence pointers or corrupt published generations in deterministic/adversarial suites. 100% strict output-budget compliance with supported tokenizers. |
| Reliability/security | Pass cross-platform CI, 24-hour concurrent read/write soak, crash/restart recovery and secret/path traversal/untrusted-adapter tests. Zero known unresolved critical/high security issues at release. |

**Release rule:** satisfy the declared capability matrix, correctness/security gates and comparative evaluation on held-out data. If a quantitative gate fails, fix it or explicitly narrow/revise the requirement with evidence and disclose the limitation. Do not market Rhumbly as superior until reproducible results support the specific claim. Feature completeness without measured advantage is insufficient.

## References

[4]: https://github.com/BurntSushi/ripgrep
[5]: https://tree-sitter.github.io/tree-sitter/
[6]: https://github.com/scip-code/scip
[7]: https://microsoft.github.io/language-server-protocol/
[8]: https://sqlite.org/fts5.html
[9]: https://github.com/sourcegraph/scip-dotnet
[10]: https://github.com/davidrjenni/scip-php
[11]: https://github.com/pacheco20222/chronicle

- [ripgrep][4], [Tree-sitter][5], [SCIP][6], [LSP][7], [SQLite FTS5][8] Search, parsing, semantic-index and storage primitives; [9] C# adapter with [Roslyn](https://github.com/dotnet/roslyn); [10] PHP indexer candidate; [11] Chronicle interoperability reference.

Research was a public documentation/release review, not an independent execution or complete source-code audit. Architecture, language tiers, storage, thresholds and product scope above are design decisions to validate; competitor performance and future Rhumbly superiority have not been independently confirmed.
