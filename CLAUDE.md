# CLAUDE.md — Rhumbly

@AGENTS.md

## Claude Code specifics

- **Skills:** project-only. `.claude/skills/<name>` links to `.agents/skills/<name>`, which Codex reads too. Do not install Rhumbly repo-dev skills globally. To add one, put it in `.agents/skills/` and link it from `.claude/skills/`.
- **Rhumbly skills:** `rhumbly-eval` is available. Invoke it with the Skill tool before any evaluation, benchmark or results-reporting work (see the Rhumbly-authored skills section in `AGENTS.md` for when and how). Planned `rhumbly-*` skills are listed there too.
- **Toolchain:** native Rust, pinned in `rust-toolchain.toml`. Do not develop or benchmark inside Docker on macOS (slow bind-mount I/O and unreliable file-watch events distort Rhumbly behavior and timings). Docker is for Linux CI and sandboxing untrusted adapters.
