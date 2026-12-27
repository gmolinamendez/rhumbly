# Contributing to Rhumbly

Thank you for your interest in contributing to Rhumbly.

## Prerequisites

- Native Rust toolchain pinned in [rust-toolchain.toml](rust-toolchain.toml).
- Optional: `cargo-deny` for dependency, advisory, and license checks.

## Project Guidelines

- [PRODUCT.md](PRODUCT.md) is the source of truth for requirements (`FR-01`–`FR-14`), invariants, and evaluation release gates. Cite requirement IDs in PRs when changing behavior.
- [AGENTS.md](AGENTS.md) documents architecture boundaries, correctness invariants, and Rust conventions.
- Do not modify `eval/queries/holdout.*` unless explicitly authorized; CI rejects unauthorized holdout changes.
- Do not publish comparative benchmark or accuracy claims unless they satisfy all six claim-gate conditions in `PRODUCT.md` §7.

## Local Verification

Run the full check suite before opening a pull request:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
```

## Pull Requests

Fork the repository, push to your fork and open a pull request. `main` changes only through a pull request approved by Jose Pacheco (`@pacheco20222`), and he approves each CI run for outside contributions. Keep one behavior per pull request, and say what you tested, on which operating system, and what you did not test. [CLAUDE.md](CLAUDE.md#working-together) has the full workflow, including Windows and evaluation work.

## License

By contributing to Rhumbly, you agree that your contributions will be licensed under the [Apache License 2.0](LICENSE).
