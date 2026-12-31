---
name: research-import
description: Create an initial research/graph.jsonl for a project that does not use the research graph yet (from its docs, reports, run logs, git history, or any source files the user points to), or catch up / tidy an existing graph.jsonl. Only when the user invokes it by name (/research:research-import in Claude Code, $research:research-import in Codex, /research-import in Antigravity).
argument-hint: "[project dir, graph.jsonl, or reference notes]"
disable-model-invocation: true
allowed-tools: Bash(rgraph:*)
---

# Initialize or catch up a project's research graph (`graph.jsonl`)

Survey of what the project already has (existing `graph.jsonl`, reports and logs, git history, past conversations):

!`rgraph survey $ARGUMENTS 2>&1`

If the line above is still a command and not its output (Codex and Antigravity do not run it), or it printed
nothing or `command not found`, run `"<plugin root>/bin/rgraph" survey` yourself, with the folder or graph path
the user named. The plugin root is the folder two levels above this file
(`<plugin root>/skills/research-import/SKILL.md`). In Claude Code `rgraph` is on PATH in Bash; elsewhere call it
by that full path in every command below.

Pick the path from the survey and tell the user in one line which one and why:

- **A. Build initial `graph.jsonl`** — the project has no `graph.jsonl` yet (primary purpose of this skill).
  If the user pointed to any existing note, outline, or document in their message as a reference, treat it as a
  high-priority source alongside the project's docs, reports, run logs, and git history.
- **B. Catch up / Tidy an existing `graph.jsonl`** — a `graph.jsonl` already exists.
  - **B-1 (Catch up)** if `survey` shows **no violations** and **no warnings**: read only
    sources newer than the graph's latest date and append new records/outcomes/positions.
  - **B-2 (Tidy & Catch up)** if `survey` shows **violations (`위반 N건`)**, **warnings (`권고 M건`)**, stale
    `running`/`planned` Works whose logs show they already finished, or log-dump prose: repairing existing records
    is allowed here.
- A `graph.draft.jsonl` already present means an import was left half done: inspect it (`rgraph --graph <draft> outline`,
  `rgraph --graph <draft> check`). `<graph dir>/.graph/draft-base` holds the fingerprint `graph.jsonl` had when the draft
  was copied (`none` when there was no graph). Continue the draft only when that still matches the survey. When it differs
  or the file is missing, another conversation may have written since: carry the draft's additions over to `graph.jsonl`
  with CLI edits, and never switch.

Keeping the graph in order is your job, so do not ask the user to approve a plan, a count or a tidy-up. Ask only what
the sources cannot answer about the research itself, such as the root question of a new project.

Keep the bulk out of this conversation. On path B, give each branch to one subagent that reads the records
(`rgraph show … --full`) and the sources, writes an `rgraph apply` file (`rgraph apply --schema`) under
`<graph dir>/.graph/import/`, and returns its path with a summary of at most five lines. Use the graph_hash from `rgraph find --json --limit 1` before reading as the payload expect_hash. Refresh the affected branch after any conflict. Run `rgraph apply --maintenance --dry-run <file>`,
then `rgraph apply --maintenance <file>`. Open single records yourself only to settle a doubt in a summary.

## Ground rules, for every path

- **Protect live `graph.jsonl` from clobbering concurrent sessions.**
  - For **Path A (initial build)** or an **offline/exclusive** restructuring where no other research session is writing to `graph.jsonl`, do all work in `<graph dir>/graph.draft.jsonl` (per-branch fragments in `<graph dir>/.graph/import/<question-id>.jsonl`) and switch once the draft has 0 violations. When you start the draft, write the fingerprint of the `graph.jsonl` you copied (`none` for Path A) to `<graph dir>/.graph/draft-base`; the switch takes its `--expect-hash` from there, never from a later survey.
  - For **Path B (catch-up / tidy on a live `graph.jsonl`)**, prefer atomic CLI commands directly on `graph.jsonl` (`rgraph add`, `rgraph outcome --amend <번호>`, `rgraph set --append-detail`, `rgraph position`), so `.graph/lock` serializes writes safely and active sessions receive change notifications instead of being overwritten by a stale draft.
  - If `<graph dir>/.graph/.gitignore` is missing, create it holding `*`, so git never sees working state.
- **Write from the sources, never from memory or inference.** Read `rewrite.md` in this skill's folder
  (`${CLAUDE_SKILL_DIR}/rewrite.md` in Claude Code) before writing any record and pass its absolute path to every
  subagent. Short form: every outcome, number, and status comes from a file named in `ref`; a threshold is written
  in `expect` only where it was pre-registered; what no file says stays empty and is reported.
- **Write for a person and an agent scanning `outline`/`scope`/`where`, not as a log dump.** Give every record a
  short natural-language `title` (2–6 words, ≤ 30 chars recommended, warning > 40 chars) so `outline`/`where` don't lead with long kebab-case IDs.
  Keep `text` concise (≤ 90 chars recommended, ≤ 160 chars max; no dense baseline/constraint clauses), and keep
  `position`/`outcome` to plain natural-language conclusions with 1–3 representative numbers. Split Works by
  Go/No-Go gate or decision boundary rather than lumping an entire multi-stage track into one Work. Put internal
  codenames, comparison arms, CLI flags, hypothesis IDs, and dense metric tables in `expect`, `detail`, or `ref`.
- **Use the user's language** (default Korean when the user writes in Korean; keep record ids lowercase
  kebab-case and preserve established technical terms), unless the user asks for another language.
- **Fill `position` on `open` parent questions** that have work or answered child questions underneath them,
  synthesizing their branches' conclusions in 1–2 plain sentences so `outline` and `where` never show blank
  "입장 없음" cards.
- **Imported records omit `in`**, because no conversation of the active research mode produced them. Research mode
  stays off during an import.
- **Subagents only read and write their own fragment.** Each subagent writes only
  `<graph dir>/.graph/import/<question-id>.jsonl` (valid `research-graph/v3` JSONL record lines, one JSON object
  per line, no meta header) and returns one line: what it wrote and what it left empty. Only this conversation
  assembles and checks the draft.

## A. Build an initial `graph.jsonl`

1. Read the project's README, instruction files, design docs, and any reference files the user named. If they state what
   the project is trying to find out, take the root question (`<root-question-id>` and one answerable sentence) from
   them. If they do not, ask the user that one question. Choose the initial branches (in date/topic order) yourself.
2. Initialize `<graph dir>/graph.draft.jsonl` (default `<project>/research/graph.draft.jsonl`) with the root
   Question:
   ```sh
   rgraph init <root-question-id> --graph <draft> --project <kebab-case-name> --title "<short title>" --text "<root question>"
   ```
3. Write each branch from its reports, run logs, git history, and any user-named reference docs into
   `<graph dir>/.graph/import/<question-id>.jsonl` following `rewrite.md`.
   - For more than one branch or more than ~30 records, fan out one subagent per branch in parallel. Each brief
     holds: the branch's question id, the absolute path of `rewrite.md`, the relevant doc/report/log paths from the
     survey (plus any user-named reference file), and the fragment path to write.
   - Use past conversations only to find who decided what and why: grep user messages, never read a whole transcript.
4. Assemble the fragments into the draft:
   ```sh
   rgraph splice --graph <draft> <graph dir>/.graph/import/*.jsonl
   ```
5. Verify and polish:
   ```sh
   rgraph --graph <draft> check
   rgraph --graph <draft> outline
   ```
   Fix every hard violation (exit 1) and address advisory warnings (`권고:`, especially missing/stale `position` on
   open parent questions and `text` > 160 chars). If a parent question synthesizes child branches, add its `position`
   with `rgraph --graph <draft> position <parent-id> "<synthesis>" --at <YYYY-MM-DD>`.

## B. Catch up or tidy an existing `graph.jsonl`

1. Inspect `rgraph check` (use `rgraph check --all` to expand grouped warnings) and `rgraph outline`.
   Check `rgraph where --json --compact` (`other_sessions`) to see whether another research session is active on this graph.
   - **If another session is active (live graph — recommended default):** skip `graph.draft.jsonl`; use `rgraph apply --maintenance` with equivalent targeted operations on `graph.jsonl` (`rgraph add`, `rgraph outcome` / `rgraph outcome --amend <번호> --expect-hash <hash>`, `rgraph set` / `--append-detail`, `rgraph position`), then verify with `rgraph check`.
   - **If no other session is active and you are doing a large multi-branch rewrite:** note the 12-hex fingerprint (`지문`) printed by `rgraph survey`, write it to `<graph dir>/.graph/draft-base`, copy `graph.jsonl` to `graph.draft.jsonl`, work in `<draft>`, and promote it as "Switch and report" says.
2. **B-1. Ordinary catch-up (0 violations, 0 warnings):**
   - Read only sources newer than the graph's latest date from `survey`.
   - Add new records, outcomes, and positions using `rgraph add|outcome|position|set` (targeting `graph.jsonl` on a live graph, or `--graph <draft>` when working offline) following `rewrite.md`. Do not rewrite clean existing records.
3. **B-2. Tidy & catch up (violations, warnings, stale `running`/`planned` Works, or log-dump prose):**
   - Inspect reports, run logs, and git history to fix violations, close stale Works whose logs show they finished,
     rewrite dense log-dump sentences into natural-language prose (use `rgraph outcome --amend <번호>` to fix an outcome in place while keeping its original line in `detail`, and `rgraph set --append-detail` to add details without overwriting), and synthesize `position` on open parent
     questions. Preserve existing ids directly or in `was` when merging records.
   - For multiple messy branches offline, fan out per-branch subagents writing `.graph/import/<question-id>.jsonl` and
     assemble with `rgraph splice --graph <draft> <fragments...>`.
4. Run `rgraph check` (or `rgraph --graph <draft> check`) until violations are 0 and warnings are addressed.

## Switch and report

1. When the draft has 0 violations, promote it atomically inside `.graph/lock` (never use a bare `mv`, which races concurrent writes):
   ```sh
   # Path A (no existing graph.jsonl):
   rgraph switch --graph <graph dir>/graph.jsonl <graph dir>/graph.draft.jsonl --expect-hash none
   # Path B (replacing an existing graph.jsonl; the hash in the name keeps every earlier backup):
   rgraph switch --graph <graph dir>/graph.jsonl <graph dir>/graph.draft.jsonl --expect-hash <draft-base> --backup <graph dir>/.graph/graph-<draft-base>.jsonl
   ```
   - If the switch is refused because `graph.jsonl` appeared or changed, do not rerun it with the new fingerprint the
     message prints. Carry the draft's additions over with CLI edits.
   - Then delete `<graph dir>/.graph/import/`, `<graph dir>/.graph/draft-base` and any leftover draft.
   - Do not commit unless the user asks.
2. Report in the user's language:
   - records before and after, by kind (`Question`, `Claim`, `Work`, `Decision`);
   - which branches were created, caught up, or tidied, and where the previous file is kept;
   - what stayed empty (when no source existed);
   - the `rgraph check` result (violations and remaining warnings, if any).
3. Point to the start skill (`/research:research-start`; `$research:research-start` in Codex, `/research-start` in
   Antigravity) to begin research mode, `research-where` to inspect session direction, and `research-explain` to
   explain how the method works and what is blocking it.
