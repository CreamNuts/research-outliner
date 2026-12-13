# research — development notes

This repository is a plugin marketplace holding one plugin, `research` (in `plugin/`; only that
folder is copied on install), for Claude Code, Codex and Antigravity: an explicit research mode per
conversation (the start skill: `/research:research-start` in Claude Code, `$research:research-start` in Codex, `/research-start`
in Antigravity), a CLI (`rgraph`) that reads and atomically writes a project's `research/graph.jsonl`
(schema `research-graph/v3`), hooks (`session-start`, `prompt`, `session-end`) that feed the agent
while the mode is on, and on-demand visual skills (`research-where` session compass and
`research-explain` 4-act method/status storyboard) driven by `rgraph where --json`. Claude Code and Codex read `.claude-plugin/` and `hooks/hooks.json`;
Antigravity reads `.antigravity-plugin/plugin.json`, the root `hooks.json` and `rules/AGENTS.md`
(always on; it maps the `$research-*` triggers T3's skill picker inserts to the skills). Keep the
two hooks files and the two manifests' versions in step.
Installing: `README.md`. Changelog: `CHANGELOG.md`.

- The CLI is one Rust binary per platform, so Linux hosts need no runtime install step. Its
  sources are in `rgraph/` (a Cargo package outside `plugin/`, so installs never copy them).
  `plugin/bin/rgraph` is a POSIX sh launcher that runs `plugin/bin/darwin-arm64/rgraph` or
  `plugin/bin/linux-x86_64/rgraph` (static musl, for glibc 2.31 to 2.39).
- Build: `scripts/build` on the Mac. It needs the rustup targets `aarch64-apple-darwin` and
  `x86_64-unknown-linux-musl`; `rgraph/.cargo/config.toml` links the Linux binary with `rust-lld`.
  It writes both binaries and `plugin/bin/FINGERPRINT`. Commit the binaries with the source
  change; `tests/test_build.py` fails while they are older than `rgraph/`. Delete `rgraph/target/`
  when you finish.
- Tests: `python3 -m unittest discover -s tests` (Python ≥ 3.10 on the Mac; the plugin itself
  needs no Python). They drive the CLI through `plugin/bin/rgraph`, or through the CLI that
  `RGRAPH=<path>` names. Fixtures are synthetic; never commit a real project graph, transcript or
  figure. `cargo test` in `rgraph/` covers the pure Rust helpers.
- Hooks never fail the host: any error exits 0 with at most one line, and a hook says nothing
  while the conversation's mode is off (Antigravity gets `{}`, which it reads as nothing).
- A conversation is its T3 thread (`T3CODE_THREAD_ID`) or, outside T3, one agent's session
  (`rgraph/src/conv.rs`). Hook input is parsed once per agent in `hooks.rs`; add an agent there
  and in `conv.rs`'s table, not with branches elsewhere.
- Each conversation writes only its own session log under `.graph/sessions/`; writes to
  `graph.jsonl` serialize via `flock` on `.graph/lock` and replace the file atomically (with
  `.graph/applied.jsonl` recording two-phase WAL idempotency for `rgraph apply`; `rgraph mcp`
  exposes an opt-in stdio JSON-RPC server over the same Rust engine).
- The home may be read-only (T3 runs Antigravity's commands in a sandbox): the pointers under
  `~/.research-graph` only make finding fast, and a write there that fails is skipped. What must
  hold lives in the project; a caller with no pointer finds its log beside a graph under where it
  works (`sessions::find`). Never make the mode depend on a write outside the project.
- Tests never touch the real home or a real agent config: `tests/util.py` clears every agent and T3
  variable and points HOME, CODEX_HOME, GEMINI_HOME and RGRAPH_HOME into the test's folder. Hook
  payloads in tests are shaped like each agent's (see `tests/test_agents.py`).
- Public repository hygiene: never commit internal planning/scratch notes (keep local notes under
  `docs/internal/` or local-only excluded folders), real project names, server hostnames, local
  paths, personal emails, or narrow domain-specific examples into code, skills, docs, changelogs,
  or commit messages. Keep all skill/rule examples domain-neutral and synthetic.
