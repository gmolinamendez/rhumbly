# Workspace inspection

`rhumbly workspace [--repo PATH] [--format compact|json|jsonl]` inspects a Git worktree or a plain directory before indexing. The Rust entry point is `rhumbly_workspace::discover_topology(&Path)`. The MCP `workspace` tool inspects the repository selected at server startup and returns the same JSON report as the CLI (FR-01, FR-12).

JSON and JSONL each emit one `rhumbly.workspace.v1` report. The report includes the canonical `root`, `git` identity (`main` or `linked` and the HEAD revision if available), and repository-relative `submodules`, `nested_repositories`, and `manifests`. A plain directory has `git: null`. A submodule's `present` field means its directory exists. Its `initialized` field means the directory has a regular `.git` file or directory. Git markers are identified without opening nested Git metadata. Submodule URLs are omitted.

The scan recognizes Cargo, npm and Yarn `package.json` workspaces, pnpm workspace files, .NET solutions and C# projects, Composer, Python `pyproject.toml`, Go modules and workspaces, and the TypeScript and JavaScript project configs `tsconfig.json` and `jsconfig.json`. Solution project paths and Go workspace `use` paths appear in `members` when they are repository-relative declarations without parent traversal. Cargo and JavaScript `members` are declared patterns relative to their manifest directory. They are reported without glob expansion. pnpm supports ordinary block and flow lists under the top-level `packages` key. Build manifests in nested repositories are listed when visible from the selected root.

Each manifest has an `sdk` object containing literal declarations where available.
Cargo reports `edition` and `rust-version`, including defaults declared in `workspace.package`
when there is no package-level string. C# projects report unconditional literal
`TargetFramework` and `TargetFrameworks` properties. Go reports `module`, `go`
and `toolchain`. Package JSON reports the string entries of `engines`, Composer
reports the requirement on `php`, and pyproject reports `requires-python`.
These declarations describe project requirements and settings.

The scan honors repository `.gitignore` and `.rhumblyignore` rules and Rhumbly's built-in secret exclusions. It skips symlink paths and excludes `.git` and `.rhumbly` contents. It runs no build, Git subprocess, clone, or network request and writes no repository or index files.

The walk is limited to 32 levels and 50,000 directory entries. The report allows up to 1,024 records and 512 KiB of path, member and SDK data, with at most 256 member declarations and 256 SDK declarations per manifest. Parsed inputs are limited to 256 KiB each and 8 MiB total. `truncated: true` marks a limit or an input or filesystem error that prevented full inspection. Oversized or unreadable ignore files cause the affected directory to be skipped. JSON output is ordered by relative path within each list.
