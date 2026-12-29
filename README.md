<h1>
<picture>
  <source media="(prefers-color-scheme: dark) and (max-width: 600px)" srcset="docs/assets/banner-dark-narrow.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/banner-light-narrow.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg">
  <img alt="Rhumbly. Local code intelligence for coding agents." src="docs/assets/banner-light.svg" width="100%">
</picture>
</h1>

<p align="center">
  <b>Ask where code is defined, who calls it and what a change affects, with the file and line behind every answer.</b>
</p>

<p align="center">
  Rust · C# · PHP · TypeScript · JavaScript · Python · Go
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#why-rhumbly">Why</a> ·
  <a href="#measurements">Measurements</a> ·
  <a href="#use-it-with-your-agent">Agent setup</a> ·
  <a href="#commands">Commands</a> ·
  <a href="#what-rhumbly-does-not-do">Limits</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark) and (max-width: 600px)" srcset="docs/assets/terminal-dark-narrow.svg">
  <source media="(max-width: 600px)" srcset="docs/assets/terminal-light-narrow.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/terminal-dark.svg">
  <img alt="Real Rhumbly output from Flask. rhumbly callees Flask.full_dispatch_request lists four calls with their lines. rhumbly callers Flask.make_response lists one linked call, and keeps four calls that only share the name apart." src="docs/assets/terminal-light.svg" width="100%">
</picture>

<p align="center">
  <sub>Real output from <a href="https://github.com/pallets/flask">Flask</a>. The call Rhumbly can link is kept apart from calls that only share the name.</sub>
</p>

<details>
<summary>The same output as text</summary>

What does this method call?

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

And who calls this one?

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

</details>

## Quick start

You need Git and [Rust](https://rustup.rs). There is no released package: build from a checkout of this repository. Windows is not supported yet.

```sh
cargo install --locked --path crates/cli
```

The command is the same in PowerShell, cmd and Git Bash. It installs `rhumbly` into `~/.cargo/bin` (`%USERPROFILE%\.cargo\bin` on Windows), which rustup adds to `PATH`. Open a new terminal after installing Rust, then check which binary runs:

| Shell | Check |
| --- | --- |
| PowerShell, cmd | `where.exe rhumbly` |
| Git Bash, Linux, macOS | `command -v rhumbly` |

Later, `rhumbly update` installs the latest `main` from GitHub with cargo. It uses the network.

Then, in any repository you want to explore:

```sh
rhumbly init && rhumbly index
rhumbly callers MyFunction
```

Run `rhumbly index` again after larger changes.

## Why Rhumbly

A rhumb line is a course you can hold: one bearing from where you are to where you need to be. Rhumbly answers the questions that come before every change: where is this defined, who calls it, what breaks if I touch it, which tests matter.

It is one Rust binary with a local SQLite index. Your code stays on your machine, there is no account, and the index is a file inside your Git directory.

- **Answers with evidence.** Every result carries its file, line and a certainty label. A call that Rhumbly can only match by name is listed as `name only`, never presented as a link.
- **Honest about gaps.** Rhumbly says when a file changed after indexing, when an answer was cut, and which files it could not parse.
- **Small output.** Results are grouped by file and function, with a hard size limit you control. Agents spend their context on your code.
- **Safe by default.** Rhumbly never edits source files. Language servers and project builds run only when you pass an explicit trust flag.
- **Works in every worktree.** Each Git worktree has its own index, so parallel agents do not see each other's changes.

## Measurements

A repository of 10,000 to 100,000 lines is typically indexed in **0.4 seconds**. Finding a definition or its callers then takes about **10 milliseconds**, even at several hundred thousand lines.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/indexing-dark.svg">
  <img alt="Scatter chart of first index time against lines of code for 68 repositories, from 10 milliseconds for the smallest to 30 seconds for webpack" src="docs/assets/indexing-light.svg" width="840">
</picture>

| Repository size | Repositories | First index, median (slowest) | Index again, nothing changed | Find callers, median (p95) | Search text, median (p95) |
| --- | --- | --- | --- | --- | --- |
| Under 10K lines | 7 | 27 ms (107 ms) | 10 ms | 7 ms (9 ms) | 6 ms (17 ms) |
| 10K to 100K | 31 | 354 ms (1.0 s) | 26 ms | 8 ms (20 ms) | 14 ms (52 ms) |
| 100K to 1M | 28 | 2.6 s (10.2 s) | 214 ms | 11 ms (30 ms) | 89 ms (463 ms) |

**Very large repositories are slower.** Two repositories between 1 and 2 million lines took 13 and 30 seconds. Four with more than 2 million lines (ASP.NET Core, Symfony, VS Code and Kubernetes) are left out of the charts: one run stores a limited amount of facts, so they need `rhumbly index` more than once before every file is covered. Text search in repositories of this size can take seconds, and 4 of the 2,880 queries stopped at the 10-second limit with a partial answer.

<details>
<summary>More charts: query times and indexing speed by language</summary>
<br>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/queries-dark.svg">
  <img alt="Bar chart of median query times by repository size: 6 to 13 milliseconds for definitions, callers and references, and up to 89 milliseconds for text search" src="docs/assets/queries-light.svg" width="840">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/languages-dark.svg">
  <img alt="Bar chart of lines indexed per second by main language, from 112 thousand for TypeScript to 42 thousand for C#" src="docs/assets/languages-light.svg" width="840">
</picture>

</details>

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

[Full command reference](docs/commands.md): every command, its options and the guide for each.

## What Rhumbly does not do

- It is version 0.1, built from source, and not yet released as a package.
- Windows is not supported yet.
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
