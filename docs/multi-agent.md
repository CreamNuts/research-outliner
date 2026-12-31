# Cross-Agent & Sandbox Architecture

`research-outliner` is engineered from one codebase to run identically across **Claude Code**, **Codex**, and **Antigravity** — including multi-agent hosts like T3 Code and sandboxed environments where `$HOME` is read-only.

## 1. Agent Abstraction Matrix

Agent-specific differences are isolated into two files: hook parsing/rendering in `rgraph/src/hooks.rs` and the agent descriptor table in `rgraph/src/conv.rs`. The graph engine, validation rules, and rendering logic are completely agent-agnostic.

| Dimension | Claude Code | Codex | Antigravity |
|---|---|---|---|
| **Manifest & hooks** | `plugin/.claude-plugin/plugin.json` + `plugin/hooks/hooks.json` | `plugin/.claude-plugin/plugin.json` + `plugin/hooks/hooks.json` | `plugin/.antigravity-plugin/plugin.json` + `plugin/hooks.json` + `plugin/rules/AGENTS.md` |
| **Skill trigger** | `/research:<skill>` | `$research:<skill>` | `/<skill>` *(plus `$research-*` text mapped via `rules/AGENTS.md`)* |
| **Native session env var** | `CLAUDE_CODE_SESSION_ID` | `CODEX_SESSION_ID`, `CODEX_THREAD_ID` | `ANTIGRAVITY_CONVERSATION_ID` |
| **Hook events wired** | `SessionStart`, `UserPromptSubmit`, `SessionEnd` | `SessionStart`, `UserPromptSubmit`, `SessionEnd` | `SessionStart`, `PreInvocation` |
| **Hook input fields** | `session_id`, `prompt`, `source`, `cwd`, `transcript_path` | `session_id`, `prompt`, `source`, `cwd`, `turn_id` / `rollout-*` | `conversationId`, `lastUserInput`, `workspacePaths` |
| **Hook output contract** | `{"hookSpecificOutput":{"hookEventName":...,"additionalContext":...}}` | Same as Claude Code | `{"injectSteps":[{"systemMessage":{"systemMessage":...}}]}` |
| **Silent / error output** | Empty stdout (exit `0`) | Empty stdout (exit `0`) | `"{}"` (exit `0`) |

### Environment-variable precedence (`conv.rs`)

When `rgraph` runs as a shell command inside an agent, it inspects environment variables in a fixed order:

1. `ANTIGRAVITY_CONVERSATION_ID`
2. `CODEX_SESSION_ID`, `CODEX_THREAD_ID`
3. `CLAUDE_CODE_SESSION_ID` *(checked last)*

Checking Claude last is deliberate: if a user launches Codex or Antigravity from inside a Claude Code terminal, the child process inherits `CLAUDE_CODE_SESSION_ID`. Checking the more specific child variables first prevents misattribution.

## 2. Conversation Identity & Cross-Agent Continuity

```mermaid
flowchart LR
    Env["Caller env (T3CODE_THREAD_ID + native session)"] --> Key{"T3CODE_THREAD_ID set?"}
    Key -- "Yes" --> T3Key["Key: t3:thread_id (shared across Claude, Codex, Antigravity)"]
    Key -- "No" --> NativeKey["Key: agent:native_id (scoped to one agent session)"]
    T3Key --> Short["Record tag in: sha1(key)[..8] · Log: .graph/sessions/encoded-key.jsonl"]
    NativeKey --> Short
```

- **Unified thread key:** Inside multi-agent hosts that set `T3CODE_THREAD_ID`, the conversation key is `t3:<thread_id>`. Long or percent-encoded delegated thread IDs use a bounded digest key to fit filesystem limits. Outside those hosts, it is `<agent>:<native_id>` (with backward-compatible decoding for legacy bare Claude session IDs).
- **Reversible filename encoding:** Because thread IDs may contain `:`, `.`, or `_`, `Key::file_name()` maps ASCII alphanumerics and `-` directly and escapes every other byte as `_XX` (uppercase hex), guaranteeing a collision-free one-to-one mapping between keys and `.graph/sessions/*.jsonl` filenames.
- **Seamless agent handover (`joined` + `newcomer`):** When a conversation switches agents mid-thread (for example Claude Code → Antigravity), the new agent has an empty context window even though the shared `t3:<thread_id>` log is already `"on"`.
  - On the newcomer's first hook or mutating/reading CLI call, `sessions::active()` sees `s.current() != Some(caller.native)`, appends a `joined` event, updates pointers/aliases, and restores context even for a returning agent.
  - If `newcomer` is true, the hook (or `acting()` in CLI commands) injects the full writing rules and active focus context once so the new agent picks up seamlessly without the user re-running `research-start`.
  - **Pure read-only peek for `where --json`:** `rgraph where --json` and `rgraph rules` intentionally call `sessions::peek()` instead of `sessions::active()`. Neither consumes the handoff. The JSON command emits only the snapshot. The rules command prints the writing instructions.

## 3. Handling Antigravity's Differences

Antigravity differs from Claude Code and Codex in four concrete ways, each handled cleanly without special-case hacks scattered across the codebase:

1. **No `SessionStart(compact)` event:** Antigravity does not emit a compaction lifecycle hook. `hooks::maybe_pulse` compensates in two tiers: a lightweight ~450 B CLI quick-reference (`nudge.syntax: true`) after `>= 2` hours or `>= 15` turns to prevent long-session CLI syntax amnesia, and a full compact rules + outline + active focus refresh (`nudge.rules: true`, strictly within `HOOK_BUDGET`) once `>= 8` hours have passed since the last `on`, `joined`, or `rules`-bearing `nudge`.
2. **`PreInvocation` fires before *every* model call (and during autonomous wakeups):** Unlike `UserPromptSubmit`, Antigravity invokes `PreInvocation` repeatedly during multi-step tool execution for a single user turn, and also with an unchanged `lastUserInput` when background tasks or delegated runs wake the agent hours later. `hooks::prompt` stores `sha1(lastUserInput)[..12]` inside each `seen` event and skips rapid intra-turn tool calls, while allowing re-evaluation whenever `>= 20` minutes have elapsed since the previous `seen` or a fresh turn (`invocationNum == 1`) arrives `>= 1` minute later.
3. **Plain-text `$research-*` triggers in T3 Code:** T3 Code's skill picker inserts `$research-start`, `$research-where`, `$research-explain`, or `$research-import` as plain text into Antigravity. `plugin/rules/AGENTS.md` (always loaded by Antigravity) maps those exact triggers to the corresponding `SKILL.md` under `${GEMINI_HOME:-$HOME/.gemini}/config/plugins/research/skills/`, instructs reading `SKILL.md` with the agent's file-reading tool (avoiding shell `cat` output truncation on long skills), and keeps research mode strictly opt-in.
4. **No `!command` preprocessing in skill prompts:** Claude Code executes `` !`rgraph ...` `` lines before delivering a `SKILL.md` to the model; Codex and Antigravity do not. Every skill instructs the agent to run `"<plugin root>/bin/rgraph" ...` directly via its shell tool whenever the preprocessed block is still a literal command string.

## 4. Read-Only `$HOME` & Sandbox Resilience

Multi-agent hosts frequently run agent shell commands inside a filesystem sandbox where `$HOME` is read-only or symlink escapes outside the profile directory are blocked. `research-outliner` accounts for both constraints:

### Project-local fallback discovery (`sessions::find`)

When T3 supplies a thread ID, only that thread can resume or close its session. Native
aliases still support hooks with no thread ID. Plain `off` closes the conversation on
all discoverable graphs in the workspace. Use `off --graph <path>` to close just one.

1. Resolve the current project first. Only accept pointers within that scope or an explicit binding for this working directory and conversation. A Git subdirectory can discover the root graph without crossing a repository boundary.
2. Project-local discovery works with an empty cache or read-only home. The session lookup proceeds as follows.
   - Scans `caller.roots` (`cwd` and Antigravity's `workspacePaths`) for `graph.jsonl` files declaring `research-graph/v3`, bounded to `MAX_DEPTH = 3`, `MAX_DIRS = 300`, `MAX_ENTRIES = 1,000`, skipping heavy build/data directories (`node_modules`, `__pycache__`, `venv`, `.venv`, `site-packages`, `target`, `dist`, `build`, `data`, `runs`).
   - Looks up `.graph/sessions/<key>.jsonl` and `.graph/natives/<encoded-native>.key` aliases, ignores `off` and mode-off write-only logs, ranks active `on` above `ended` by latest `on`/`joined` timestamp, and refuses ambiguous ties across distinct graphs.
3. Explicit `rgraph off --graph <path>` checks the target and conversation binding. A shared store accepts the session copied from the original checkout even after that checkout disappears.
4. For hosts or delegated subagents that prefer typed tool schemas over shell CLI commands, the same static binary also exposes an opt-in stdio MCP server (`rgraph mcp`) requiring explicit absolute `graph` or unambiguous `project_dir` paths on every request so multi-worktree/multi-session hosts never misattribute reads or writes.

### Symlink vs. atomic copy in `rgraph setup --apply`

```text
~/.gemini/config/plugins/research                           ──symlink──▶  ~/.claude/plugins/marketplaces/rgraph/plugin
~/.t3/userdata/providers/antigravity/<profile>/
  config/plugins/research                                   ──atomic copy── (sandbox-safe, no symlink into ~/.claude)
```

- **Standalone Antigravity (`~/.gemini`):** Symlinked to Claude Code's marketplace checkout, so updating the marketplace updates Antigravity automatically.
- **T3 Code Antigravity profiles:** T3's sandbox prevents Antigravity commands from following symlinks into `~/.claude/`. `rgraph setup --apply` therefore installs a full directory copy via atomic swap (`.research.new-<pid>` → `rename()` → remove `.research.old-<pid>`).
- **Safe updates:** `rgraph setup` compares trees byte-for-byte (`same_tree`) and parses `.antigravity-plugin/plugin.json` versions. It flags stale copies or legacy symlinks for `--apply` replacement, refuses to downgrade a newer copy, and leaves any unrelated plugin named `research` untouched.

## 5. Zero-Runtime-Dependency Packaging

Research code frequently runs on remote Linux GPU servers with heterogeneous Python/Node setups and glibc versions ranging from `2.31` (Ubuntu 20.04) to `2.39` (Ubuntu 24.04).

- `plugin/bin/rgraph` is a tiny POSIX `sh` dispatcher inspecting `uname -s` and `uname -m`:
  - `Darwin` + `arm64` → `plugin/bin/darwin-arm64/rgraph`
  - `Linux` + `x86_64` → `plugin/bin/linux-x86_64/rgraph` (statically linked with `x86_64-unknown-linux-musl` via `rust-lld`)
- `scripts/build` cross-compiles both release binaries from macOS and records a source tree hash in `plugin/bin/FINGERPRINT`. `tests/test_build.py` fails CI if Rust sources in `rgraph/` ever get ahead of the committed binaries.
- Because `rgraph/` and `assets/` sit outside `plugin/`, installing the plugin copies only the manifests, hooks, rules, four skills, and prebuilt binaries — zero Rust toolchain, Python, or Node dependencies at runtime.

---

See also: [Architecture & Lifecycle Mechanics](architecture.md) · [Graph Model & Epistemic Principles](graph-model.md)
