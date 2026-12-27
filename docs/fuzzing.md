# Fuzzing

Fuzz targets live in `fuzz/`, a separate Cargo workspace. They need nightly and libFuzzer through `cargo-fuzz`; the main workspace stays on the pinned stable toolchain. AGENTS.md requires a fuzz target for anything that parses untrusted input.

| Target | Covers | Invariants |
|---|---|---|
| `relative_path` | `RelativePath::new` | Never panics. Accepted paths are non-empty, relative, NUL-free, with no empty, `.` or `..` components. |
| `value_parsers` | `ContentHash`, `Revision`, `SymbolKind` parsing | Never panics. Accepted values round-trip (hex case-insensitively, since output is canonical lowercase). |
| `context_handle` | `Handle::decode` for `rhumbly expand` handles | Never panics. Accepted handles are at most 2,048 characters, name a non-empty range, and re-encode to exactly the input. |
| `context_terms` | `extract_terms` and `sub_words` for `rhumbly context` task text | Never panics. At most 32 terms, none empty; identifier sub-words are at least 3 bytes. |
| `extract` | Rust, C# and PHP Tree-sitter extractors on arbitrary bytes (first byte selects the language) | Never panics. Symbols have non-empty names, in-bounds ranges, name range inside the definition, and parents before children. |
| `scip_decode` | `rhumbly_eval::scip::decode`, the bounded SCIP protobuf decoder used for evaluation truth | Never panics on arbitrary bytes; limits and malformed wire data return typed errors. |

## Running

```bash
rustup toolchain install nightly --profile minimal
cargo +nightly install cargo-fuzz --version =0.13.2 --locked
cd fuzz
cargo +nightly fuzz run extract -- -max_total_time=300 -max_len=65536 -rss_limit_mb=4096
```

Commit any crash input that reveals a real bug as a regression test in the owning crate, not as a fuzz artifact.

## Campaign log

Short local smoke campaigns on macOS arm64. These are development signals, not coverage claims.

| Date | Target | Runs | Result |
|---|---|---|---|
| 2026-12-12 | `relative_path` | ~23.6M in 30 s | no crashes |
| 2026-12-12 | `value_parsers` | ~20.2M in 30 s | no crashes after fixing an over-strict invariant in the target (uppercase hex is accepted on input and canonicalized) |
| 2026-12-12 | `extract` | ~439k in 120 s (max_len 64 KiB) | no crashes |
| 2026-12-13 | `scip_decode` | ~885k in 120 s (max_len 64 KiB, seeded from a real rust-analyzer index prefix) | no crashes |
| 2026-12-13 | `extract` | ~149k in 120 s (max_len 64 KiB), after adding Rust fields and PHP promoted properties | no crashes |

**Not yet done:** long campaigns, coverage analysis (`cargo fuzz coverage`), a seed corpus from real-world C#/PHP files, a target for the search matcher and snippet code, and fuzzing in CI.
