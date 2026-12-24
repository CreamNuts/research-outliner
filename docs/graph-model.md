# Graph Model & Epistemic Principles

In software engineering, the repository and `git diff` represent the current state of the system. In empirical research, code is only half the state — the other half is **epistemic state**: which questions are open, which hypotheses were refuted and why, which runs produced the numbers that moved your belief, and which direction was chosen at each gate.

`research-outliner` models that state as a compact, git-tracked directed graph in a single JSONL file (`research/graph.jsonl`, schema `research-graph/v3`).

## 1. Why a Typed Graph Instead of Flat Notes or Experiment Logs?

| Approach | What it captures well | Where it breaks down over weeks of AI research |
|---|---|---|
| **Git history** | Exact code and config state | Cannot answer *"why did we abandon approach B?"* or *"is our current belief still up to date?"* |
| **Experiment trackers** (W&B, MLflow, CSV logs) | Metrics, hyperparameters, curves | Stores thousands of runs without distinguishing a refuted hypothesis from an exploratory sweep or a Go/No-Go decision |
| **Flat `MEMORY.md` / notes** | Quick human-readable prose | Mixes debugging traces with conclusions; grows monotonically; concurrent sessions overwrite each other; nothing detects stale beliefs mechanically |
| **`research/graph.jsonl` (v3)** | Typed questions, claims, work, and decisions with explicit links | Minimal schema (4 kinds) keeps diffs tiny, enforces referential integrity, detects stale positions mechanically, and leaves raw traces in `ref` files |

## 2. The Four Record Types (`research-graph/v3`)

Line 1 of `graph.jsonl` is the metadata header (`{"schema":"research-graph/v3","project":"<name>"}`). Every subsequent non-blank line is one JSON object of four kinds:

```mermaid
flowchart TD
    Q1["Question (root) — open · positions"] --> Q2["Question (branch) — under: root · positions"]
    Q2 --> C1["Claim (v1) — refuted"]
    Q2 --> C2["Claim (v2) — supported · replaces: C1"]
    Q2 --> W["Work — need · expect · outcomes · ref"]
    Q2 --> D["Decision — by · why · on"]
    W -- "outcome.bears (supports / weakens)" --> C2
    W -. "uses (what led to it)" .-> C1
    D -. "on (targets record)" .-> W
```

### `Question` — The organizing tree & current stance

- **Statuses:** `open` *(live)*, `parked`, `settled`, `dropped`.
- **Tree structure:** Every non-root record has `under` pointing to a `Question` ID. Sub-questions nest under parent questions to form the project's question map (`rgraph outline`).
- **Dated `positions[]` & low-cost `--hold`:** Append-only list of `{"at": "YYYY-MM-DD", "ts": "<iso>", "text": "...", "reviewed_at": "...", "reviewed_ts": "...", "covers": ["w1#o1@hash8"]}` entries recording your current stance. Running `rgraph position <q> --hold [--covers w#oN]` confirms that existing prose still holds after reviewing new outcomes without duplicating position text; partial `--covers` marks only the cited outcomes reviewed while leaving uncovered outcomes pending. `rgraph position <q> --amend <N|latest> "…"` rewrites only the wording of position `#N` (numbers and `[hash8]` = `sha1("at|text")[..8]` are shown by `rgraph show <q> --full`; `latest` needs `--expect-hash` when there are several positions): `at`, `ts`, `reviewed_*` and `covers` stay as they were, the old wording is archived in `detail` unless `--no-keep-detail`, and an amendment never counts as a review. Since v0.0.7 writers store `covers` compactly: the latest position keeps its full snapshot, and every earlier one keeps only the entries it newly reviewed (an outcome first seen, or seen again with a different hash). Readers use only the latest position's `covers`, so v0.0.6 and v0.0.7 compute the same unreviewed set, and full-snapshot graphs written by v0.0.6 stay valid.
- **Mechanical staleness (`effective_stale` & `unreviewed_direct_outcomes`):** Direct Work outcomes newer than `position.at` (and not hash-covered in `covers`) mark the parent `Question` stale immediately (`StaleReason::Direct`, never folded onto a child's date). An outcome that was reviewed and then reworded with `--amend` needs review again (`StaleReason::Amended`), and `check` names `--hold` for it. In contrast, indirect ancestor `Question`s get a 7-day grace window (`StaleReason::Ancestor`). Intra-day `ts` and `covers` hashes let `rgraph brief <q>` surface unreviewed same-day or amended outcomes without forcing noisy daily rewrites.

### `Claim` — Falsifiable beliefs with lineage

- **Statuses:** `open`, `supported`, `weakened` *(live)*, `refuted`.
- **Evidence links (`bears`):** Claims are supported or weakened by `Work` outcomes via `bears: [{"dir": "supports" | "weakens", "claim": "<claim-id>"}]`. `rgraph add claim` and `rgraph set <claim>` also accept `--supported-by <work[#oN]>` / `--weakened-by <work[#oN]>` to attach `bears` atomically. Only `rgraph add claim` infers `supported`/`weakened` when `--status` is omitted on single-direction evidence; linking evidence to an existing Claim (`set --supported-by`, `outcome --supports`) never changes its status, and `rgraph check` names the `rgraph set <id> --status …` command to run.
- **Non-destructive evolution (`replaces`):** When a belief's wording or scope shifts, add a new `Claim` with `replaces: [{"id": "<old-id>", "why": "..."}]` instead of rewriting history. `rgraph` indexes `replaced_by` so superseded claims stay traceable without cluttering live counts or triggering false `check` warnings.

### `Work` — Pre-registered experiments & execution units

- **Statuses:** `planned`, `running`, `done` *(live)*, `parked`, `dropped`.
- **Pre-registration fields:** `need` (why this run is needed now) and `expect` (pass/reject threshold registered *before* observing the result — once outcomes exist, `rgraph set --expect` and `rgraph apply` refuse overwriting `expect` to preserve pre-registration integrity).
- **Dated `outcomes[]`:** Each outcome holds an automatic stable `id` (`o1`, `o2`, …), `at`, intra-day `ts`, `text` (plain-language finding + 1–3 key numbers), optional `bears[]` (links to Claims), and optional `shows[]` (`{"dir": "supports|weakens|context", "path": "...", "caption": "..."}` pointing to plots or visual artifacts).
- **Path contract (`shows[].path` and `ref[]`):** Relative paths are relative to the **project root** — the graph folder's parent (`<root>` = `<graph_dir>/..`, e.g. `research/figs/err.png`, `runs/a/metrics.json`). Readers resolve a relative path by trying `<root>/<path>` first and falling back to `<graph_dir>/<path>` (the legacy reading); absolute paths, `~` paths and URLs are used as written. Writers (`outcome`, `outcome --amend`, `apply` `outcome`/`outcome_amend`) rewrite a legacy graph-folder-relative `shows` path to its root-relative form only when the file exists under the graph folder, not already at `<root>/<path>`, and the rewritten path stays inside the root and exists there; otherwise the path is kept as written. Layouts that nest graphs elsewhere are outside this contract.
- **References & cross-branch links:** `ref[]` holds paths to raw logs, scripts, or reports (`rgraph set <id> --ref P` appends; `--rm-ref P` removes one exact entry, and runs before `--ref`, so `--rm-ref "a,b" --ref "a,b"` splits a comma-joined entry); `uses[]` names what the Work builds on: the earlier Work, Claim or Decision that led to it, in this branch or another. Followed backwards it gives the line of experiments that `rgraph scope` shows, and `hooks::changes` alerts active sessions if an upstream record they depend on changes. `rgraph set <id> --rm-uses <id>` takes a wrong link back.

### `Decision` — Direction changes & user gates

- **Statuses:** `made`, `pending` *(live)*, `declined`, `reversed`.
- **Accountability:** `by` names who made the call (e.g. `user`), `why` records the rationale (required whenever `status == "made"`), and `on[]` links to the affected records — including scope/plan pivots.
- **`pending` decisions** surface prominently in `rgraph outline`, `rgraph where`, and the `/research-where` compass so open human approvals never get buried in scrollback.

### Shared fields & forward compatibility

Every record carries `kind`, `id` (lowercase kebab-case), `title` (optional short natural-language headline), `text`, `status`, `at` (`YYYY-MM-DD`), optional `ts` (RFC 3339 timestamp), optional `in` (8-hex conversation tag set automatically by `rgraph`), optional `detail` (extended notes/archived amendments), and optional `was` (aliases from renamed IDs). All v0.0.6 provenance fields (`id`, `ts`, `reviewed_at`, `reviewed_ts`, `covers`) are additive and optional on `research-graph/v3`. Any unknown top-level JSON keys are preserved in `Record.extra` across read-modify-write cycles so future schema additions never lose data.

## 3. Two-Tier Validation (`rgraph check`)

`rgraph check` separates **structural invariants** (which break machine reasoning and block writes) from **editorial advisories** (which preserve readability without halting work).

| Tier | Exit Code | Enforced on Write? | What it checks |
|---|---|---|---|
| **Hard violations** | `1` | Yes (blocks commit) | Unparseable JSONL lines or malformed nested fields, duplicate IDs or colliding `was` aliases, invalid kebab-case ID / outcome ID or `YYYY-MM-DD` date, unknown `kind`/`status`, missing `text`/`at`/`under`, dangling `under`/`replaces`/`uses`/`on`/`bears` targets, non-`Question` `under`, multi-hop `Question` `under` cycles (across `was` aliases), non-`Claim` `bears`, cross-kind `replaces`, self-references, `done` Work with 0 outcomes, `made` Decision with empty `why` |
| **Soft advisories** (`권고:`) | `0` | Reported non-blocking | `title > 40 chars`, `text` / latest `position` / latest `outcome > 160 chars`, `open` Question with descendant Work but missing or stale `position` (direct or reworded after review immediate, ancestor 7-day grace), non-replaced `Claim` whose `supported`/`weakened`/`refuted` status lacks matching `bears` or `open` Claim that already has linked `bears`, comma-joined `ref` paths, `Work` stuck `running` for `> 14 days`, `Work` with `> 5 outcomes` (suggests promoting to a sub-`Question`) |

By default, `rgraph check` groups repetitive advisory categories (such as length or `bears` advisories) so high-priority stale-position warnings aren't buried; `rgraph check --all` expands every item.

## 4. Writing & Granularity Principles

A research graph fails if it turns into a verbose log dump. The agent rules (`rgraph/rules.md`) enforce five concrete writing moments and a tight prose contract:

1. **Five recording moments only:** (a) starting a Work (with `need`, `expect` and the `uses` that led to it), (b) observing an outcome, (c) updating a Claim, (d) recording or queuing a Decision, and (e) wrapping up by updating `position` on moved Questions. Setup steps, code reading, debugging loops, and routine tool chatter are explicitly excluded.
2. **Gate-based Work granularity:** Split `Work` records at Go/No-Go decision boundaries rather than dumping a month of unrelated runs into one Work (`> 5` outcomes triggers a promotion advisory).
3. **Headline + first-sentence conclusions:** Every record gets a short natural-language `title` (2–6 words, `≤ 30` chars recommended) so `outline` and `where` scan cleanly without raw kebab-case IDs. `text`, `position`, and `outcome` lead with the core conclusion and 1–3 representative numbers (`≤ 90` chars recommended, `≤ 160` max); CLI flags, hypothesis codes, and full metric tables belong in `detail` or `ref` files.
4. **Main-conversation writer rule:** Subagents and remote batch jobs return a one-line result with key numbers and artifact paths; only the primary conversation writes to `graph.jsonl`.
5. **Source-grounded imports (`research-import`):** When bootstrapping a graph for an existing project, `research-import` fans out branch fragments into `.graph/import/<qid>.jsonl`, assembles them via `rgraph splice`, promotes drafts atomically inside `.graph/lock` via `rgraph switch --expect-hash`, requires every number/outcome to trace back to a `ref` file, and omits `in` tags on imported records. On a live graph with other active sessions, catch-up edits use direct atomic CLI commands (`add`, `outcome --amend`, `set`, `position`, `apply`) instead of draft swaps so concurrent sessions never lose updates.

## 5. Decision-Oriented Reading & Grounded Visual Layer

Before launching the next experiment, agents and reviewers can query the graph directly without raw JSONL parsing:

- **`rgraph scope <question>`** (also `rgraph brief <question>`)**:** one branch, for thinking inside it. It shows the current position and the outcomes it has not taken in yet, the line of experiments that led to the newest Work, the other tried Works with what each came from, earlier positions, refuted and live Claims with their newest evidence, and records of other branches only where a link reaches them. Ancestors are named without their positions, because those carry the results of sibling branches.
- **`rgraph brief`:** the whole project, for questions about the project as a whole: the question map with positions, the most active branch, pending decisions, running and planned Works, recent outcomes, refuted approaches and key files, within `9 KB`.
- **`rgraph find`:** Deterministic multi-token search and filter (`--kind`, `--status`, `--under`, `--ref`, `--since`/`--until`, `--json`) across records, positions, outcomes, and refs. Pages with `--limit 1~200` and `--offset N`; `--json` reports `total`, `offset`, `limit`, `shown`, `omitted`, `next_offset` and `graph_hash` (the first 12 hex of the SHA-1 of the graph bytes it read).
- **`rgraph where` (including sessionless `frontier`):** Works even when research mode is off, surfacing active open leaf branches in `frontier` while preserving `focus: []` for conversation ownership.

Both visual skills start from the deterministic JSON snapshot produced by `rgraph where --json --compact` (capped at `9 KB`) and layer live conversation context on top with strict grounding rules:

- **`research-where` (Session Compass):** Answers *"Where does this session sit in the project right now, and what gate is next?"* in a single ~750px screen without scrolling (Hero + Milestone Stepper → Focus & Sibling Branch Map → Grounded KPI Strip → Next Gate / Open Loops). Every KPI value must be copied verbatim from a recorded `outcome` or `key_claims` count — never from a `planned` target, truncated string, or unrecorded chat — and live unrecorded work is explicitly badged.
- **`research-explain` (4-Act Method & Bottleneck Storyboard):** Answers *"How does our method actually work, and what is currently blocking it?"* for an adjacent-field peer. Bans LaTeX equations, Greek hyperparameters, internal symbols, and naked metaphors without concrete physical operations; translates mechanisms into concrete action language (`what`, `when`, `who sets it`) across four fixed acts (1. Existing pipeline I/O → 2. Why naive baselines fail → 3. Core mechanism rules with a single running 2D example → 4. Method verdict vs. current bottleneck `Current → Verified/Fix`).

---

See also: [Architecture & Lifecycle Mechanics](architecture.md) · [Cross-Agent & Sandbox Architecture](multi-agent.md)
