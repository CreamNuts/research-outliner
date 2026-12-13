# research plugin

T3 Code's skill picker inserts `$research-start`, `$research-where`, `$research-explain`, `$research-import`, `$research:research-start`, `$research:research-where`, `$research:research-explain` or `$research:research-import`, which
Antigravity passes on as plain text. When the user's message contains one of these as an unquoted standalone token (alone, or at the start or end of the message),
read `${GEMINI_HOME:-$HOME/.gemini}/config/plugins/research/skills/<name>/SKILL.md` with your file-reading tool (never `cat` in shell, which truncates long skill files),
`<name>` being `research-start`, `research-where`, `research-explain` or `research-import`, and follow it with the rest of the message as its argument.
Research mode is switched on only by `research-start` (`/research-start`), never because the
user talks about research. When a conversation outside research mode needs read-only context from a
project's `research/graph.jsonl`, run `${GEMINI_HOME:-$HOME/.gemini}/config/plugins/research/bin/rgraph brief` (or `rgraph find <query>`)
instead of reading the raw JSONL file directly.
