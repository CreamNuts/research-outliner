<h1 align="center">research-outliner</h1>

<p align="center">
  Research memory for <strong>Claude Code</strong>, <strong>Codex</strong>, and <strong>Antigravity</strong>.
</p>

<p align="center">
  <a href="#how-it-works">How it works</a> ·
  <a href="#install">Install</a> ·
  <a href="#git-worktrees">Git worktrees</a> ·
  <a href="#docs">Docs</a> ·
  <a href="#reference">CLI &amp; Schema</a>
</p>

<p align="center">
  <img src="assets/thesis.png" alt="Code has git. Research only has chat logs." width="100%" />
</p>

Start research mode once in a conversation, then talk to the agent as usual. The agent keeps
track of the question you are answering, what you tried, what changed your mind, and which
decisions you made. After context compaction or a handoff, it can use those records to pick
up the same line of work.

**[What changed in 0.1.3](CHANGELOG.md#013---2027-01-02)** · Existing `research-graph/v3`
files work without migration. Shared memory across Git worktrees is opt-in.

## How it works

1. **Start with a question.** After [installation](#install), use your agent's **Start** command
   with a question such as “Which data source should we use for the forecast?” For a project
   with existing reports and logs, use **Import** first to build the initial graph from evidence.
2. **Work in ordinary language.** Say “Compare the two sources on winter data” or “Keep the
   current source until the gap is below one degree.” The agent records the test, the result
   and your decision. It checks whether new evidence changes the current answer.
3. **Continue after a break.** In the same conversation, say “Continue.” With hooks enabled,
   the agent recovers the active question and its evidence. A new conversation needs its own
   **Start** command, even when it uses the same project.
4. **Check in when useful.** Use **Compass** (`research-where`) to see the current direction,
   pending decisions and next test. Use **Explainer** (`research-explain`) for questions like
   “Why did we rule out the other source?” Ask the agent to run `rgraph off` to stop tracking.

The project graph stores conclusions and references to evidence. Keep the referenced logs,
figures and datasets available separately. A graph can recover a recorded decision after a
cache reset. It cannot reconstruct an observation the agent never recorded.

<details>
<summary><strong>Preview: <code>/research-where</code> and <code>/research-explain</code> outputs</strong> (synthetic 8B → 70B router example)</summary>
<br/>
<p align="center"><img src="assets/example-where.png" alt="/research-where output example" width="100%" /></p>
<p align="center"><img src="assets/example-explain.png" alt="/research-explain output example" width="100%" /></p>
</details>

## Install

The plugin includes binaries for Apple silicon macOS and x86-64 Linux. No Rust, Python or
Node installation is needed to run it. Choose your agent below. Use Git for worktree sharing
and code provenance.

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

### Commands by agent

Replace `[q]` and `[topic]` with optional text. Only **Start** enables research mode.

| Agent | Start | Compass | Explainer | Import / Tidy |
|---|---|---|---|---|
| **Claude Code** | `/research:research-start [q]` | `/research:research-where` | `/research:research-explain [topic]` | `/research:research-import` |
| **Codex** | `$research:research-start [q]` | `$research:research-where` | `$research:research-explain [topic]` | `$research:research-import` |
| **Antigravity** | `/research-start [q]` | `/research-where` | `/research-explain [topic]` | `/research-import` |

## Git worktrees

By default each checkout keeps its own `research/graph.jsonl`. Adding a worktree does not move
any records. With sharing enabled, linked checkouts use one live graph and session history in
Git’s local common directory. The tracked file in each checkout becomes a snapshot. Writing
a result in one checkout leaves other checkouts’ tracked files alone.

| When | What the agent does |
|---|---|
| Enabling sharing | With authorization, pause writers, use the same build across checkouts and run `rgraph workspace share` once from the checkout containing the original `research/graph.jsonl`. Resolve any divergent histories before retrying. |
| Moving between worktrees | Check `rgraph workspace status`. Compare the recorded outcome’s code revision with the current checkout before reusing evidence. |
| Updating a snapshot | Run `rgraph workspace export` in the target checkout. It refuses to overwrite an unexpected change. |
| Receiving a snapshot | Run `rgraph workspace import` to merge independent additions and append-only histories on untouched records. Conflicts preserve both copies for review. |
| Removing a worktree | Inspect pending requests there. An agent with write access runs `rgraph workspace flush` in that checkout and verifies both the affected records and a zero pending count. |

**Deleting a checkout with pending writes loses those requests.** Check the count in the
checkout being removed. If status fails or the count is unknown, keep that checkout. Independent clones do not
share a live store. Export a snapshot for Git exchange and back up the common directory before
deleting a repository. The workspace commands never commit or push.

## Recovery and maintenance

The agent handles these checks. The commands below are also useful for troubleshooting.

- **After a context reset**, the agent checks the active question, your decisions, contrary
  evidence, unreviewed results and the next test. If an active conversation receives no hook
  context, it can run `rgraph rules` and `rgraph where --json --compact`, then `rgraph scope <q>`
  or `rgraph show <id>`. Missing prompt observations alone do not prove hooks are disabled.
- **When reviewing results**, the agent uses the versioned `--covers` references in the review
  hint. Omitting this option acknowledges every direct result available when the command runs.
- **When clearing a backlog**, the agent reads `graph_hash` from `rgraph find --json --limit 1`,
  sets `expect_hash` in the batch, and runs `rgraph apply --maintenance --dry-run <file>` before
  `rgraph apply --maintenance <file>`. Maintenance keeps the conversation focused on its current question.

## Docs

- [Graph model](docs/graph-model.md) covers questions, claims, work, decisions and evidence.
- [Architecture](docs/architecture.md) describes atomic writes, recovery hooks, context limits and MCP.
- [Agent integration](docs/multi-agent.md) explains conversation identity, handoffs and sandbox behavior.

## Reference

<details>
<summary><strong>CLI Reference (<code>rgraph</code>)</strong></summary>

| Command | Purpose |
|---|---|
| `rgraph workspace status` / `share` / `import` / `export` / `flush` | Manage [shared memory and snapshots](#git-worktrees) |
| `rgraph init <root-id> --title "…" --text "…" --project <name>` | Initialize `research/graph.jsonl` |
| `rgraph on [q]` / `rgraph off` / `rgraph rules` | Toggle research mode or print rules read-only |
| `rgraph outline` / `scope <q>` / `show <id>…` / `brief [q]` | Tree map, branch scope, record details (`#N [hash]`), and project briefing (`brief <q>` = `scope <q>`) |
| `rgraph find [query] [--kind K] [--status S] [--under Q] [--ref P] [--limit N] [--offset N]` | Deterministic search & filter across `graph.jsonl` (text or `--json` with `next_offset` paging and `graph_hash`) |
| `rgraph where [--json [--compact]]` | Session compass JSON (hard `9 KB` compact / `20 KB` full; includes `frontier` when sessionless) |
| `rgraph add <question\|claim\|work\|decision> <id> …` | Add a validated record (`--supported-by w[#oN]` for Claim evidence) |
| `rgraph outcome <work> "…" [--amend N\|oN --expect-hash H]` | Append (with stable outcome ID) or safely amend a dated outcome |
| `rgraph position <question> "…" [--covers work#o1@hash]` / `--hold` / `--amend N\|latest "…"` | Update stance, confirm existing stance covers new outcomes, or fix a position's wording in place (`#N [hash]` from `show --full`) |
| `rgraph set <id> [--status S] [--append-detail "…"] [--rm-ref P]` | Overwrite text fields, append to list fields, remove one exact `ref` (blocks post-outcome `expect` mutation; never changes status by itself) |
| `rgraph apply [--schema] [--maintenance] [--dry-run] [file]` | Atomic multi-op batch transaction (single lock, `request_id` idempotency, `expect_hash` guard) |
| `rgraph check [--all] [--ids a,b]` | Validate records and show grouped advisories, with those on records written since the latest prompt last. Missing requested IDs fail the check. |
| `rgraph survey` / `splice` / `switch` / `setup [--apply]` / `mcp` | Import helpers (lock-verified draft switch), agent setup, optional stdio MCP server |

For a made decision, supply one reason with `--why` (`--because`, `--reason` and
`--rationale` are CLI aliases on Decision adds and edits). JSON uses `why`.
Chain verification with `&&` so a failed write stops the command.

```sh
rgraph add decision keep-rule --under root-q --title "Comparison rule" --text "Keep the rule" --why "Conditions match" && rgraph check --ids keep-rule
```

A successful graph write prints `[saved]` with the affected ID and a count of any additional
records. A dry run, a duplicate request or a queued write produces no new save receipt.
A check validates the current records. For edits, inspect the changed fields with `show`
if the write result is unclear.

</details>

<details>
<summary><strong>Graph Schema (<code>research-graph/v3</code> JSONL)</strong></summary>

```jsonl
{"schema":"research-graph/v3","project":"toy-weather"}
{"id":"root-q","kind":"Question","title":"Next-day temperature forecast","text":"Can we forecast next-day temperature within 1 °C?","status":"open","at":"2026-11-01","positions":[{"at":"2026-11-20","text":"The best source missed by 1.1 °C, just above the 1 °C target."}]}
{"id":"data-q","kind":"Question","title":"Observation data source","text":"Which observation source is accurate enough to train on?","status":"open","at":"2026-11-02","under":"root-q","positions":[{"at":"2026-11-20","text":"Stations had 2 °C lower error overall. The winter gap needs a separate check."}]}
{"id":"stations-beat-satellite","kind":"Claim","title":"Lower station error","text":"Stations had lower error than satellite readings in the comparison.","status":"supported","at":"2026-11-16","under":"data-q"}
{"id":"compare-sources","kind":"Work","title":"Compare observation sources","text":"Compare station and satellite temperatures against 2025 observations.","status":"done","at":"2026-11-12","under":"data-q","need":"Pick the training source.","expect":"Stations within 1.5 °C.","outcomes":[{"id":"o1","at":"2026-11-15","text":"Stations missed by 1.1 °C vs satellite 3.1 °C; the winter gap is unknown.","bears":[{"dir":"supports","claim":"stations-beat-satellite"}]}],"ref":["logs/compare.md"]}
{"id":"use-stations","kind":"Decision","title":"Use stations for now","text":"Use station data until the winter comparison is complete.","status":"made","at":"2026-11-20","under":"data-q","by":"user","why":"Station readings had lower overall error.","on":["compare-sources"]}
```

Resolve relative `ref` and outcome `shows` paths from the project checkout, even when the live graph is in Git’s common directory. See [docs/graph-model.md](docs/graph-model.md) for the full path contract.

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
