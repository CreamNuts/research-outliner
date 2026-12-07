---
name: research-start
description: Switch research mode on for this conversation and open the project's research graph (research/graph.jsonl, four record types). Only when the user invokes it by name (/research:research-start in Claude Code, $research:research-start in Codex, /research-start in Antigravity); talking about research never switches it on.
argument-hint: "[question id]"
disable-model-invocation: true
allowed-tools: Bash(rgraph:*)
---

# Research mode: start or resume

This skill is the only door into research mode. Claude Code has already run `rgraph on` with the question the
user named, which recorded the mode for this conversation and printed the writing rules, the question map, and
the chosen question's scope:

!`rgraph on $ARGUMENTS 2>&1`

If the line above is still a command and not its output (Codex and Antigravity do not run it), or it printed
nothing or `command not found`, run it yourself now with your shell tool, before anything else:

    "<plugin root>/bin/rgraph" on <question id>

The plugin root is the folder two levels above this file (`<plugin root>/skills/research-start/SKILL.md`). Use the
question id from the user's message, or leave it out when they named none.

While the mode is on, hooks re-inject the rules after compaction and when the conversation changes agent, and tell
you when another conversation changed a record in your scope (or a cross-branch `uses` dependency). Always read
and write `graph.jsonl` through the `rgraph` CLI (`add`, `outcome`, `position`, `set`), never by directly editing
the file. A conversation that never runs this skill sees none of it.

## Then

1. If the output starts with the rules and the question map, the mode is on.
   - Report briefly, in the user's language: the root question, the chosen question's current position (noting if
     it is missing or marked `[낡음]`), its running and planned work, and decisions pending the user.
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
