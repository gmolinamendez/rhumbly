---
name: rhumbly-eval
description: Use when designing, running, changing or reporting any Rhumbly benchmark or evaluation — retrieval recall, call-graph or reference accuracy, latency, indexing time, memory, token efficiency, agent task success, competitor comparisons , or writing results for a README, blog, release note or PR.
---

# Rhumbly evaluation

## Overview

Evaluation is an Rhumbly product subsystem (`eval/` crate + `eval/` data), governed by `PRODUCT.md` §7. A number is publishable only when it comes from the locked held-out set, with independent truth, identical conditions per tool, and confidence intervals. Everything else is a development signal.

## Claim gate (apply before writing any result anywhere public)

A result may appear in public text (README, blog, release notes, docs) only if **all** hold:

1. Run on the locked held-out set, never data used for tuning.
2. Truth is independent of the tool being scored (never Rhumbly adapter output scoring Rhumbly).
3. Every tool ran on identical hardware, scope, budget, tokenizer and cache state.
4. Failures, timeouts and crashes are counted and reported, never dropped.
5. Paired bootstrap 95% CI, clustered by task/repo, supports the specific claim.
6. A `eval/results/<date>-<sha>/` directory with raw outputs and reproduction commands exists.

An Rhumbly-only absolute number (no baseline named or implied) needs gates 4 and 6 plus recorded hardware, corpus and cache state next to the number.

If any fails, the public output is **no comparative number**. Report instead: what was measured internally, why it is not yet valid, and when the valid run lands. "Preliminary", "upper bound" and "early results" labels do not rescue a number that fails the gate.

| Rationalization | Reality |
|---|---|
| "Label it preliminary / upper bound" | Readers quote the number, not the caveat. Gate failed = not published. |
| "The competitor crashed, that is a reliability result" | Unverified until reproduced with documented config and reported upstream. |
| "Spot-checked 10 edges, good enough truth" | Truth must be independent and sampled per language and edge type, including misses. |
| "Founder needs a strong claim" | `PRODUCT.md`: no superiority marketing without reproducible results. |

## Required protocol (PRODUCT.md §7 — do not shrink)

| Area | Requirement |
|---|---|
| Corpora | ≥60 pinned repos across semantic-tier languages, ≥10 C#, ≥10 PHP; polyglot monorepos, multi-repo services, broken builds, generated code; 10k/100k/1M+ LOC bands |
| Adversarial | Overloads, generics, virtual dispatch, reflection, DI, aliases, renames, build targets, encodings, worktree races |
| Truth | Independent compiler/static-analyzer references + manually adjudicated samples; separate direct targets, possible dispatch targets, observed runtime |
| Queries/tasks | Independently labeled held-out relevance queries; real pre-fix issue snapshots with hidden tests; no future-commit leakage; locked holdout |
| Baselines | Native agent tools (grep/read), ripgrep, comparable tools at pinned versions + current stable, IDE/compiler navigation. Unsupported = reported, never scored correct |
| Conditions | Cold, warm and dirty-tree runs; index setup, semantic builds, model use and amortization timed separately |
| Agent study | ≥100 held-out tasks, ≥2 agent/model configs, ≥3 runs per condition; matched prompts/tools/permissions/budgets/revisions; count all tool-overhead tokens; judge by hidden tests, not self-report |
| Analysis | Per-language, per-edge, per-task breakdowns; micro/macro P/R/F1; coverage + abstentions; p50/p95/p99; failure counts; paired bootstrap 95% CI clustered by task/repo |
| Ablations | lexical only, +AST, +semantic, +graph, +embeddings, +context packing |
| Hardware | Reference workstation (8+ cores, 24 GB, SSD); record exact CPU/OS/cache state; native runs only, never Docker on macOS |
| Gates | Thresholds in `PRODUCT.md` §7 table (accuracy, budget compliance 100%, warm p95, lexical ≤2× ripgrep, indexing, freshness) |

## Layout

```
crates/eval/            # Rust harness: runners, metrics, stats, budget/tokenizer (shared by all tools)
eval/corpus/repos.toml  # url, pinned sha, language, LOC band, license
eval/queries/{dev,holdout}.jsonl   # holdout hash-locked; CI fails on edit or reference from tuning code
eval/truth/             # independent labels + adjudication + agreement stats
eval/fixtures/          # adversarial cases
eval/results/<date>-<sha>/  # raw outputs, env.json (hardware, tool versions), summary, commands
```

## Common mistakes

- Comparing Rhumbly warm vs competitor cold. Measure each phase separately for every tool.
- Different budgets or tokenizers per tool. One shared budget enforcer.
- Choosing a different statistical test ad hoc. Use the paired clustered bootstrap from §7.
- Shrinking corpus or task counts to "start small" and reporting it as the protocol. Small runs are dev signal; name them that way.
- Reporting averages only. A single repo or language can hide in a mean; always break down.
