# Build, test, run, and CI targets

Run `rhumbly targets --repo PATH --format json` to discover targets before indexing. The MCP `targets` tool takes an empty argument object and uses the same discovery function. This implements run configuration discovery (FR-01, FR-11, FR-12).

JSON and JSONL emit one `rhumbly.targets.v1` report with the selected worktree's HEAD revision, a `targets` array, and a `truncated` flag. Each target contains its name, kind, command, relative working directory, source path, UTF-8 byte range, BLAKE3 file hash, revision, extractor, and certainty. The range and hash describe the current file bytes, which may include working-tree changes. A plain directory has no revision. Compact output escapes control characters.

| Source | Evidence |
|---|---|
| Cargo | Package and workspace build/test invocations, declared bins/examples/tests/benches, and conventional files visible to the walker |
| npm, pnpm, Yarn | `package.json` scripts and package manager hints from `packageManager` or visible lockfiles |
| Composer | String and array script declarations |
| .NET | Solution and project build/test invocations, literal executable `OutputType` and `IsTestProject` properties |
| Python | Installed script names declared in `project.scripts` and `project.gui-scripts` |
| Go | Main packages and packages containing visible `_test.go` files |
| Make | Literal targets in standard Makefile names |
| GitHub Actions | Literal jobs and their step `run` values, including block scalar source text |

`explicit` marks declarations. `inferred` marks conventions and tool invocations derived from project identity. Commands are descriptive text. Rhumbly never executes them, and you must review them before running them. CI jobs and Python script targets have an empty command field. CI steps report only their byte range in the workflow file, never the step text, because step commands can embed credentials in forms no redaction rule covers; read the source range if you need the command. Rhumbly never evaluates expressions or imports, expands Make variables, or contacts a service. Build conditions, Go build tags and tool availability can affect which invocations work.

Discovery respects Git and Rhumbly ignore rules, skips symlinks, and does not create an index. It budgets up to 50,000 walk entries at depth 32, 256 KiB per source and 8 MiB of source bytes per call. Results have a shared output budget and at most 1,024 targets. Inputs outside these bounds or invalid supported manifests can set `truncated`. Make and workflow discovery recognizes literal declarations in the supported layouts.
