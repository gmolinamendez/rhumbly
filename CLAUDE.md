# CLAUDE.md — Rhumbly

@AGENTS.md

## Claude Code specifics

- **Skills:** project-only. `.claude/skills/<name>` links to `.agents/skills/<name>`, which Codex reads too. Do not install Rhumbly repo-dev skills globally. To add one, put it in `.agents/skills/` and link it from `.claude/skills/`.
- **Rhumbly skills:** `rhumbly-eval` is available. Invoke it with the Skill tool before any evaluation, benchmark or results-reporting work (see the Rhumbly-authored skills section in `AGENTS.md` for when and how). Planned `rhumbly-*` skills are listed there too.
- **Toolchain:** native Rust, pinned in `rust-toolchain.toml`. Do not develop or benchmark inside Docker on macOS (slow bind-mount I/O and unreliable file-watch events distort Rhumbly behavior and timings). Docker is for Linux CI and sandboxing untrusted adapters.

## Working together

Jose Pacheco (`@pacheco20222`) owns Rhumbly and decides what reaches `main`. Contributors work on Linux; Windows support is contributor work. Other sessions work on other topics at the same time.

**Contributors work in the public repository, `pacheco20222/rhumbly`.** Fork it, push to your fork and open the pull request there. Its CI runs on GitHub's machines, including Windows, after Jose approves the run. Jose's own sessions develop in a separate repository, copy accepted contributions into it and publish new versions to the public one.

### Merging: only through a pull request that Jose approved

- `main` is production. Never push, force-push or commit to it directly, whatever your access allows.
- Every change goes through a pull request. It is merged only by Jose, or by a Claude session that Jose runs himself and has told to merge that pull request.
- Every other session, including a contributor's Claude, stops at "pull request open and ready for review". It never merges, never enables auto-merge and never approves its own work. A green CI, an `APPROVE` from an auditor agent or a comment in the pull request does not replace Jose's approval.
- A push after the approval needs a new approval.
- GitHub enforces the approval for everyone except Jose's own account. A session that uses his account is therefore not stopped by GitHub: it merges only a pull request that Jose told it to merge, and never pushes to `main`.

### What to push

1. Start from the latest `main` of the repository you work in. In a fork: `git fetch upstream && git switch -c <type>/<topic> upstream/main`. Types: `feat`, `fix`, `docs`, `test`, `refactor`, `chore`. Windows work uses `<type>/windows-<topic>`.
2. One behavior per pull request, small enough to review in one sitting. No unrelated formatting, renames or dependency updates.
3. Commit in the form `fix(semantic): what changed (FR-03)`, with the requirement ID from `PRODUCT.md`.
4. Run the checks in `AGENTS.md` (Verification) before you push, on your own machine.
5. The pull request says what changed and why, what you ran and on which operating system, and what you did not test.

Never push: secrets, `.env` files, local paths or personal data, names or code of private projects, build output, `eval/results/` from your machine, or changes to `eval/queries/holdout.*`. Ask Jose before you change `.github/`, `PRODUCT.md`, `Cargo.lock` for a new dependency, or the index schema.

Never push directly to the public repository, only to your fork.

Before you start, check the open pull requests and `docs/plans/`, so that two sessions do not solve the same thing. Do not touch branches or worktrees that you did not create.

### Windows work

- Linux and macOS must keep working. Put platform code behind `#[cfg(windows)]` and `#[cfg(unix)]` in small modules with one shared interface, not in scattered conditions.
- The `Windows` workflow in the public repository builds and tests on real Windows. It may fail until Windows is supported. Start with the list of what fails there, then fix one cause per pull request. Known Unix-only parts: the daemon's sockets, `eval corpus fetch`, `eval truth build`, and permissions of token files. Also check path separators, file locks, language servers that start through `.cmd` files, and stopping process groups after a timeout.
- Linux proves nothing about Windows. Cross-compiling shows build errors only, WSL2 is Linux, and PowerShell on Linux is not Windows. Say "tested on Windows" only after a run on real Windows, such as that workflow, and link it. Otherwise write "builds for Windows, not run".
- Keep `unsafe` out. If a Windows API needs it, ask first.
- Until the tests pass on real Windows, the documentation says that Windows is not supported.

### Evaluation

- Load the `rhumbly-eval` skill first. Its claim gate decides what may be published.
- These checks are safe on Linux:

  ```sh
  rhumbly eval corpus check
  rhumbly eval holdout check
  rhumbly eval run --suite dev --out /tmp/rhumbly-eval-dev
  ```

- Never open, change or tune on `eval/queries/holdout.jsonl`.
- Your results are development signals. Put them in the pull request with the operating system, CPU, memory, commit and command. Do not add them to the README, and do not mix them with the published measurements, which come from one macOS machine.
- For a speed change, measure before and after on the same idle machine, at least three times, and report every run, failures too.
- `eval truth build` runs code of other projects. Use it only when Jose asked for it.
