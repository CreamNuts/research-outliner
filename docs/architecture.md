# Architecture & Lifecycle Mechanics

`research-outliner` separates **durable research knowledge** (tracked in git) from **per-session coordination state** (gitignored beside the graph). A single zero-dependency Rust binary (`rgraph`) serves both interactive CLI calls and agent lifecycle hooks.

### Optional shared storage

For an activated repository the layout below lives under `<git-common-dir>/research-memory-v1/`.
The checkout retains the initial snapshot and its old state for recovery. The resolver follows
Git's local gitdir and commondir files and stops at repository boundaries. A registered graph is
independent of the number of remaining trees. Each checkout has a snapshot baseline, initially
the activation copy. The importer compares incoming records with the baseline and live graph.
Append-only histories on untouched records can advance. A conflicting edit or deletion stops import. Independent new rows must pass graph validation.
There is no automatic replay of a Git revert.

If a shared write is denied, compatible mutations are validated as apply requests and staged
under the checkout's ignored `research/.graph/pending/`. Flush checks affected rows, honors
explicit preconditions, and uses request IDs for replay. A conflict preserves the file.
A replayed write is marked `deferred`. It remains eligible for result review reminders
but cannot select a new question. An inaccessible pending directory makes `workspace status`
fail and the `where` queue count null. A shared registration error blocks automatic fallback
to a checkout snapshot and its old session log.

Delivery receipts may also be cached locally during read-only handoffs. They cannot enable
a new conversation. Remote clones and deleted, unacknowledged queues have no recovery guarantee.

## 1. Storage Layout & Separation of Concerns

```text
<project>/
└── research/
    ├── graph.jsonl                     # Git-tracked: schema research-graph/v3 (meta + records)
    └── .graph/                         # Auto-gitignored (*), never committed
        ├── .gitignore                  # Created automatically on first write ("*\n")
        ├── lock                        # Exclusive flock serializing graph.jsonl mutations
        ├── applied.jsonl               # Two-phase WAL idempotency log for `rgraph apply`
        ├── sessions/
        │   └── <encoded-key>.jsonl     # Append-only event log, one file per conversation
        ├── natives/
        │   └── <encoded-native>.key    # Project-local alias from native session → thread key
        └── import/                     # Temporary per-branch fragments during research-import

~/.research-graph/                      # Optional fast-lookup cache (skipped if $HOME is read-only)
├── threads/<encoded-thread-key>        # Two lines: <abs graph path>\n<conversation key>
└── sessions/<native-session-id>        # Two lines: <abs graph path>\n<conversation key>
```

Two architectural invariants govern this layout:

1. **Everything required for correctness lives inside the project.** Pointers under `~/.research-graph/` are checked against project discovery. If `$HOME` is read-only or isolated by a sandbox, pointer writes fail silently and `rgraph` falls back to discovering `graph.jsonl` and `.graph/sessions/` under the working directory (`sessions::beside_graphs_all`), ranking active `on` over `ended` sessions and refusing ambiguous ties across distinct graphs.
2. **Each conversation has a separate log.** In a Git checkout, a short events lock coordinates appends with shared-store activation. Every conversation appends only to its own `.graph/sessions/<key>.jsonl`. Only mutations to `graph.jsonl` itself acquire `.graph/lock` (resolving even dangling `.graph` symlinks before locking so shared lock folders never hit `EEXIST` or self-deadlock).

## 2. Atomic Write Path & Integrity Guarantees

Agents are instructed never to edit `graph.jsonl` directly. Every mutation (`init`, `add`, `outcome`, `position`, `set`, `apply`, `splice`, `switch`) flows through a guarded read-modify-write pipeline:

```mermaid
flowchart LR
    CLI["rgraph write command"] --> Lock["flock(.graph/lock)"]
    Lock --> Load["Load & parse graph.jsonl"]
    Load --> Clean{"ensure_clean()"}
    Clean -- "corrupt line or duplicate id" --> Abort1["Refuse write (exit 1)"]
    Clean -- "clean" --> Mutate["Apply mutation in memory"]
    Mutate --> Check{"check::check()"}
    Check -- "hard violation" --> Abort2["Refuse write (exit 1)"]
    Check -- "valid" --> Atomic["Write .graph.jsonl.tmp.PID + rename()"]
    Atomic --> Log["Append write event + file hash (non-fatal)"]
```

- **Fail-closed on pre-existing corruption (`ensure_clean`).** JSONL parsing splits strictly on physical LF/CRLF (preserving legal Unicode separators like `U+2028`/`U+2029`/`U+0085` inside strings) and records malformed nested fields (`positions`, `outcomes`, `bears`, `shows`, `replaces`, etc.) in `bad_lines`. If `graph.jsonl` contains any broken row or duplicate record ID, `rgraph` refuses to rewrite the file instead of silently dropping data.
- **Atomic replacement & `SIGXFSZ` safety.** Serialized UTF-8 JSONL is staged to a PID-scoped sibling temp file and swapped into place via `rename()`, so concurrent readers never observe a half-written file. `rgraph` ignores `SIGXFSZ` on Unix so `RLIMIT_FSIZE` limits surface cleanly as `EFBIG` and always run temp-file cleanup.
- **Transactional batch writes (`rgraph apply`).** Applies multi-op JSON batches (`add`, `outcome`, `outcome_amend`, `set`, `position`, `position_amend`) under a single `.graph/lock` with strict 12-hex `expect_hash` conflict checking, all-or-nothing rollback (0 bytes written on any validation error), and a pure read-only `--dry-run` that creates no `.graph/` files. When `request_id` is supplied, `.graph/applied.jsonl` uses a two-phase WAL (`pending` with `before_hash`/`hash` → `rename()` → `committed`, with `RLIMIT_FSIZE` pre-flight budget checks and compensating `aborted` rollback on `UF_APPEND` logs) to detect retries within the journal for a graph filename, including after a directory move. Changed graphs are checked against recorded effects when available. An uncertain retry must be verified before treating the result as current.
- **Lock-protected draft promotion (`rgraph switch`).** Replaces racy shell `mv` in `research-import` by acquiring both target and draft locks in deterministic canonical order, rejecting same-file/hard-link collisions on `--backup` or `draft`, validating `--expect-hash <12-hex|none>` and zero hard violations, writing any `--backup` atomically, and swapping `graph.jsonl` in place.
- **Non-fatal session logging & primary focus preservation.** After `graph.jsonl` is durably saved, `rgraph` appends a `write` event (carrying modified record IDs, optional `primary` target for multi-ID writes so cross-branch evidence linking never hijacks `focus[0]`, and the new 12-hex SHA-1 fingerprint) to `.graph/sessions/<key>.jsonl`. If that log append fails, `rgraph` prints a warning to stderr and still exits `0`.
- **Write logging even when research mode is off.** If a caller with a known session/thread ID runs a CLI write command (or `splice`/`switch`) without enabling research mode, `sessions::log_write_any` still records the `write` event so *other* active sessions watching that graph receive change notifications while the writer's own hooks remain silent.
- **Optimistic amendment (`outcome --amend`).** Amending an existing outcome addresses it by 1-based `#N` index or stable outcome ID (`o1`, `o2`, …) and accepts `--expect-hash <8-hex>` (derived from `sha1(at + "|" + text)`). When the text changes, the superseded text is preserved automatically in `detail` (deduplicated line-by-line, just like `set --append-detail`), and any `position.covers` hash referencing that outcome automatically re-flags it for review. `position --amend <N|latest>` does the same for a position's wording (`--expect-hash` over `sha1(at + "|" + text)`, old wording archived in `detail`), never counting as a review; every position write also compacts `covers` so only the latest position keeps a full snapshot.

## 3. Lifecycle Hooks & Zero-Overhead Opt-In

Only three lifecycle hooks exist: `session-start`, `prompt`, and `session-end`. Hooks **never fail the host**: on any error they exit `0` (printing `{}` for Antigravity, or at most one line otherwise).

### Zero overhead on ordinary chats

On every hook invocation, `rgraph` checks for an active conversation (`sessions::find` → `sessions::load_session`). If no session log exists, or its latest mode event (`on`, `joined`, `off`, `ended`) is `off` or `ended` (for the same native session), the hook exits immediately with **0 bytes of injected context** (empty stdout for Claude Code / Codex; `{}` for Antigravity).

### Session log event union

Each `.graph/sessions/<key>.jsonl` is an append-only stream of timestamped events (`{"t": iso, "e": kind, ...}`):

| Event | Trigger | Purpose |
|---|---|---|
| `on` | `rgraph on [question]` | Switches research mode on; records initial target `question`, `graph` path, and active `(agent, native)` |
| `joined` | Different native session acts on an active/ended thread | Restores the active branch on each handoff, including returning agents |
| `off` | `rgraph off` | Disables research mode until explicitly re-enabled |
| `ended` | `session-end` hook | Marks the current native session ended (reopened automatically on `resume` or agent switch) |
| `read` | `rgraph scope` / `show` / `on <q>` | Tracks read-only browsed record IDs (kept separate from active focus) |
| `write` | Any `rgraph` mutation | Records written IDs, optional `primary` target (for multi-ID writes), and post-write 12-hex SHA-1 `graph.jsonl` fingerprint |
| `seen` | `prompt` hook | Marks the timestamp & graph fingerprint last shown to this session (`input` hash deduplicates Antigravity tool loops) |
| `nudge` | Write-gap pulse, AGY 2h syntax refresh, or 8h full refresh | Tracks reminder backoff (`rules`, `syntax`) separately from `seen` so nudges never advance `since()` or mask peer changes |

### What each hook actually does when mode is ON

```mermaid
sequenceDiagram
    participant Host as Agent Host
    participant Hook as rgraph hook
    participant Log as Session Log
    participant Graph as research/graph.jsonl

    Note over Host,Graph: 1. session-start (new / resume / compact)
    Host->>Hook: stdin JSON (session or conversation id, source, cwd)
    Hook->>Log: sessions::active(reopen = source==resume)
    alt compact OR resume OR newcomer takeover
        Hook->>Graph: Load graph + compute session_focus()
        Hook-->>Host: Restore focus and rules, or a short reminder on a recent matching resume
    else normal new turn on existing session
        Hook-->>Host: Silent
    end

    Note over Host,Graph: 2. prompt (UserPromptSubmit / PreInvocation)
    Host->>Hook: stdin JSON (prompt / lastUserInput)
    Hook->>Log: Deduplicate Antigravity tool-loop calls via sha1(lastUserInput)
    Hook->>Graph: Compute changes (peer writes + external SHA-1 drift)
    Hook->>Log: Check write-gap pulse (5/10/20 turns or 6/12/24 h) and AGY 8h refresh
    Hook->>Log: Append seen (and nudge if fired)
    Hook-->>Host: Inject newcomer context / pulse / peer changes (max 9,000 B)

    Note over Host,Graph: 3. session-end
    Host->>Hook: stdin JSON
    Hook->>Log: If active and native matches current, append ended
```

### Peer-change and external-drift detection (`hooks::changes`)

On every user prompt in an active session, `rgraph` scans two sources of drift without waking up unrelated branches:

1. **Scoped peer writes:** Inspects all other `.graph/sessions/*.jsonl` files for `write` events with `t >= since()` (the session's latest `seen` or `on` timestamp). A changed record `r` is surfaced if **any** of the following intersects this session's touched scope (each touched question plus its descendants):
   - `home(r)` is in scope,
   - `r.uses` references a record in scope,
   - a record in scope `uses` `r`, or
   - an outcome in `r` has a `bears` link pointing to a `Claim` in scope.
2. **External file drift:** Compares the current 12-hex SHA-1 fingerprint of `graph.jsonl` against the session's last observed `hash`. An external-drift notice (*"graph.jsonl changed externally — run `rgraph outline` or `rgraph scope`"*) fires **only** when the hash changed **and** no session's `write` event explains the new hash. This catches `git pull`, draft switches, or hand edits while producing zero false positives when a sibling session edits an out-of-scope branch.

Notifications are capped at 6 lines plus a `… N more — rgraph show <id>` overflow line.

### Upkeep the conversation left behind (`hooks::upkeep`)

The write-gap pulse resets on every write, so a conversation that records often never hears it. `upkeep` covers that case. Eligible prompts name only outcomes whose qualified reference and content fingerprint appear in this conversation’s non-maintenance writes that the position of their `open` question has not taken in, with the `rgraph position` commands that settle them. The `--hold` it prints covers only the named results, so one that another conversation records in the meantime stays unreviewed. It counts the results that bear on no Claim, lists at most three questions within 1,200 bytes, and says nothing once they are settled. While they are not, it comes back on turns 1, 2, 4, 8, … after the last write, so an ignored notice does not pile up in the conversation. `Graph::unreviewed_direct_outcomes` decides what is unreviewed, for this notice and for every other view.

### Write-gap pulse & Antigravity periodic rules refresh (`hooks::maybe_pulse`)

Long exploratory sessions can drift for dozens of turns without recording outcomes. `maybe_pulse` tracks turns (`seen`) and wall-clock hours since the last `write` (or `on`) event:

- **Exponential backoff:** Fires after `5 → 10 → 20` turns (`PULSE_BASE_TURNS << nudges.min(2)`) or `6 → 12 → 24` hours (`PULSE_BASE_HOURS * 2^shift`) since the last write or nudge, and resets immediately on any `write`.
- **Status-only payload:** Includes the primary focus label and the count of `running` works with no outcomes — a light reminder, never an aggressive forced write.
- **Antigravity tiered refresh (2h syntax + 8h full rules):** Because Antigravity has no `SessionStart(compact)` hook, `maybe_pulse` injects a lightweight ~450 B CLI quick-reference (`nudge.syntax: true`) after `>= 2` hours or `>= 15` turns to curb CLI syntax amnesia, and refreshes full compact rules + outline + active focus scope (or the branch choice, strictly within `HOOK_BUDGET`) once `>= 8` hours have elapsed since the last `on`, `joined`, or `rules`-bearing `nudge`.
- **Antigravity autonomous wakeup handling:** During long autonomous experiment loops (background tasks or subagent completions), Antigravity invokes `PreInvocation` repeatedly with an unchanged `lastUserInput`. `hooks::prompt` deduplicates rapid intra-turn tool calls while re-enabling hook evaluation whenever `>= 20` minutes have elapsed since the last `seen`, or a fresh turn (`invocationNum == 1`) arrives `>= 1` minute after the previous `seen`.

## 4. Unified Session Focus (`where_cmd::session_focus`)

Both lifecycle hooks (`hooks.rs`) and `rgraph where` compute a conversation's active focus through a single shared function, `session_focus(graph, session)`:

1. **Pass 1 (Collect all homes):** Gathers every home `Question` touched by any `on` or `write` event in the session.
2. **Pass 2 (Chronological walk with ancestor rollup filtering):** Walks events newest-to-oldest. If a `write` touched a `Question` record directly (`r.kind == "Question"`) *and* a strict descendant of that question is also in the session's touched set, that self-write is skipped as a **wrap-up rollup**.
   - *Why:* At the end of a session, agents update `position` on the child branch and roll up the parent/root `Question`'s `position`. Without rollup filtering, that final `position` write would hijack `focus[0]` to the project root and widen peer-change notifications to the entire tree.
   - *Exception:* Writing a direct `Work`/`Claim`/`Decision` under the root, or explicitly running `rgraph on <root>`, is not a rollup and stays at the front of `focus`.
3. **Active vs. touched vs. browsed:**
   - `active`: `open` questions from `touched` (plus an explicitly `on`-targeted non-open question if it is the newest touch).
   - `touched`: all non-rollup questions written or targeted, including closed ones (used for peer-change scope, `overlap`, and `wrap` reminders).
   - `browsed`: questions seen only via `read` (`scope` / `show`), strictly excluded from `focus`.

## 5. Hard Byte Budgets Everywhere

Long-running research projects accumulate hundreds of records. Every view rendered for an agent or hook obeys an explicit byte ceiling and reports what it omitted together with the exact command to inspect it:

| Surface | Constant | Budget | Overflow Strategy |
|---|---|---|---|
| `rgraph outline` | `OUTLINE_BUDGET` | `4,096 B` | With current positions, unlike the map in `on` and hooks. Two-pass shallow-before-deep BFS: Pass 1 inserts `open` questions level by level (pulling missing ancestors atomically, stopping deeper leaves once a depth overflows so siblings aren't crowded out); Pass 2 fills remaining bytes with non-open questions |
| `rgraph on` / `rgraph brief [q]` | `ON_BUDGET` | `9,000 B` | Strict combined stdout ceiling (accounting for trailing newline). `brief <q>` prints the `scope` view of the branch and halts with an integrity guard on corrupt/cyclic graphs; `on` prints the compact rules, a question map of at most `SIDE_MAP_BUDGET` (`1,200 B`) and the branch's `scope` in what remains; `on --no-rules <q>` switches persistent focus and prints the `scope` alone, up to `SCOPE_BUDGET`; `brief` is pure read-only |
| `rgraph find` | `FIND_BUDGET` | `9,000 B` | Deterministic multi-token search with `--kind`, `--status`, `--under` (subtree + `was` alias), `--ref`, `--since`/`--until`, `--limit` (1–200), `--offset`, and `--json`; the footer names the next `--offset` from what fit the budget, and `--json` carries `next_offset` and `graph_hash` |
| `rgraph scope <q>` | `SCOPE_BUDGET` | `8,800 B` | Balanced section caps (`running` ≤ 6 sorted by latest activity, `claims` ≤ 8, `decisions` guaranteed `keep = 2`, the newest Work followed back through `uses` for up to 6 steps, up to 12 other tried Works by one outcome each, up to 5 earlier positions, the newest supporting and weakening outcome under each Claim, `엇갈림` for a held Claim that an outcome weakens, linked records of other branches, `refuted` dead-ends ≤ 5, newest `ref` paths ≤ 5 with omitted counts, open-subtree `running`/`pending` rollup on parent questions) and 4-pass shrink in `fit()` so rows never split mid-sentence; `--full` removes all caps |
| Lifecycle hook injection | `HOOK_BUDGET` | `9,000 B` | Uses compact rules (`rules_compact.md`, single `CLI=` binding, about 2 KB plus paths) so ~6 KB remains for real context; the question map shows questions only and takes at most `SIDE_MAP_BUDGET` beside a chosen branch; a conversation without a branch gets the map plus how to choose one; caps `changes` at `2,400 B` (preserving true total omitted counts) and enforces a strict final `<= 9,000 B` clamp; the branch in focus takes the room it needs, up to two earlier ones share what it leaves when at least `1,200 B` remain, and the rest are named |
| `rgraph where --json --compact` | `WHERE_COMPACT_BUDGET` | `9,000 B` | Compact projection for visual skills (`focus` capped at 1 card, slimmed ancestor/root stubs, `ref` preserved, status-balanced milestones floor, newest/`in_session`-first active works, newest-first `pending` decisions with `project_pending_omitted`, sessionless `frontier`, value-ordered trim ladder with provable byte cap) |
| `rgraph where --json` | `WHERE_JSON_BUDGET` | `20,000 B` | Full JSON compass (`focus` up to 2 cards) with the same value-ordered trim ladder and provable byte cap when oversized |

## 6. Optional Built-In Stdio MCP Server (`rgraph mcp`)

`rgraph mcp` embeds a zero-dependency JSON-RPC 2.0 stdio MCP server inside the same static binary. It is **opt-in** (never auto-registered in plugin manifests) so ordinary non-research conversations pay zero tool-schema prompt overhead.

- **Three schema-pinned tools:** `rgraph_brief` (`mode: brief|scope|outline|show|where|check`), `rgraph_find`, and `rgraph_apply` — all backed directly by the shared Rust engine with zero subprocesses or duplicate validation rules.
- **Strict isolation:** Every call must pass an explicit absolute `graph` path or unambiguous `project_dir` (mutually exclusive; never relies on server startup CWD or global pointers), optional explicit `session_key` for write attribution, and strict JSON-RPC 2.0 request/ID/parameter type validation.

---

See also: [Graph Model & Epistemic Principles](graph-model.md) · [Cross-Agent & Sandbox Architecture](multi-agent.md)

### Research continuity

`apply --maintenance` (MCP `maintenance: true`) writes a normal change event with a maintenance flag. Other conversations still see relevant changes. Focus, work badges and reminders ignore housekeeping. Existing logs without outcome references cannot establish authorship for targeted reminders. Graph-wide checks still cover them.

Startup, compaction and the visual skills use the same branch projection. It includes the goal, stance, pending review, decisions, test criteria and evidence as available. The hook uses up to 1,500 bytes for this summary inside its 9,000-byte limit. Compact JSON trims peripheral history and map detail before the latest update and continuity rows. The agent follows omitted material through scoped reads. The latest user decision takes precedence over newer agent decisions.

In a Git checkout the prompt receipt includes a checkout identifier and HEAD. A changed
checkout, changed HEAD, dirty tree or unknown code state triggers a warning and a full
branch summary on resume or compaction.

A same-session resume can otherwise use a short reminder when a prompt with the same native ID observed the same graph within 30 minutes, no subsequent write intervened and the entire reminder fits in 1,500 bytes. A legacy prompt without an owner cannot authorize this shortcut. This is a heuristic. The host does not attest to retained model context. Compaction and handoffs take the full path. After a 30-minute grace period, two research writes without any observed prompt since activation flag hook delivery as unconfirmed. This is a diagnostic for the agent, not evidence of a permission failure. Read-only commands do not repeatedly print it. A completely inactive hook cannot inject its own warning.

`changed_since_previous_prompt` samples up to four updated records directly under the primary question from session logs. Summaries describe current records. Unlogged external edits and edits made by earlier plugin versions may lack attribution.
