# Third-party dependencies

Direct dependencies, exact-pinned in the crate manifests (`Cargo.lock` is committed). Required by AGENTS.md: audit and record the license of every reused component. Update this table whenever a direct dependency is added, removed or upgraded.

Licenses come from crate metadata (`cargo metadata`). The transitive tree uses only permissive licenses: MIT, Apache-2.0 (incl. LLVM exception), Unlicense, BSD-3-Clause, Zlib, CC0-1.0, MIT-0 and Unicode-3.0. Some crates are dual-licensed with LGPL-2.1-or-later as an option; Rhumbly takes the MIT/Apache option.

| Crate | Version | License | Used by | Why |
|---|---|---|---|---|
| anyhow | 1.0.105 | MIT OR Apache-2.0 | cli | Error reporting in the binary only |
| clap (derive) | 4.6.10 | MIT OR Apache-2.0 | cli | Argument parsing |
| serde (derive) | 1.0.230 | MIT OR Apache-2.0 | core, cli | Output schemas |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | cli | `json` / `jsonl` output |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | libraries | Typed library errors |
| gix | 0.91.0 | MIT OR Apache-2.0 | workspace | Git discovery, HEAD, worktrees |
| rustix (Unix, fs) | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | workspace | Descriptor-relative file opens and metadata |
| ignore | 0.4.35 | Unlicense OR MIT | workspace | Gitignore-aware walking (ripgrep) |
| rusqlite (bundled) | 0.44.0 | MIT (SQLite: public domain) | store | SQLite WAL store |
| blake3 | 1.8.9 | CC0-1.0 OR Apache-2.0 (OR Apache-2.0 WITH LLVM-exception) | index, search, workspace | Content hashing |
| grep-searcher | 0.1.18 | Unlicense OR MIT | search | Line-oriented search (ripgrep) |
| grep-regex | 0.1.15 | Unlicense OR MIT | search | Regex matcher (ripgrep) |
| grep-matcher | 0.1.10 | Unlicense OR MIT | search | Matcher trait (ripgrep) |
| tree-sitter | 0.27.2 | MIT | adapters | Bounded structural parsing |
| tree-sitter-rust | 0.24.2 | MIT | adapters | Rust grammar |
| tree-sitter-c-sharp | 0.24.0 | MIT | adapters | C# grammar |
| tree-sitter-php | 0.25.2 | MIT | adapters | PHP grammar |
| tree-sitter-typescript | 0.23.2 | MIT | adapters | TypeScript and TSX grammars |
| tree-sitter-javascript | 0.25.0 | MIT | adapters | JavaScript and JSX grammar |
| tree-sitter-python | 0.25.0 | MIT | adapters | Python grammar |
| tree-sitter-go | 0.25.0 | MIT | adapters | Go grammar |
| tree-sitter-language (transitive) | 0.1.9 | MIT | adapters | Shared grammar ABI type |

Dev-only: proptest 1.12.0, tempfile 3.27.0, assert_cmd 2.2.2, predicates 3.1.4 (all MIT OR Apache-2.0).

Fuzzing only (separate `fuzz/` workspace, not shipped): libfuzzer-sys 0.4.13, licensed (MIT OR Apache-2.0) AND NCSA. NCSA covers the bundled LLVM libFuzzer sources. See `docs/fuzzing.md`.

## Notes

- **gix features:** `default-features = false`, with `sha1` and `sha256` for repositories in either object format. Unix no-follow opens use `rustix`.
- **Bundled SQLite:** `libsqlite3-sys` 0.41.0 bundles SQLite 3.55.0 (from `sqlite3/sqlite3.c`). Keep it at 3.54.0 or later, which fixes the 2026 FTS5 and expression-depth CVEs (e.g. CVE-2026-119373, CVE-2026-119376).
- **Advisory check (2026-12-12):** searched for advisories, no affecting advisory found for the current pins. The gix advisories GHSA-q54r-jf2p-rfr2, GHSA-f26g-jm89-4g65 and GHSA-fr8x-3vfx-f45h are fixed below 0.91.0. `cargo audit` 0.23.0 (RustSec, 1,641 advisories) found no vulnerabilities in `Cargo.lock` (220 crates) or `fuzz/Cargo.lock` (177 crates) on 2026-12-12. `cargo deny check` passes against `deny.toml` (license allowlist, crates.io only, no wildcards, yanked crates denied). CI runs cargo-deny on every push and PR. Duplicate versions (hashbrown, parking_lot, lock_api, redox_syscall via gix) are warnings only.
- **Tree-sitter:** the pinned crate sources include MIT license texts for the runtime, all three grammars, and the shared `tree-sitter-language` 0.1.9 crate.
- **No code copied** from other code-intelligence tools. Rhumbly is an independent implementation.
