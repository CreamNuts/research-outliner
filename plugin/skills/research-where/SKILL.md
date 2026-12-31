---
name: research-where
description: Visualize where this conversation currently sits in the research project and what purpose it is pursuing, combining deterministic graph state (rgraph where --json) with live session context into a compact, single-screen visual dashboard or exported image. Only when the user invokes it by name (/research:research-where in Claude Code, $research:research-where in Codex, /research-where in Antigravity).
argument-hint: "[optional focus or format, e.g. png]"
disable-model-invocation: true
allowed-tools: Bash(rgraph:*)
---

# Where am I? (Compact session direction dashboard)

Current deterministic graph snapshot for this conversation:

!`rgraph where --json --compact 2>&1`

Compare `workspace.code` with the original measurement's `origin` when available.
An outcome's `amended.at` and `amended.origin` describe the latest wording correction.
Keep the original measurement date and environment. Never count an edit as a rerun.
A null or missing `workspace.pending` leaves queue state unknown.
Check evidence in the executing checkout. A different HEAD, a dirty tree or missing provenance
requires verification before attributing an older result to the current code. A missing figure
does not erase its recorded result. Exclude pending writes from confirmed results. Surface
these distinctions only when they affect the answer, without exposing local paths.

User note / format request: `$ARGUMENTS`

If the snapshot line above is still a command and not its output (Codex and Antigravity do not run it), or it
printed nothing or `command not found`, run it yourself now with your shell tool:

    "<plugin root>/bin/rgraph" where --json --compact

The plugin root is the folder two levels above this file (`<plugin root>/skills/research-where/SKILL.md`).
Never pipe `rgraph where --json` through `head` or `tail` (truncating JSON breaks parsing). If your shell still
truncates stdout, redirect to a per-invocation file such as `<graph dir>/.graph/where.json` (or `where-<short>.json`
using the session short id when another session is active) and read it with your file-reading tool (never `cat` in
shell); use `rgraph show <id>` or `rgraph scope <qid>` when you need full details on a single record.

## Shared research context

Use `session.primary_focus` and `continuity` for the same branch as the recovery hook. Confirm stale positions against pending results. Treat linked earlier attempts as context, never as a change of focus. When budget trimming removes a needed reason, read only `rgraph show <question>` (decision and replacement history), `rgraph show <claim>` (evidence in both directions) or the relevant Work. Never infer approval from a pending Decision or adoption from a supported Claim. A structural error means the graph cannot support a conclusion. Surface the error and use only clearly marked independent evidence.

## Goal

Answer one question in **5 seconds without scrolling**: **"프로젝트 전체에서 이 세션이 지금 어디를, 어떤 목적으로 하고 있는가?"**

Combine two sources:
1. **Deterministic graph state** from `rgraph where --json --compact` (or full `rgraph where --json`):
   - First check whether the output is valid JSON or a CLI error:
     - **Valid JSON with `session != null`:** read `focus[0]` (primary focus; compact emits 1 detailed focus branch, full emits up to 2), `touched_questions` (older/closed branches touched in this session), `milestones` + `milestones_scope`, `key_claims`, `in_session: true` markers on nodes/milestones/claims written in this session (plus `session_written_ids` / `session_writes` in full mode), `browsed`, `other_sessions`, `wrap`, `project_pending`, `roots`, and `omitted` (if anything was trimmed for budget).
       - `milestones_scope` is `focus` when this conversation has a primary focus question: `milestones` and `key_claims` then come only from `focus[0]`'s open subtree. It is `project` when there is no focus: they come from every open branch (never parked/dropped/settled ones).
     - **Valid JSON with `session: null`:** research mode is off — still draw the dashboard using `frontier` (project-level active open leaf branches, when present), `roots`/`milestones`/`key_claims`, and the current conversation's live direction, and note in a compact footer that research mode is off.
     - **Non-JSON CLI error** (e.g. multiple `graph.jsonl` files, unreadable graph, or no `graph.jsonl` yet): note the exact condition cleanly in a compact footer (do NOT mislabel a CLI error as "research mode off") and draw the session compass from live conversation context.
2. **This conversation's live context** — including what the user and you are actively thinking, investigating, or deciding right now that may not have been recorded in `graph.jsonl` yet. Clearly badge live/unrecorded items (e.g. subtle `진행 중(미기록)` pill) to distinguish them from recorded graph facts.

The dashboard is about **this conversation first**: mark every stepper node, card or tile whose `in_session` is `true` (or whose `id` is in `session_written_ids`) with a small `이 대화` badge, and use the project-wide view only as the frame around it.

## Strict anti-bloat & visual hierarchy rules

1. **동일한 사실·결론을 두 블록 이상에 반복 서술하지 말 것.** Each fact belongs in exactly ONE block (e.g. a milestone result appears in the stepper OR in a KPI tile — never restated verbatim across 3–4 boxes).
2. **데스크톱(728px) 기준 높이 ~750px 내외를 목표로 스크롤 없이 한 화면에 스캔되게 구성할 것.** Cut prose ruthlessly; prefer visual encodings (stepper, horizontal cards, big KPI numbers) over multi-sentence paragraphs.
3. **영문 kebab-case `id`를 카드 헤드라인으로 쓰지 말 것.** Always lead with each record's short natural-language `title` (or synthesize a crisp 2–5 word title in the user's language if `title` is null), and demote `id` to a tiny muted monospace meta tag at the bottom of the card.

## Dashboard layout (4 distinct visual roles — NO narrative walls)

Write all labels and summaries in the user's language (default Korean when the user writes in Korean), using plain natural language and 1–3 key numbers at most (never log dumps).

Use the following information inside the four existing blocks, replacing redundant prose.
- Show one direction change as previous attempt → recorded reason → current test, based on `replaces`, `uses`, `need` and Decision `why`. If the reason is missing, say 이유 미기록. A link alone gives no causal explanation.
- Mark up to two relevant changes from `changed_since_previous_prompt` as updated records since the prior prompt. The field is sampled from logged writes and may be omitted. Never claim it is a complete diff since the last dashboard.
- Pair an observed value with its recorded `expect` on the same sample and unit. Identify contrary evidence beside supporting evidence, and label stale or partially reviewed conclusions. Do not infer that a criterion was registered before results unless the timing is established.
- Put the decision reason and the consequence of waiting beside the question when known. Distinguish user decisions from agent conclusions using `by`, `status`, and `on`. If `prompt_hook_unconfirmed`, recover missing context internally. Mention only unresolved uncertainty that affects the research decision.

1. **Hero + Milestone Stepper (Top)**
   - **Root question** in 1 concise line (lead with root `title` + 1-line `text`).
   - **Horizontal milestone stepper** (`✓ → ✓ → ● → ○`) built from `milestones` (already ordered: recent `done`
     oldest→newest, then `running`, then `planned`; plus at most one live unrecorded step). Keep 3–6 crisp
     nodes with short `title`, status indicator and the node's `summary` cut to a few words (if `summary` was
     omitted under tight budget, show `title` alone) — no paragraphs.
   - When `milestones_scope` is `project`, the nodes come from several branches: put each node's `under_title`
     as a tiny caption and do **not** number them as STEP 1, 2, 3 or describe them as one sequence of stages.
2. **Pillar / Branch Map (Middle 1)**
   - Horizontal grid of branches: `focus[0]` and its `siblings` (same level as the primary focus; show `focus[0].path` as a one-line breadcrumb above the grid, noting `…` when `path_omitted` is set), or `roots[0].children` when there is no focus. If `touched_questions` is non-empty, mention them compactly in a subtle muted strip.
   - Show at most 6 cards: the focus card first, then the open siblings by latest activity; the rest become one
     muted `+k` chip (including `siblings_omitted` / `children_omitted`).
   - Keep each card tight: (a) **short `title`** + status badge (`[낡음]` warning if `stale`), (b) **1-line current `position`** (on the active focus card, also show its 1-line question `text` or live unrecorded goal; on non-focus siblings without `position`, fall back to `text`), (c) **tiny bottom mono `id`** tag.
   - Visually highlight ONLY the active focus branch(es) (`border-color: var(--accent)`, subtle `--accent-surface` tint); keep other branches visually calm/muted.
   - If `browsed` (read-only visited branches) is non-empty, show them only as a single tiny muted footnote below the grid, never mixed into active focus cards.
3. **Evidence KPI Strip (Middle 2)**
   - Instead of a verbose 3-column `Tried → Found → Belief` text wall, render **0–4 crisp KPI tiles** in a single horizontal row (wrapping cleanly to 2×2 on mobile): big bold value + 4–8 word label + a tiny source tag.
     - **Never invent or derive a number.** A tile's value MUST be copied verbatim from a recorded
       outcome `text` (`focus[].running/recent_done[].outcomes[]`) or a `key_claims` support/weaken count —
       NEVER from `milestones[].summary` (stepper-only) or from any string truncated with `…` (if a
       descendant milestone lacks local outcome detail, verify via `rgraph show <id>` or skip the tile).
       Its source tag names that Work or Claim (`title`, else `id`).
     - Fewer than two recorded numbers: show the strongest `key_claims` as tiles with their support/weaken
       counts, or drop the strip entirely. Never fill it from live, unrecorded talk.
     - **First-appearance metric decoding (1-line plain gloss):** the first time a domain metric or acronym appears on a KPI tile (e.g. `MAE`, `F1`, `RMSE`, `latency`), add a concise plain subtitle naming **what is measured, on which split/population, unit, and better direction** (e.g. `평균 절대 오차(°C, 낮을수록 좋음)` — if the graph/log omits the aggregation rule, write `집계 방식 미확인` instead of guessing).
     - Color-code semantic meaning with theme variables (`--destructive` for failure/baseline gap, `--success` for verified pass, `--warning` for cost/caveat, `--info` for open/target).
4. **Next Gate / Open Loops (Bottom — 1 compact block)**
   - Combine only actionable forward-looking items into one tight bottom strip/box:
     - **Next gate / active purpose**: comparison arms & pass/reject criteria (`need` / `expect` of the active `running` or next `planned` Work, plus live unrecorded goal if any).
     - **`pending_decisions`** of the primary focus waiting on the user (or `project_pending` when there is no focus; note `+k` when `pending_omitted` or `project_pending_omitted` is set).
     - **`other_sessions`** if active (highlight `overlap: true` with a `--warning` pill).
     - **`wrap`** items are your work, not the user's. Read the named results before reviewing them. Use the exact hashed covers only for evidence actually checked. If the graph changed, re-read the affected records. Surface only unresolved research questions.

## Output format

- **Explicit file export (`png` or `svg` in the user's request) — takes precedence:**
  - Write a clean standalone `.svg` (with explicit inline fallback palette since T3 CSS variables are not injected outside T3) or render `.png` via headless Chrome / `rsvg-convert` if available, under `<graph dir>/.graph/where.svg` (or `.png`; `./where.svg`/`.png` if no graph exists, or the user-named path) and return its path. Do NOT call `html_render` when the user asked for a file.
- **In T3 Code (default, when `html_preview` and `html_render` are available):**
  - Build a single self-contained HTML document (inline `<style>`, plus inline `<svg>` only where clean connectors/icons help).
  - Strictly follow T3 inline HTML rules:
    - Use theme CSS variables (`--foreground`, `--muted`, `--muted-foreground`, `--card`, `--secondary`, `--border`, `--accent`, `--accent-surface`, `--primary`, `--destructive`, `--destructive-surface`, `--warning`, `--warning-surface`, `--success`, `--info`, `--radius`, `--font-sans`, `--font-mono`); no hardcoded light/dark page backgrounds.
    - Leave `html`, `body`, and the outer wrapper with **no background color, no outer card/border, no banner title, no side padding**.
    - Never use `vh` units or `height: 100%` on `html` or `body`. Let content determine height; use fluid CSS Grid/Flexbox so desktop (`728px`) stays near **~750px height** and mobile (`~360px`) stacks cleanly without horizontal overflow.
  - Call `html_preview` first to check visual balance, zero repetition, and exact `contentHeight` (if `contentHeight` exceeds ~850px on a normal project, tighten copy/padding and preview again), then call `html_render` with that height.
  - Do **not** restate or summarize the diagram in prose after `html_render`. Only add 1–2 short lines if there is a pending decision to ask the user about.
- **Outside T3 Code (no `html_render` and no file export requested):**
  - Emit a compact 4-block Markdown summary (Milestone stepper line → Branch table with `title` → 0–4 KPI bullets → Next Gate/Open Loops) plus a concise Mermaid `flowchart LR` stepper.
