---
name: research-start
description: Switch research mode on for this conversation and open the project's research graph (research/graph.jsonl, four record types). Only when the user invokes it by name (/research:research-start in Claude Code, $research:research-start in Codex, /research-start in Antigravity); talking about research never switches it on.
argument-hint: "[optional question id, topic, or task]"
disable-model-invocation: true
allowed-tools: Bash(rgraph:*)
---

# Research mode: start or resume

This skill is the only door into research mode. Claude Code has already run `rgraph on`, which recorded
the mode for this conversation and printed the short writing rules (`rgraph rules` prints them in full), the question map, and either your prior
branch's scope or, when no branch is chosen yet, how to choose one. The map lists questions only: other
branches' results are left out on purpose, so they do not narrow your thinking before you pick a branch:

!`rgraph on 2>&1`

When verifying a graph write, chain it with `&& rgraph check --ids <id>`. Confirm the write's
own exit status and `[saved]` line. If output was cut off, inspect the record before retrying.
A queued request awaits a flush. A duplicate batch has already been handled.

In a linked checkout, check `rgraph workspace status` before initializing any graph.
Use the existing shared graph when registered. Only run `workspace share` under an approved
storage policy, from the source checkout with other writers paused. When a graph is missing,
inspect the repository's other checkouts before creating one. Never edit another checkout's
tracked graph. Before releasing a temporary checkout, inspect its pending requests and have
the authorized parent validate and run `workspace flush` there. Verify pending is zero and
the affected records are present. Check the target checkout's own status. If status fails or
the count is unknown, keep the checkout. A delayed write belongs to the original conversation
and does not change its current question. When restoring, verify evidence against any changed
checkout or code revision before reusing it.

User argument (optional question id, topic, or task): `$ARGUMENTS`

If the command line above is still a command and not its output (Codex and Antigravity do not run it), or it
printed nothing or `command not found`, run it yourself now with your shell tool, before anything else:

    "<plugin root>/bin/rgraph" on

The plugin root is the folder two levels above this file (`<plugin root>/skills/research-start/SKILL.md`).
Never pass unquoted free-form user prose into the shell; if you pass a specific question id or query manually,
separate it with `--` (e.g. `"<plugin root>/bin/rgraph" on -- <question-id>`).

After a handoff or compaction, recover the current question, rationale, user decisions, contrary evidence and next test before acting. A maintenance edit never selects a research direction. If automatic context is absent in a known active conversation, use `rgraph where --json --compact` and `rgraph rules`. A prompt_hook_unconfirmed flag indicates missing observations, not proof that a hook was disabled. Check hook settings, including Codex /hooks trust. Never enable mode just because recovery data is absent.

While the mode is on, enabled hooks re-inject the rules after compaction and when the conversation changes agent, and tell
you when another conversation changed a record in your scope (or a cross-branch `uses` dependency). Always read
and write `graph.jsonl` through the `rgraph` CLI (`brief`, `find`, `scope`, `add`, `outcome`, `position`, `set`, `apply`), never by directly editing
the file. A conversation that never runs this skill sees none of it.

## Then

1. If the output starts with the rules and the question map, the mode is on.
   - **Choose the branch yourself**, from the argument and from what this conversation has already discussed (do not
     hand it to a subagent, which has not seen the discussion). State in one sentence what is being found out, then pick
     the deepest question in the map whose position the answer would change. Shared words are not enough. If a record id
     or experiment number is named, `rgraph find <it>` tells its question.

     | What you find | What you do |
     | :--- | :--- |
     | One question clearly fits | Run `rgraph on --no-rules <exact-question-id>` once (never `rgraph scope` alone, or compaction reverts to the old branch), and tell the user the path and the reason in one line |
     | Two or three fit about equally | Show them with the difference between them, and ask |
     | Only a parent fits | Add the child question with `rgraph add question` under that parent, start on it, and say so in the same line |
     | Nothing has been discussed yet | Do not guess. Offer the recently active branches and ask what to work on |

   - If a prior branch was restored, check it against the current discussion the same way. When the discussion later moves
     to another question, choose again and say so.
   - Settle what the printed scope lists under `검토 대기 결과`, and nothing older: leave an older backlog to a subagent, as
     the rules say. Never ask the user whether to tidy.
   - Once on a branch, orient the user in 3–5 lines from its scope: the current position, running work, pending decisions,
     and claims marked `엇갈림`. If the user gave a concrete task, keep it to 2–3 lines and proceed with the task.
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
