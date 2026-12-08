<h1 align="center">research-outliner</h1>

<p align="center">
  Git for AI research reasoning — across <strong>Claude Code</strong>, <strong>Codex</strong>, and <strong>Antigravity</strong>.
</p>

<p align="center">
  <a href="#how-it-works">How it works</a> ·
  <a href="#install">Install</a> ·
  <a href="#design-choices">Design choices</a> ·
  <a href="#docs">Docs</a> ·
  <a href="#reference">CLI &amp; Schema</a>
</p>

<p align="center">
  <img src="assets/thesis.png" alt="Code has git. Research only has chat logs." width="100%" />
</p>

In coding, the repo and `git diff` hold the current state. In AI-assisted research, the real state — which questions are open, which hypotheses were refuted and why, what numbers moved your belief, and which direction you chose — lives only in chat logs. Once a session compacts, runs in parallel, or switches agents, that state disappears.

`research-outliner` keeps research reasoning in one git-friendly file (`research/graph.jsonl`), maintained atomically by a zero-dependency Rust CLI (`rgraph`) and opt-in lifecycle hooks.

## What you get

- **Four record types, zero process noise.** `Question` (with auto-stale `position`), `Claim` (`supported · weakened · refuted` + `replaces` lineage), `Work` (pre-registered `expect` + dated `outcomes`), and `Decision` (`by` + `why`). Raw logs and flags stay in `ref` files.
- **Zero overhead on normal chats.** Research mode is opt-in per session (`research-start`). Ordinary coding chats see 0 bytes of hook output.
- **Continuity across compactions and agents.** Hooks re-inject rules and active focus after compaction (`≤ 9 KB`), alert active sessions when peers or `git pull` change linked branches, and nudge long silent sessions (`5 → 10 → 20` turns). In multi-agent hosts like T3 Code, switching `Claude ↔ Codex ↔ Antigravity` stays one continuous session.
- **5-second visual check-ins.** Run `research-where` for a single-screen session compass (milestones, active focus, grounded KPIs, next gate), or `research-explain` for a 4-act plain-language method & bottleneck storyboard.
- **No server, no database, no runtime deps.** Prebuilt static Rust binaries for Apple silicon macOS (`darwin-arm64`) and Linux (`linux-x86_64` musl). Works in read-only `$HOME` sandboxes.

<details>
<summary><strong>Preview: <code>/research-where</code> and <code>/research-explain</code> outputs</strong> (synthetic 8B → 70B router example)</summary>
<br/>
<p align="center"><img src="assets/example-where.png" alt="/research-where output example" width="100%" /></p>
<p align="center"><img src="assets/example-explain.png" alt="/research-explain output example" width="100%" /></p>
</details>

## How it works

1. **Initialize or import:** Run `research-import` on an existing project (or `rgraph init` on a new one) to create `research/graph.jsonl`.
2. **Turn on research mode:** Invoke `research-start [question]` in a session you want tracked. The agent records runs, outcomes, claims, decisions, and positions via `rgraph` CLI — never hand-editing JSONL.
3. **Stay in sync:** Each session logs only to its own `.graph/sessions/<id>.jsonl`; writes to `graph.jsonl` acquire a file lock, check for corrupt/duplicate lines, and replace the file atomically.
4. **Check in anytime:** Invoke `research-where` or `research-explain` for an instant visual view, or ask the agent to run `rgraph off`.

## Install

**Claude Code** *(install here first if you also use Antigravity)*:

```sh
claude plugin marketplace add https://github.com/CreamNuts/research-outliner.git
claude plugin install research@rgraph
```

**Codex** *(approve hooks in `/hooks` after install or update)*:

```sh
codex plugin marketplace add https://github.com/CreamNuts/research-outliner.git
codex plugin add research@rgraph
```

**Antigravity** *(links `~/.gemini` and installs sandbox-safe copies for each profile, including T3 Code)*:

```sh
~/.claude/plugins/marketplaces/rgraph/plugin/bin/rgraph setup --apply
```

| Agent | Start | Compass | Explainer | Import / Tidy |
|---|---|---|---|---|
| **Claude Code** | `/research:research-start [q]` | `/research:research-where` | `/research:research-explain [topic]` | `/research:research-import` |
| **Codex** | `$research:research-start [q]` | `$research:research-where` | `$research:research-explain [topic]` | `$research:research-import` |
| **Antigravity** | `/research-start [q]` | `/research-where` | `/research-explain [topic]` | `/research-import` |

## Design choices

- **Graph over flat memory.** Flat `MEMORY.md` files mix debug traces with conclusions until nobody trusts them. Restricting `graph.jsonl` to four typed records keeps diffs small and lets tools detect stale positions, refuted claims, and open gates mechanically.
- **CLI-only writes with safe edits.** Letting agents edit JSONL directly invites silent corruption and lost lines. `rgraph` validates every mutation under a file lock, refuses writes on broken files, and supports in-place `outcome --amend --expect-hash` while archiving replaced text into `detail`.
- **Hard byte budgets everywhere.** Compaction/takeover hooks cap at `9 KB` and `where --json --compact` caps at `11 KB`, so large multi-month research graphs never blow up context windows or shell outputs.

## Docs

- **[Architecture & Lifecycle Mechanics](docs/architecture.md)** — storage layout, `flock` + atomic write path, 3-hook state machine, peer/external drift detection, write-gap pulse, focus rollup filtering, and byte budgets.
- **[Graph Model & Epistemic Principles](docs/graph-model.md)** — why a 4-record belief graph beats flat memory or experiment logs, `research-graph/v3` invariants, two-tier `check`, writing discipline, and grounded visual skills.
- **[Cross-Agent & Sandbox Architecture](docs/multi-agent.md)** — Claude Code / Codex / Antigravity abstraction, shared thread keys & seamless handoff, Antigravity `PreInvocation` autonomous wakeup & 8h refresh, read-only `$HOME` fallback, and sandbox-safe `setup --apply`.

## Reference

<details>
<summary><strong>CLI Reference (<code>rgraph</code>)</strong></summary>

| Command | Purpose |
|---|---|
| `rgraph init <root-id> --title "…" --text "…" --project <name>` | Initialize `research/graph.jsonl` |
| `rgraph on [q]` / `rgraph off` / `rgraph rules` | Toggle research mode or print rules read-only |
| `rgraph outline` / `scope <q>` / `show <id>…` / `brief [q]` | Tree map, branch scope, record details (`#N [hash]`), and read-only digest |
| `rgraph where [--json [--compact]]` | Session compass JSON (hard `11 KB` compact / `20 KB` full) |
| `rgraph add <question\|claim\|work\|decision> <id> …` | Add a validated record |
| `rgraph outcome <work> "…" [--amend N --expect-hash H]` | Append or safely amend a dated outcome |
| `rgraph position <question> "…"` | Update current stance on a question |
| `rgraph set <id> [--status S] [--append-detail "…"]` | Update fields or append notes non-destructively |
| `rgraph check [--all] [--ids a,b]` | Validate schema (exit 1) and grouped advisories |
| `rgraph survey` / `splice` / `setup [--apply]` / `--version` | Import helpers, agent setup, CLI version |

</details>

<details>
<summary><strong>Graph Schema (<code>research-graph/v3</code> JSONL)</strong></summary>

```jsonl
{"schema":"research-graph/v3","project":"toy-weather"}
{"id":"root-q","kind":"Question","title":"Next-day temperature forecast","text":"Can we forecast next-day temperature within 1 °C?","status":"open","at":"2026-11-01"}
{"id":"data-q","kind":"Question","title":"Observation data source","text":"Which observation source is accurate enough to train on?","status":"open","at":"2026-11-02","under":"root-q","positions":[{"at":"2026-11-20","text":"Ground stations beat satellite readings by 2 °C across seasons."}]}
{"id":"compare-sources","kind":"Work","title":"Compare observation sources","text":"Compare station and satellite temperatures against 2025 observations.","status":"done","at":"2026-11-12","under":"data-q","need":"Pick the training source.","expect":"Stations within 1.5 °C.","outcomes":[{"at":"2026-11-15","text":"Stations missed by 1.1 °C vs satellite 3.1 °C; winter gap doubled.","bears":[{"dir":"supports","claim":"stations-beat-satellite"}]}],"ref":["logs/compare.md"]}
```

</details>

<details>
<summary><strong>Updating &amp; Repository Layout</strong></summary>

```sh
claude plugin marketplace update rgraph
claude plugin update research@rgraph
codex plugin marketplace upgrade rgraph && codex plugin add research@rgraph
~/.claude/plugins/marketplaces/rgraph/plugin/bin/rgraph setup --apply
```

```text
.claude-plugin/marketplace.json   Marketplace catalog exposing ./plugin as "research"
plugin/                           Installable plugin (manifests, hooks, rules, 4 skills, bin/)
rgraph/                           Rust CLI source package (excluded from plugin installs)
assets/                           README visuals (excluded from plugin installs)
docs/                             Architecture, graph model, and cross-agent design docs
scripts/                          Cross-platform release build & fingerprint scripts
tests/                            End-to-end CLI & hook test suite (synthetic fixtures)
.github/workflows/                CI test + hygiene lint and tag-driven GitHub Releases
```

See [`CHANGELOG.md`](CHANGELOG.md) and [`AGENTS.md`](AGENTS.md).

</details>

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
