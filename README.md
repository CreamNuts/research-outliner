# research-outliner

[![CI](https://github.com/CreamNuts/research-outliner/actions/workflows/ci.yml/badge.svg)](https://github.com/CreamNuts/research-outliner/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/CreamNuts/research-outliner)](https://github.com/CreamNuts/research-outliner/releases)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)

A multi-harness plugin for **Claude Code**, **Codex**, and **Antigravity** (including **T3 Code** multi-agent threads) that tracks the thought flow of a research project across parallel conversations.

Instead of burying hypotheses, experiments, and decisions inside long transcripts or sprawling markdown notes, each project maintains one structured, git-friendly `research/graph.jsonl` (`Question`, `Claim`, `Work`, `Decision`), updated atomically through the bundled `rgraph` Rust CLI and kept in sync by lightweight lifecycle hooks.

```text
research-start ──▶ rgraph CLI (atomic flock writes) ──▶ research/graph.jsonl (v3)
                         │                                      │
                   lifecycle hooks                    on-demand visual skills
            (compaction re-inject, peer                ├── research-where   (session compass)
             sync, write-gap reminder)                 └── research-explain (4-act storyboard)
```

## Highlights

- **Explicit opt-in research mode** — Activate per conversation with `research-start`. Ordinary coding or Q&A conversations incur zero context or hook overhead.
- **Cross-agent continuity in T3 Code** — Switch agents (`Claude → Codex → Antigravity`) inside the same T3 thread without losing your active research session or focus branch.
- **Atomic CLI-only writes & integrity guards** — `rgraph` serializes mutations under `.graph/lock`, refuses writes if `graph.jsonl` has corrupt lines or duplicate IDs, supports safe in-place outcome edits (`outcome --amend --expect-hash`), and preserves unknown fields for forward compatibility.
- **Smart lifecycle hooks** — Automatically re-injects writing rules and branch scope after compaction or takeover (`≤ 9 KB`), alerts active sessions when peer conversations or `git pull` change in-scope / `uses` / `bears` records, and gently reminds long-running sessions when graph recording falls behind.
- **On-demand visual skills** — Render a compact single-screen session compass (`research-where`) or a plain-language 4-act method & bottleneck storyboard (`research-explain`) inline in T3 Code, or export standalone `.svg` / `.png` files.
- **Zero runtime dependencies** — Ships prebuilt binaries for Apple silicon macOS (`darwin-arm64`) and static musl x86_64 Linux (`linux-x86_64`), and works seamlessly in read-only `$HOME` sandboxes.

## Supported Harnesses

| Harness | Start Mode | Session Compass | Method Explainer | Initial Import / Tidy |
|---|---|---|---|---|
| **Claude Code** | `/research:research-start [q]` | `/research:research-where` | `/research:research-explain [topic]` | `/research:research-import` |
| **Codex** | `$research:research-start [q]` | `$research:research-where` | `$research:research-explain [topic]` | `$research:research-import` |
| **Antigravity** | `/research-start [q]` | `/research-where` | `/research-explain [topic]` | `/research-import` |

> In T3 Code, the skill picker inserts `$research-*` triggers for Antigravity; the plugin's bundled `rules/AGENTS.md` automatically maps them to the matching skill.

## Quick Start

This repository is a plugin marketplace named `rgraph` shipping one installable plugin, `research` (only [`plugin/`](plugin/) is copied on install).

### Claude Code

Install in Claude Code first if you also use Antigravity (`rgraph setup --apply` reuses the marketplace checkout):

```sh
claude plugin marketplace add https://github.com/CreamNuts/research-outliner.git
claude plugin install research@rgraph
```

Inside a running session, run `/plugin marketplace add …`, `/plugin install research@rgraph`, and `/reload-plugins`. To install from a local clone, pass the local path instead of the URL.

### Codex

```sh
codex plugin marketplace add https://github.com/CreamNuts/research-outliner.git
codex plugin add research@rgraph
```

Trust the plugin hooks in Codex's `/hooks` (Codex prompts again after updates).

### Antigravity & T3 Code Profiles

```sh
~/.claude/plugins/marketplaces/rgraph/plugin/bin/rgraph setup --apply
```

This symlinks `~/.gemini/config/plugins/research` (or `$GEMINI_HOME`) to the marketplace checkout and copies the plugin into each T3 Code Antigravity profile (which runs commands inside a read-only `$HOME` sandbox). Run `rgraph setup` without `--apply` to inspect install status across all detected harnesses.

### Updating

```sh
claude plugin marketplace update rgraph
claude plugin update research@rgraph
codex plugin marketplace upgrade rgraph && codex plugin add research@rgraph
~/.claude/plugins/marketplaces/rgraph/plugin/bin/rgraph setup --apply
```

## Workflow & CLI Reference

1. **Initialize or import** — Start fresh with `rgraph init <root-id> --title "…" --text "…" --project <name>`, or run `research-import` to build a graph from existing docs, logs, and git history.
2. **Start research mode** — Invoke `research-start [question-id]` in any conversation you want tracked.
3. **Read & write through `rgraph`**:

| Command | Purpose |
|---|---|
| `rgraph outline` / `scope <q>` / `show <id>…` | Budgeted tree overview, branch scope, and record inspection (`#N [hash]` on outcomes) |
| `rgraph where [--json [--compact]]` | Deterministic session compass (focus branch, milestones, key claims, peer overlap, wrap checks) |
| `rgraph add <kind> <id> --title "…" --text "…" --under <q>` | Add a `question`, `claim`, `work`, or `decision` |
| `rgraph outcome <work> "…" [--supports C] [--weakens C] [--done]` | Append a dated finding (`--amend <N> [--expect-hash <H>]` edits safely in place) |
| `rgraph position <question> "…"` | Append the latest dated stance on a question |
| `rgraph set <id> [--status S] [--title "…"] [--append-detail "…"]` | Update fields or append detail notes non-destructively |
| `rgraph check [--all] [--ids a,b]` | Validate schema rules (exit 1 on violations) and grouped quality advisories |
| `rgraph rules` / `rgraph off` / `rgraph --version` | Print current rules read-only, turn research mode off, or print CLI version |

4. **Visualize on demand** — Invoke `research-where` for a ~750 px single-screen session dashboard, or `research-explain [method|status|topic|png|svg]` for a 4-act visual storyboard.

## Graph Data Model (`research-graph/v3`)

`research/graph.jsonl` starts with a schema header line followed by one compact UTF-8 JSON object per line:

```jsonl
{"schema":"research-graph/v3","project":"toy-weather"}
{"id":"data-q","kind":"Question","title":"Training data source","text":"Which observation source is accurate enough to train on?","status":"open","at":"2026-11-02","under":"root-q","positions":[{"at":"2026-11-20","text":"Ground stations beat satellite readings by 2 °C across seasons."}]}
```

- **`Question`** (`open` | `parked` | `settled` | `dropped`) — Tree backbone holding dated `positions`.
- **`Claim`** (`open` | `supported` | `weakened` | `refuted`) — Beliefs the project acts on, with `replaces` lineage.
- **`Work`** (`planned` | `running` | `done` | `parked` | `dropped`) — Runs/investigations with `need`, `expect`, dated `outcomes` (`bears`, `shows`), `uses`, `ref`, and `detail`.
- **`Decision`** (`made` | `pending` | `declined` | `reversed`) — Choices with `by`, `why`, and affected record links (`on`).

## Repository Layout

```text
.claude-plugin/marketplace.json   Marketplace catalog exposing ./plugin as "research"
plugin/                           Installable plugin (manifests, hooks, rules, 4 skills, bin/)
rgraph/                           Rust CLI source package (excluded from plugin installs)
scripts/                          Cross-platform release build & fingerprint scripts
tests/                            End-to-end CLI & hook test suite (synthetic fixtures)
.github/workflows/                CI test + hygiene lint and tag-driven GitHub Releases
```

## Documentation & Contributing

- Release notes: [`CHANGELOG.md`](CHANGELOG.md)
- Build, test, and architecture notes: [`AGENTS.md`](AGENTS.md)

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
