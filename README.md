<p align="center">
  <img src="assets/hero.png" alt="research-outliner — Keep the thought flow, not the transcript" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/CreamNuts/research-outliner/actions/workflows/ci.yml"><img src="https://github.com/CreamNuts/research-outliner/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="https://github.com/CreamNuts/research-outliner/releases"><img src="https://img.shields.io/github/v/release/CreamNuts/research-outliner" alt="Release" /></a>
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="License" /></a>
</p>

<p align="center">
  <a href="#why-research-outliner">Why</a> ·
  <a href="#visual-skills">Visual Skills</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#how-it-works">How It Works</a> ·
  <a href="#reference">CLI &amp; Schema</a>
</p>

---

## Why `research-outliner`?

In ordinary software engineering, **code and `git diff` are the source of truth**. When a thread ends, the code remains.

In **AI-assisted research**, the most valuable work never lives in code: *which question you were trying to answer, which hypothesis failed and why, what numbers moved your belief, and why you chose branch B over branch A.* Once you run multiple threads or switch models across days, that reasoning evaporates into thousand-line transcripts.

| When you run AI research without it | With `research-outliner` |
|---|---|
| After compaction or switching `Claude → Codex → Antigravity`, the agent retries an idea you already refuted yesterday. | **Shared reasoning memory** (`research/graph.jsonl`) survives compactions, restarts, and mid-thread agent switches in T3 Code. |
| Three parallel threads run experiments; you have to grep logs just to remember what each thread is trying to settle. | **`/research-where`** renders a **5-second single-screen compass** of milestones, active focus, grounded KPIs, and peer overlaps. |
| After 30 agent turns, you can't tell how the current method actually works or what is really blocking progress. | **`/research-explain`** builds a **4-act plain-language visual storyboard** grounded in graph state, code, and logs — zero equations. |
| Putting research rules in `AGENTS.md` bloats every casual coding or Q&A chat with unwanted instructions. | **Explicit opt-in research mode**: 0 bytes overhead on normal chats; lifecycle hooks activate only when you invoke `research-start`. |

---

## Visual Skills

Both visual skills read deterministic JSON from `rgraph where --json --compact` (hard `11 KB` budget) combined with your live conversation context. They render inline in **T3 Code**, export standalone `.svg`/`.png` files on request, or fall back cleanly to Markdown + Mermaid in terminals.

### 1. `research-where` — 5-Second Session Compass

Answers one question without scrolling: **"Where does this conversation sit in the whole project, and what gate is it trying to clear right now?"**

<p align="center">
  <img src="assets/where-preview.png" alt="research-where session compass preview" width="92%" />
</p>

### 2. `research-explain` — 4-Act Method & Bottleneck Storyboard

Answers the next question for you or a teammate: **"How does our method actually work, why did the baseline fail, and what is blocking us today?"**

<p align="center">
  <img src="assets/explain-preview.png" alt="research-explain 4-act visual storyboard preview" width="92%" />
</p>

---

## How It Works

Instead of a flat memory dump, `research/graph.jsonl` captures only the **causal structure of research** using **four record kinds**:

- **`Question`** — The tree backbone holding your current dated `position` (`open · parked · settled · dropped`).
- **`Claim`** — A belief the project acts on, with `replaces` lineage when understanding evolves (`open · supported · weakened · refuted`).
- **`Work`** — A concrete run or investigation with `need`, pre-registered `expect`, dated `outcomes` (`supports`/`weakens` claims + figures), and `ref` paths (`planned · running · done · parked · dropped`).
- **`Decision`** — A fork in the road recording `by`, `why`, and affected records `on` (`made · pending · declined · reversed`).

### Built for Real Multi-Agent Workflows

- **Cross-agent continuity in T3 Code** — One conversation key (`T3CODE_THREAD_ID`) spans `Claude Code`, `Codex`, and `Antigravity` inside a single thread.
- **Atomic CLI-only writes** — Every mutation runs through `rgraph` under an advisory file lock (`.graph/lock`), rejects corrupt/duplicate files before touching disk, supports safe in-place outcome edits (`outcome --amend --expect-hash`), and preserves unknown fields.
- **Smart lifecycle hooks (`≤ 9 KB`)** — Re-injects rules and active branch scope after compaction or takeover, alerts active sessions when peer sessions or `git pull` change in-scope / `uses` / `bears` records, and emits gentle write-gap reminders (`5 → +10 → +20` turns or `6 → 12 → 24` hours) when long sessions forget to record results.
- **Zero runtime dependencies** — Ships prebuilt static binaries for Apple silicon macOS (`darwin-arm64`) and x86_64 Linux (`linux-x86_64`, static musl). Works even in read-only `$HOME` sandboxes.

---

## Quick Start

This repository is a plugin marketplace named `rgraph` shipping one installable plugin, `research` (only [`plugin/`](plugin/) is copied on install).

### Claude Code

*(Install in Claude Code first if you also use Antigravity — `rgraph setup --apply` reuses the marketplace checkout.)*

```sh
claude plugin marketplace add https://github.com/CreamNuts/research-outliner.git
claude plugin install research@rgraph
```

Inside a running session: `/plugin marketplace add https://github.com/CreamNuts/research-outliner.git`, `/plugin install research@rgraph`, then `/reload-plugins`.

### Codex

```sh
codex plugin marketplace add https://github.com/CreamNuts/research-outliner.git
codex plugin add research@rgraph
```

Approve the plugin hooks in Codex's `/hooks` (Codex prompts again after updates).

### Antigravity & T3 Code Profiles

```sh
~/.claude/plugins/marketplaces/rgraph/plugin/bin/rgraph setup --apply
```

Symlinks `~/.gemini/config/plugins/research` (or `$GEMINI_HOME`) and installs sandbox-safe copies into each T3 Code Antigravity profile.

### Invoking Skills

| Harness | Start Mode | Session Compass | Method Explainer | Import / Catch-Up |
|---|---|---|---|---|
| **Claude Code** | `/research:research-start [q]` | `/research:research-where` | `/research:research-explain [topic]` | `/research:research-import` |
| **Codex** | `$research:research-start [q]` | `$research:research-where` | `$research:research-explain [topic]` | `$research:research-import` |
| **Antigravity** | `/research-start [q]` | `/research-where` | `/research-explain [topic]` | `/research-import` |

> T3 Code's skill picker inserts `$research-*` triggers for Antigravity; the plugin's bundled `rules/AGENTS.md` maps them automatically.

**Typical 3-step loop:**
1. Run **`research-import`** on an existing project (or `rgraph init` on a new one) to create `research/graph.jsonl`.
2. Run **`research-start [question-id]`** in any conversation you want tracked — the agent records work, outcomes, claims, decisions, and positions automatically via `rgraph`.
3. Run **`research-where`** or **`research-explain`** whenever you want a 5-second visual check-in, and ask the agent to run `rgraph off` when done.

---

## Reference

<details>
<summary><strong>CLI Reference (<code>rgraph</code>)</strong></summary>

| Command | Purpose |
|---|---|
| `rgraph init <root-id> --title "…" --text "…" --project <name>` | Create a new `research/graph.jsonl` with its root Question |
| `rgraph on [question]` / `rgraph off` / `rgraph rules` | Toggle research mode for this conversation, or print rules read-only |
| `rgraph outline` / `scope <q> [--full]` / `show <id>… [--full]` | Budgeted tree map, branch scope, and record details (`#N [hash]` on outcomes) |
| `rgraph where [--json [--compact]]` | Deterministic session compass (focus branch, milestones, KPIs, peer overlap, wrap checks) |
| `rgraph add <question\|claim\|work\|decision> <id> --title "…" --text "…" --under <q>` | Add a validated record |
| `rgraph outcome <work> "…" [--supports C] [--weakens C] [--done]` | Append a dated outcome (`--amend <N> [--expect-hash <H>]` edits safely in place) |
| `rgraph position <question> "…"` | Append the current dated stance on a question |
| `rgraph set <id> [--status S] [--title "…"] [--append-detail "…"]` | Update fields or append notes non-destructively |
| `rgraph check [--all] [--ids a,b]` | Validate hard schema rules (exit 1) and grouped quality advisories |
| `rgraph survey [dir]` / `splice --graph <draft> <frag>…` | Survey sources for import and merge JSONL branch fragments |
| `rgraph setup [--apply]` / `rgraph --version` | Inspect/install harness setup or print CLI version |

</details>

<details>
<summary><strong>Graph Schema (<code>research-graph/v3</code> JSONL)</strong></summary>

Line 1 holds the schema header; each subsequent line is one compact UTF-8 JSON object for clean `git diff`:

```jsonl
{"schema":"research-graph/v3","project":"toy-weather"}
{"id":"root-q","kind":"Question","title":"Next-day temperature forecast","text":"Can we forecast next-day temperature within 1 °C?","status":"open","at":"2026-11-01"}
{"id":"data-q","kind":"Question","title":"Observation data source","text":"Which observation source is accurate enough to train on?","status":"open","at":"2026-11-02","under":"root-q","positions":[{"at":"2026-11-20","text":"Ground stations beat satellite readings by 2 °C across seasons."}]}
{"id":"compare-sources","kind":"Work","title":"Compare observation sources","text":"Compare station and satellite temperatures against 2025 observations.","status":"done","at":"2026-11-12","under":"data-q","need":"Pick the training source.","expect":"Stations within 1.5 °C.","outcomes":[{"at":"2026-11-15","text":"Stations missed by 1.1 °C vs satellite 3.1 °C; winter gap doubled.","bears":[{"dir":"supports","claim":"stations-beat-satellite"}]}],"ref":["logs/compare.md"]}
```

</details>

<details>
<summary><strong>Updating &amp; Repository Layout</strong></summary>

Update installed harnesses after new releases:

```sh
claude plugin marketplace update rgraph
claude plugin update research@rgraph
codex plugin marketplace upgrade rgraph && codex plugin add research@rgraph
~/.claude/plugins/marketplaces/rgraph/plugin/bin/rgraph setup --apply
```

Repository layout:

```text
.claude-plugin/marketplace.json   Marketplace catalog exposing ./plugin as "research"
plugin/                           Installable plugin (manifests, hooks, rules, 4 skills, bin/)
rgraph/                           Rust CLI source package (excluded from plugin installs)
assets/                           README visual previews (excluded from plugin installs)
scripts/                          Cross-platform release build & fingerprint scripts
tests/                            End-to-end CLI & hook test suite (synthetic fixtures)
.github/workflows/                CI test + hygiene lint and tag-driven GitHub Releases
```

See [`CHANGELOG.md`](CHANGELOG.md) for release notes and [`AGENTS.md`](AGENTS.md) for build/test development notes.

</details>

---

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
