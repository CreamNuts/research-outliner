# Changelog

All notable changes to the `research` plugin and `rgraph` CLI are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.0.2] - 2026-12-09

Focused on start-time context ergonomics, mature-branch legibility, autonomous-loop hook continuity, and read-only graph access.

### Added

- **Read-only project digest (`rgraph brief [query]`)**: Pure read-only CLI digest (zero session writes or `.graph/` side effects) returning the question outline, Active Frontier spotlight, pending decisions, running/planned works, recent outcomes & decisions, newest `ref` paths, refuted dead-ends, and active peer sessions—preventing read-only, presentation, or forked sessions from reading raw multi-hundred-KB `graph.jsonl` files. Added read-only guidance in `plugin/rules/AGENTS.md` for Antigravity.
- **Open-branch operational brief & Active Frontier spotlight on bare `rgraph on`**: Starting research mode without arguments now automatically surfaces the Active Frontier question (ranked by newest direct activity with a fresh `running` tie-breaker), pending decisions, running/planned works, recent outcomes & made decisions, key `ref` files, refuted claims, and active peer sessions. Re-running bare `rgraph on` in a session with prior focus restores that branch's scope consistently.
- **Lightweight focus switching (`rgraph on --no-rules <id>`)**: Updates persistent session focus and renders only the target branch's `scope` + peer sessions without repeating the full rules and outline.
- **Compact hook rules (`rgraph/rules_compact.md`)**: Single `CLI=` path binding (~1.8 KB expanded vs. ~4.3 KB full rules) used inside lifecycle hooks (`HOOK_BUDGET = 9,000 B`), freeing ~7 KB for real graph context on compaction, resume, agent handover, and Antigravity periodic refreshes.
- **Architecture & design documentation (`docs/`)**: Added [`docs/architecture.md`](docs/architecture.md), [`docs/graph-model.md`](docs/graph-model.md), and [`docs/multi-agent.md`](docs/multi-agent.md), alongside a refreshed thesis-first `README.md` with editorial visuals.

### Changed

- **Safer, boundary-aware `research-start` skill & target matching**:
  - Removed unquoted `$ARGUMENTS` interpolation from the `research-start` shell preprocessing command (`!` now runs bare `rgraph on`, keeping free-form user prose out of the shell and eliminating quote/glob/redirection/`-` flag pitfalls).
  - Hardened `resolve_start_target` so only exact record IDs, `was` aliases, or exact full question titles lock persistent `on.question` focus; prose suggestions require identifier/whitespace boundaries and never falsely lock onto unrelated words.
  - Updated `research-start` response flow: concise 5–8 line orientation + prompt asking what to work on next when started without a task; switches persistent focus via `rgraph on --no-rules <id>` and proceeds directly when a task is given.
- **Balanced mature-branch `scope` & graceful budget shrinking**:
  - Added `refuted` claims (`기각된 주장 (재시도 주의)`), deduplicated newest `ref` paths (`핵심 참조 파일 (ref)`), `ref` + running latest-outcome lines on `work_item`, resolved 1-line `uses` summaries, and open-subtree `pending`/`running` rollups on parent questions.
  - Rebalanced section caps/priorities (`running` ≤ 6 sorted by latest activity, `claims` ≤ 8, guaranteed `keep = 2` on recent decisions and outcomes) and replaced single-pass byte slicing in `fit()` with a 3-pass graceful shrink so multibyte Korean rows never split mid-sentence inside hook budgets.
  - Secondary focus scopes in `mode_context` require at least `1,200 B` (preventing chopped stubs) and peer sessions sort overlapping `[겹침]` sessions first with overflow counts.
- **Antigravity autonomous-loop wakeup & 8-hour mode refresh**:
  - `PreInvocation` deduplication now re-evaluates unchanged `lastUserInput` when `>= 20` minutes have elapsed since the previous `seen` (or `invocationNum == 1` after `>= 1` minute), preventing hooks and pulses from stalling during multi-hour autonomous background experiment loops.
  - Tightened Antigravity's periodic refresh from `24h` to `8h` and upgraded it from rules-only to compact rules + outline + active focus scope (strictly within `9,000 B`).

### Fixed

- **Strict `9,000 B` hook output cap**: Bounded `changes` to `2,400 B` (truncating long IDs in display lines) and enforced a single final byte clamp on assembled newcomer/pulse payloads so hooks can never exceed `HOOK_BUDGET`.
- **Same-date outcome ordering**: Added descending outcome-index tie-breakers in both `scope` and `project_brief` so newest outcomes appended on the same date appear first instead of oldest.
- **`scope --full` ref completeness**: Removed the 20-ref cap in `--full` mode and wired omitted `ref` counts into budgeted `scope` and `project_brief`.
- **Stale `running` frontier bias**: `frontier_questions` now ranks by `max_direct_date` first so an old unclosed `running` work no longer outranks recent activity on another branch.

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
