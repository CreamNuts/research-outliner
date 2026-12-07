# Changelog

All notable changes to the `research` plugin and `rgraph` CLI are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.0.1] - 2026-12-07

Initial public release of the `research` multi-harness plugin and `rgraph` Rust CLI.

### Highlights

- **Structured reasoning graph (`research-graph/v3`)**: Single git-friendly `research/graph.jsonl` with four record kinds (`Question`, `Claim`, `Work`, `Decision`), short natural-language `title` support, dated `positions`/`outcomes`, `bears`/`shows`/`uses`/`on`/`replaces` links, and unknown-field preservation.
- **Atomic, zero-dependency Rust CLI (`rgraph`)**: Ships prebuilt binaries for Apple silicon macOS (`darwin-arm64`) and static musl x86_64 Linux (`linux-x86_64`) with advisory file locking (`.graph/lock`), pre-write integrity validation (`ensure_clean`), non-fatal session logging, and CLI commands:
  - Read & inspect: `outline`, `scope [--full]`, `show [--full]`, `where [--json [--compact]]`, `rules`, `check [--all] [--ids]`, `survey`, `--version`
  - Atomic mutations: `init`, `add`, `outcome [--amend <N> --expect-hash <H> --done --detail]`, `position`, `set [--append-detail]`, `splice [--expect-hash <H>]`
  - Mode & setup: `on`, `off`, `hook`, `setup [--apply]`
- **Explicit per-conversation research mode across Claude Code, Codex, and Antigravity**:
  - Opt-in via `research-start` (`rgraph on`) with zero overhead on normal conversations.
  - Unified T3 Code thread identity (`T3CODE_THREAD_ID`) so switching agents (`Claude → Codex → Antigravity`) keeps one continuous session.
  - Read-only `$HOME` sandbox support (all essential session logs live under `<graph dir>/.graph/sessions/`).
- **Lifecycle hooks (`session-start`, `prompt`, `session-end`)**:
  - Budgeted (`≤ 9 KB`) re-injection of writing rules, question outline, and active branch scope after compaction, resume, or agent takeover.
  - Cross-conversation change notifications (in-scope edits, `uses` and `bears` cross-branch dependencies, sessionless CLI edits, and external `git pull` drift detection).
  - Exponential-backoff write-gap reminder pulse (`5 → +10 → +20` turns or `6 → 12 → 24` hours without a graph write, resetting on write) plus 24-hour periodic rules refresh on Antigravity.
- **Four explicit-invocation skills**:
  - `research-start` — Switch research mode on and orient to a question branch.
  - `research-where` — Compact single-screen visual session compass powered by `rgraph where --json --compact` (hard `11 KB` cap, `in_session` badges, grounded KPI tiles, and `.svg`/`.png` export).
  - `research-explain` — Intuitive 4-act visual method & bottleneck storyboard in plain action language with simple 2D SVGs and zero equations.
  - `research-import` — Initialize `research/graph.jsonl` from existing docs/logs/git history or catch up and tidy a live graph safely via CLI.
