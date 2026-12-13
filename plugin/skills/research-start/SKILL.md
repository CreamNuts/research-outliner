---
name: research-start
description: Switch research mode on for this conversation and open the project's research graph (research/graph.jsonl, four record types). Only when the user invokes it by name (/research:research-start in Claude Code, $research:research-start in Codex, /research-start in Antigravity); talking about research never switches it on.
argument-hint: "[optional question id, topic, or task]"
disable-model-invocation: true
allowed-tools: Bash(rgraph:*)
---

# Research mode: start or resume

This skill is the only door into research mode. Claude Code has already run `rgraph on`, which recorded
the mode for this conversation and printed the writing rules, the question map, and either your prior
focus's scope or an open-branch project brief (active frontier spotlight, pending decisions, running/planned
work, recent outcomes & decisions, key `ref` files, refuted claims, and active peer sessions):

!`rgraph on 2>&1`

User argument (optional question id, topic, or task): `$ARGUMENTS`

If the command line above is still a command and not its output (Codex and Antigravity do not run it), or it
printed nothing or `command not found`, run it yourself now with your shell tool, before anything else:

    "<plugin root>/bin/rgraph" on

The plugin root is the folder two levels above this file (`<plugin root>/skills/research-start/SKILL.md`).
Never pass unquoted free-form user prose into the shell; if you pass a specific question id or query manually,
separate it with `--` (e.g. `"<plugin root>/bin/rgraph" on -- <question-id>`).

While the mode is on, hooks re-inject the rules after compaction and when the conversation changes agent, and tell
you when another conversation changed a record in your scope (or a cross-branch `uses` dependency). Always read
and write `graph.jsonl` through the `rgraph` CLI (`brief`, `find`, `scope`, `add`, `outcome`, `position`, `set`, `apply`), never by directly editing
the file. A conversation that never runs this skill sees none of it.

## Then

1. If the output starts with the rules and the question map, the mode is on.
   - **If the user provided an argument** (a question id, topic, or concrete task such as `data-q 겨울 관측소 오차 분석하자` or `오늘 겨울 오차 분석하자`):
     - Match the user's intent against the printed question map (never guess from an accidental substring). If one clear question matches and its `## 질문` scope was not already printed above, run `rgraph on --no-rules <exact-question-id>` once so the conversation's focus is persisted on that branch and its full scope is loaded in one call (do not use `rgraph scope` alone to switch focus, or compaction will revert to the previous branch).
     - If the argument is a concrete task, give a tight 2–3 line orientation noting the active branch and relevant constraints (running work, pending decisions, key `ref` files, or refuted dead-ends), then proceed directly with the task.
     - If the argument only named a branch (no task yet), summarize that branch in 5–8 lines and ask what the user wants to work on next.
   - **If the user started with no argument** (bare `/research-start`):
     - Give a crisp **5–8 line orientation summary**, in the user's language, grounded in the printed scope or open-branch brief:
       - Root goal and the active frontier / restored branch's current position (noting any missing or `[낡음]` position).
       - Currently running/planned work, decisions pending the user, key `ref` files, any relevant refuted claims, and active peer sessions (highlighting `[겹침]`).
     - End by asking concisely **what the user wants to work on next** (e.g., continuing the active frontier, resolving a pending decision, or switching to another branch/new task).
   - Remind the user in one line if helpful that they can run `/research:research-where` (`$research:research-where`
     in Codex, `/research-where` in Antigravity) anytime to see where this session sits in the project, or
     `/research:research-explain` (`$research:research-explain`, `/research-explain`) for an intuitive 4-act visual
     explanation of the method and current bottlenecks.
2. If it says several `graph.jsonl` files were found, ask the user which one, then run `rgraph on --graph <path>`
   with the question id. If it found none, ask for the path or start a new project (below).

In Claude Code `rgraph` is on PATH in Bash. Elsewhere call it by the full path above; once the mode is on, the
rules name that path in every command.

## New project

Initialize `research/graph.jsonl` with the root Question only — a short title (2–6 words) and one concise
answerable question (≤ 90 chars recommended), in the user's language:

    rgraph init <root-question-id> --title "<short title>" --text "<one answerable question>" --project <kebab-case-name>
    rgraph on

Add child questions, claims, work, and decisions via `rgraph add` / `outcome` / `position` / `set` only when the
conversation produces them.

To create an initial `research/graph.jsonl` for an existing project from its docs, reports, logs, and git history
(or to catch up / tidy an existing `graph.jsonl`), the user runs the import skill (`/research:research-import`;
`$research:research-import` in Codex, `/research-import` in Antigravity).
