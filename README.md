<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/logo-dark.svg">
    <img alt="Rhumbly" src="docs/assets/logo-light.svg" height="110">
  </picture>
</h1>

*A rhumb line is a course you can hold: one bearing from where you are to where you need to be.*

**Code intelligence for coding agents and the people who work with them.** Rhumbly indexes a repository on your machine and answers the questions that come before every change: where is this defined, who calls it, what breaks if I touch it, which tests matter.

It is one Rust binary with a local SQLite index. Your code stays on your machine, there is no account, and the index is a file inside your Git directory.

`Rust` · `C#` · `PHP` · `TypeScript` · `JavaScript` · `Python` · `Go`

[Quick start](#quick-start) · [Measurements](#measurements) · [Use it with your agent](#use-it-with-your-agent) · [Commands](#commands) · [Limits](#what-rhumbly-does-not-do)

## See it work

Real output, from [Flask](https://github.com/pallets/flask). What does this method call?

```console
$ rhumbly callees Flask.full_dispatch_request
definition src/flask/app.py:1023:9 Flask.full_dispatch_request
4 calls to 4 definitions in 1 file  inferred own_type
(same file)
  Flask.preprocess_request:1409 at 1049
  Flask.dispatch_request:993 at 1051
  Flask.handle_user_exception:880 at 1053
  Flask.finalize_request:1056 at 1054
no callable target found in the index (2 calls): warn, send
-- 6 results  generation 1  fresh
```

And who calls this one? Rhumbly keeps the call it can link apart from calls that only share the name:

```console
$ rhumbly callers Flask.make_response
definition src/flask/app.py:1267:9 Flask.make_response
1 call in 1 file  inferred own_type
src/flask/app.py
  Flask.finalize_request: 1078
name only, not links: 4 calls in 3 files, 2 definitions share the name
src/flask/helpers.py
  make_response: 197
tests: 3 calls in 2 files
...
```

## Why Rhumbly

- **Answers with evidence.** Every result carries its file, line and a certainty label. A call that Rhumbly can only match by name is listed as `name only`, never presented as a link.
- **Honest about gaps.** Rhumbly says when a file changed after indexing, when an answer was cut, and which files it could not parse.
- **Small output.** Results are grouped by file and function, with a hard size limit you control. Agents spend their context on your code.
- **Safe by default.** Rhumbly never edits source files. Language servers and project builds run only when you pass an explicit trust flag.
- **Works in every worktree.** Each Git worktree has its own index, so parallel agents do not see each other's changes.

## Quick start

You need Git and [Rust](https://rustup.rs). From a checkout of this repository:

```sh
cargo install --locked --path crates/cli
```

Then, in any repository you want to explore:

```sh
rhumbly init && rhumbly index
rhumbly callers MyFunction
```

Run `rhumbly index` again after larger changes.

## Measurements

A repository of 10,000 to 100,000 lines is typically indexed in **0.4 seconds**. Finding a definition or its callers then takes about **10 milliseconds**, even at several hundred thousand lines.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/indexing-dark.svg">
  <img alt="Scatter chart of first index time against lines of code for 68 repositories, from 10 milliseconds for the smallest to 30 seconds for webpack" src="docs/assets/indexing-light.svg" width="840">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/queries-dark.svg">
  <img alt="Bar chart of median query times by repository size: 6 to 13 milliseconds for definitions, callers and references, and up to 89 milliseconds for text search" src="docs/assets/queries-light.svg" width="840">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/languages-dark.svg">
  <img alt="Bar chart of lines indexed per second by main language, from 112 thousand for TypeScript to 42 thousand for C#" src="docs/assets/languages-light.svg" width="840">
</picture>

| Repository size | Repositories | First index, median (slowest) | Index again, nothing changed | Find callers, median (p95) | Search text, median (p95) |
| --- | --- | --- | --- | --- | --- |
| Under 10K lines | 7 | 27 ms (107 ms) | 10 ms | 7 ms (9 ms) | 6 ms (17 ms) |
| 10K to 100K | 31 | 354 ms (1.0 s) | 26 ms | 8 ms (20 ms) | 14 ms (52 ms) |
| 100K to 1M | 28 | 2.6 s (10.2 s) | 214 ms | 11 ms (30 ms) | 89 ms (463 ms) |

**Very large repositories are slower.** Two repositories between 1 and 2 million lines took 13 and 30 seconds. Four with more than 2 million lines (ASP.NET Core, Symfony, VS Code and Kubernetes) are left out of the charts: one run stores a limited amount of facts, so they need `rhumbly index` more than once before every file is covered. Text search in repositories of this size can take seconds, and 4 of the 2,880 queries stopped at the 10-second limit with a partial answer.

**How this was measured.** 72 open source repositories at [pinned commits](eval/corpus/repos.toml), one run each, on an Apple M4 Pro with 14 cores and 24 GB of memory, macOS 26.6. Each query is a new process, timed from start to exit, 40 per repository. The operating system's file cache was not cleared. No index run or query failed. The version measured was still called Atlas, so the raw data uses that name. These are times only and say nothing about how complete the answers are. Accuracy results will follow once they are measured on an independent, locked test set.

[Raw data and environment](eval/results/2026-12-26-e4309e6) · [Reproduce it](eval/performance/README.md)

## Use it with your agent

Rhumbly ships a [skill](skills/rhumbly/SKILL.md) that teaches an agent when to use which command. For Claude Code, from the Rhumbly checkout:

```sh
mkdir -p ~/.claude/skills/rhumbly
cp skills/rhumbly/SKILL.md ~/.claude/skills/rhumbly/SKILL.md
```

Then add one line to `~/.claude/CLAUDE.md`:

```markdown
For codebase discovery, load the `rhumbly` skill and use the Rhumbly CLI in the active worktree first. If the worktree has no index, run `rhumbly init && rhumbly index`.
```

| Agent | Setup | Index from inside the agent |
| --- | --- | --- |
| [Claude Code](docs/agent-setup.md#claude-code) | Skill and rule | Shell |
| [Codex CLI](docs/agent-setup.md#openai-codex-cli) | Skill, rule and a small MCP server | MCP `index` tool, because the Codex sandbox protects `.git` |
| [Cursor](docs/agent-setup.md#cursor) | Skill and rule | Shell, if its sandbox may write to `.git` |
| [Antigravity](docs/agent-setup.md#antigravity) | Skill and rule | Shell |
| [GitHub Copilot](docs/agent-setup.md#github-copilot) | MCP server and rule | MCP |
| [Grok Build](docs/agent-setup.md#grok) | Skill, rule or MCP server | Shell or MCP |

Agents without a shell can use every command through [`rhumbly mcp`](docs/mcp.md).

## Commands

| Question | Command |
| --- | --- |
| Where is this defined? | `rhumbly symbol TokenStore.refresh` |
| Show me the whole method | `rhumbly symbol TokenStore.refresh --source` |
| Who calls it? What does it call? | `rhumbly callers TokenStore.refresh`, `rhumbly callees TokenStore.refresh` |
| Who implements this interface? | `rhumbly implementations TokenStore` |
| Which routes exist, and who handles them? | `rhumbly app --category route` |
| What does my change affect? | `rhumbly impact --base HEAD`, `rhumbly tests --affected --base HEAD` |
| Give me context for a task | `rhumbly context 'Fix refresh token races' --tokenizer rhumbly-code-v1 --budget 5000` |
| Does it compile? Preview a rename | `rhumbly diagnostics --path FILE --trust-lsp`, `rhumbly semantic rename FILE --offset N --new-name NAME --trust-lsp` |

<details>
<summary><b>Full command reference</b></summary>

Run `rhumbly <command> --help` for exact options. Use `--format compact` for terminal reading or `--format json` for structured output on retrieval commands.

| Task | Commands |
| --- | --- |
| Prepare and monitor an index | `rhumbly init`, `rhumbly index`, `rhumbly status --coverage`, `rhumbly watch` |
| Find text, paths, or syntax | `rhumbly search PATTERN --mode literal`. Other modes include `regex`, `path`, and `ast`. Pass `--path GLOB` in any mode; for AST search, pass `--language` with `rust`, `csharp`, `php`, `typescript`, `javascript`, `python`, or `go`. [AST search](docs/search-ast.md) |
| Find definitions and call sites | `rhumbly symbol QUERY`, `rhumbly refs QUERY` |
| Read the source of a definition | [`rhumbly symbol QUERY --source`](docs/symbol.md) |
| Trace relationships | `rhumbly callers QUERY --depth 2`, `rhumbly callees QUERY`, `rhumbly implementations QUERY`, `rhumbly path FROM TO --max-depth 5`, `rhumbly query --cypher QUERY`. [Call evidence](docs/call-sites.md) · [Query grammar](docs/query.md) |
| Navigate and check live source | `rhumbly semantic definition --path src/main.rs --line 1 --col 1 --trust-lsp`, `rhumbly diagnostics --path src/main.rs --trust-lsp`. [Language servers and trust](docs/semantic.md) |
| Explore the published graph | `rhumbly graph`, `rhumbly graph --mode aggregate --depth 2`, `rhumbly graph --mode neighborhood --node NAME`, `rhumbly graph --mode cycles` |
| Map a repository | `rhumbly architecture --level module`, `rhumbly app`, `rhumbly deps`, `rhumbly targets`, `rhumbly knowledge`, `rhumbly workspace`. [Routes, dependency injection and Laravel facts](docs/app.md) · [Targets](docs/targets.md) |
| Inspect one file | `rhumbly outline PATH`, `rhumbly ast PATH`. [Syntax trees](docs/ast.md) |
| Inspect working-tree impact | `rhumbly status --git`, `rhumbly diff`, `rhumbly impact --base HEAD`, `rhumbly tests --affected --base HEAD`. Test selection suggests scope for your test runner. [Impact](docs/impact.md) · [Test scope](docs/tests.md) · [Generation diff](docs/diff.md) |
| Retrieve bounded task context | `rhumbly context TASK --tokenizer rhumbly-code-v1 --budget 5000`, `rhumbly expand HANDLE --tokenizer rhumbly-code-v1 --budget 1000`. [Budget and handle semantics](docs/context.md) |
| Manage explicit repository registrations | `rhumbly registry --registry repos.json list` |
| Ingest local runtime traces | `rhumbly traces ingest FILE`, `rhumbly traces list`. [Trace evidence](docs/traces.md) |
| Export and validate snapshots | `rhumbly export --format jsonl`, `rhumbly import --input input.jsonl --repo-id REPO_ID`. Import validates the versioned import format against an expected repository ID. [Export format](docs/export.md) |
| Inspect and maintain the index | `rhumbly doctor`, `rhumbly gc`. [Operations](docs/operations.md) |
| Start the agent transport | `rhumbly mcp --repo /path/to/target-worktree`. [MCP tool reference](docs/mcp.md) |
| Run the optional local daemon | `rhumbly daemon start`, `rhumbly daemon status --socket PATH --token-file PATH`, `rhumbly daemon stop --socket PATH --token-file PATH` |
| Browse a local graph | `rhumbly ui --port 0` or `rhumbly ui --token-file NEW_PATH` |
| Work with development evaluation data | `rhumbly eval --help`. [Evaluation harness](eval/README.md) |

`rhumbly graph` reads a pinned SQLite generation and supports `compact`, `json`,
and `jsonl`. The default summary reports node and edge counts, certainty, and
file and module hotspots ranked by incident edge count. Use `--strict` to
require a fresh generation, `--timeout` in seconds to set a query deadline,
and `--limit` to cap each result collection. The read-only MCP `graph` tool
uses the same command. [Graph arguments and defaults](docs/mcp.md#graph)

Find callers within three hops and return their names and paths.

```sh
rhumbly query --cypher "MATCH (a:symbol)<-[:calls*1..3]-(b:symbol) WHERE a.name = 'RefreshToken' RETURN DISTINCT b.name, b.path ORDER BY b.name LIMIT 20"
```

The daemon runs in the foreground and is optional for every one-shot CLI
query. It prints its socket and token file paths to stderr. Use those paths
with `daemon status` and `daemon stop`. The default socket is
`daemon/socket` under the workspace index directory, with the token at the
socket path plus `.token`. Use `--socket` to select a shorter path if needed.
The UI also runs in the foreground and prints its `127.0.0.1` URL and session
token to stderr. Both servers handle Ctrl-C. Token files are created with
owner-only permissions on Unix and must be new paths. Remove an old token
file after its session ends before reusing its path.

</details>

## What Rhumbly does not do

- It is version 0.1, built from source, and not yet released as a package.
- Call links come from syntax and imports. They show what the code says, not what runs: reflection, dynamic dispatch and generated code can be missed. Check important links in the source.
- Structural commands cover the seven languages above. Other languages get text search.
- Live diagnostics and rename previews need a [language server](docs/semantic.md) you install yourself.
- It does not edit, build, run, debug, or connect to databases.

Framework facts cover ASP.NET Core, Laravel, Symfony, Express, Fastify, NestJS, FastAPI, Flask, Axum, Actix, `net/http`, Gin and Echo, within the constructs listed by `rhumbly app --describe`.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for local verification steps and project conventions.

## Security

See [SECURITY.md](SECURITY.md) for private vulnerability reporting.

## License

Rhumbly is licensed under the [Apache License 2.0](LICENSE).
