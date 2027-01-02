# Changelog

All notable changes to the `research` plugin and `rgraph` CLI are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.3] - 2027-01-02

### Added

- A write that links new contrary evidence to a `supported` claim now says so once, with the
  evidence counts and the command that changes the status. This covers `outcome`, `set` and
  `apply`. Writes that set the claim's status themselves stay quiet.

### Changed

- While research mode is on, `check` lists advisories on records written since the latest prompt
  last, just above the verdict. Older advisories come first and can no longer fold newer ones away.

### Fixed

- `--continues`, `--follows`, `--from` and space-separated `--uses` values now point to the
  correct `--uses` form. `add --help` describes the option.
- Refusing a `done` work without an outcome now names the steps that record one.

## [0.1.2] - 2026-12-31

### Added

- Decision writes accept `--because`, `--reason` and `--rationale` as aliases for `--why`.
  Unknown options suggest a close match from the current command when unambiguous.
- Graph writes print a `[saved]` receipt. Restored sessions explain how to verify writes
  without masking a failure behind a successful check.

### Fixed

- `check --ids` now fails for missing or empty IDs and checks every supplied list.
- Missing decision reasons now identify the required CLI option and JSON field.

## [0.1.1] - 2026-12-29

### Fixed

- Reusing a native session ID no longer opens or closes a different T3 thread. Plain
  `off` closes the current conversation across discoverable graphs in the workspace.
- Inaccessible shared storage cannot silently revive an old checkout session. An unreadable
  queue reports an unknown count, and flushing keeps the selected question intact.
- Resume checks the checkout and code revision. Visual summaries distinguish the original
  measurement from later text corrections.
- Mistyping `--show` now gives a copyable `--shows` example with the correct delimiter.

## [0.1.0] - 2026-12-27

The agent now carries research decisions and evidence across context resets and can share
one local graph across linked Git worktrees. Existing `research-graph/v3` files need no migration.

### Added

- `rgraph workspace share` enables shared memory explicitly. `status`, `import`, `export` and
  `flush` let the agent check pending writes and exchange checkout snapshots. Flush and verify
  pending work before deleting a checkout.
- Git-backed outcomes can include a unique identifier, commit, branch, worktree identifier and
  dirty-state flag. The visual skills use this information to distinguish earlier results from
  current code.
- `rgraph apply --maintenance` and MCP `maintenance: true` keep backlog edits from changing focus.
  Review reminders name specific outcome versions and back off when ignored.
- `show` traces supporting and contrary evidence, decisions and replacements. `where` includes
  recent changes and next criteria. `research-explain` can focus on a mechanism, comparison,
  diagnosis or rationale.

### Changed

- Compaction and handoffs restore the active question, user decisions and relevant evidence.
  A recent same-agent resume can use a shorter reminder when the graph is unchanged.
- The agent reviews new results during the conversation. Explicit `--covers` references and
  partial positions leave unseen results open. Import checks the original fingerprint before
  promoting a draft and keeps a backup when replacing a graph.

### Fixed

- Project discovery checks conversation pointers against the current workspace. Returning agents
  recover their context even when another agent has already seen the same prompt.
- A read-only session log no longer suppresses available hook context. Damaged graphs block
  normal summaries. Moving a graph with its journal preserves request deduplication.
- Same-day and backdated results recorded after a review remain visible as unreviewed.
  Review hints reject cross-branch coverage and avoid acknowledging later amendments.

## [0.0.9] - 2026-12-24

Prompts after a write now name the next command. The schema is unchanged (`research-graph/v3`).

### Added

- **Prompt for a Work that starts without `expect`**: `add work --status running`, `set --status running` and `apply` print the command that records a criterion before the result is known. Nothing is blocked.
- **Notice that a review is open again**: when `outcome --amend` or `apply` rewords an outcome that the current position had reviewed, the output says so and prints the `--hold` command.

### Changed

- **Prompt for an outcome that bears on no Claim**: `outcome` and `apply` now print it for every such outcome, with commands that already hold the Question and outcome ids. One adds a Claim that the outcome supports. One adds a refuted Claim for an idea that did not work, which `rgraph scope` then lists under `기각된 주장`. One links an existing Claim. In 0.0.8 the prompt printed nothing when no Claim resembled the outcome, and it never named the command for a new Claim.
- **Rules**: when a failed outcome has no Claim to weaken, add one.
- **`check` on a reworded outcome**: it now says that a reviewed outcome changed after its review, instead of asking for a new position. It also reports a reworded outcome that is older than the position, which only `scope` listed before. The other views mark that Question `[낡음]`, and the closing reminders of `where` name the change.
- **Length advice for an outcome**: it asks you to keep the verdict, the labels and the comparison baseline, and to move other numbers to `--detail`.
- **`rgraph set` usage**: the usage line, which every refused option prints, now shows `--ref` and `--uses` next to `--rm-ref` and `--rm-uses`.

### Removed

- **Claims offered by shared words**: the guesses were often unrelated, and missed a Claim written in another language than the outcome. Live Claims that the Work names in `uses` are still listed.

## [0.0.8] - 2026-12-22

A conversation now thinks inside one branch: it sees that branch as a line of experiments, the dead ends beside it and what is linked to it, not every other branch's results. The schema is unchanged (`research-graph/v3`).

### Added

- **Lines of experiments**: a Work names what led to it in `uses` (an earlier Work, Claim or Decision). The rules ask for it when a Work starts, next to `need` and `expect`. `rgraph scope` shows the newest Work and the Works it came from under `실험 흐름`, and every other tried Work under `최근 결과` with `← <what it names>`, including Works dropped before any outcome.
- **Prompt for a Work that names nothing**: `add work` and `apply` list the five most recent Works of the Question and the command to link one. Nothing is blocked.
- **Prompt for an outcome that bears on no Claim**: `outcome` and `apply` offer the Claims its Work names in `uses`, else up to three Claims of the same Question that share at least two words with it. They print nothing when none fit. `apply` judges links after the whole batch, shows two prompts and a count, and stays silent on `--dry-run`.
- **Taking a wrong link back**: `rgraph outcome <work> --amend N --unlink <claim>` (with `--supports`/`--weakens` it flips the direction) and `rgraph set <id> --rm-uses <id>`; `apply` gains `unlink` on `outcome_amend` and `remove_uses` on `set`.
- **Branch choice**: `rgraph on` and hook re-injection without a chosen branch print the open questions, how to pick one, and which branches moved last. The start skill says when to pick, ask, or propose a child question.

### Changed

- **`rgraph scope`** also shows the last five earlier positions, the outcomes the position has not taken in yet, the newest supporting and weakening outcome under each Claim, `엇갈림` on a held Claim that an outcome weakens (listed first), and the linked records of other branches (newest first, a Work by its newest outcome). Omitted rows point to the paged `rgraph find`. Ancestor questions are named without their positions, which carried other branches' results.
- **`rgraph brief <q>`** prints the same view as `rgraph scope <q>`; the separate decision briefing is gone. `rgraph brief` alone still shows the whole project.
- **`rgraph on` and hook re-injection give the room to the branch**: once a branch is chosen they print the short rules (`rgraph rules` prints them in full) and a map of at most 1,200 bytes, so its running Work, line of experiments, dead ends and Claims fit. After compaction the branch in focus takes the room it needs first, and other branches of the conversation that do not fit are named. `rgraph on --no-rules <q>` prints as much as `rgraph scope <q>`.
- **The map in `on` and hooks lists questions only**, without other branches' positions, and shortens wording before it drops an open question. `rgraph outline` and `rgraph brief` still show positions.
- **Rules**: read within the branch, check other branches once before running a new experiment, link failures to the Claim they weaken, and do not pipe output through `head`/`tail`. The short rules now list the valid statuses.

### Fixed

- Looking up a record before choosing a branch no longer makes its Question the conversation's focus after compaction, nor brings in other conversations' changes to that Question.

## [0.0.7] - 2026-12-19

Focused on reading long graphs page by page, editing wording without stacking history, a single path contract for figures and refs, and keeping `covers` from growing with every position.

### Added

- **`rgraph find --offset N` paging**: Skips the first `N` matches (`N` ≥ 0; negative or non-integer values exit 1). `--json` now reports `total`, `offset`, `limit`, `shown`, `omitted` (`total − (offset + shown)`), `next_offset` (`null` on the last page) and `graph_hash` (the first 12 hex of the SHA-1 of the exact graph bytes read), so a caller can page without gaps and notice a write between pages. Text output keeps its first-page header, names the next page in its footer (`--offset {offset + rendered}`, following what fit the 9 KB budget rather than `--limit`), and explains an offset past the end (exit 0, no results). MCP `rgraph_find` accepts `offset` (integer ≥ 0; `null`, negative and non-integer values are refused).
- **`rgraph position <q> --amend <N|latest> "…"`**: Rewrites only the wording of position `#N` in place. `at`, `ts`, `reviewed_*` and `covers` are kept, the old wording is archived in `detail` (`[at position #N 원문] …`) unless `--no-keep-detail`, and an amendment never counts as a review, so unreviewed outcomes stay pending. `latest` needs `--expect-hash` (≥ 4 hex of the `[hash8]` that `rgraph show <q> --full` prints) when the Question has more than one position; `--hold`, `--covers` and `--at` are refused with it. `rgraph apply` and MCP `rgraph_apply` gain the matching `position_amend` op (`question`, `target`, `text`, `expect_hash`, `no_keep_detail`).
- **`rgraph set <id> --rm-ref P`** (repeatable, `set` only): Removes one exact `ref` entry (no comma split, no partial match); a value that is not there exits 1, writes nothing and lists up to 8 current refs. Removals run before `--ref` additions, so `--rm-ref "a,b" --ref "a,b"` splits a comma-joined entry. `rgraph apply` `set` gains `remove_ref` (a non-empty array of non-empty strings).
- **CLI hints** for `rgraph question|claim|work|decision` (→ `rgraph add <kind>`), `rgraph decide` (→ `rgraph add decision`), `add` positional title/text (→ `--title "…" --text "…"`), `add --q` (→ `--under`), `add --hypothesis` (→ `--text`), `add`/`set`/`outcome --refs` (→ `--ref`), `find --type`/`--record-type` (→ `--kind`), `find --page`/`--skip` (→ `--offset`), `find --full` (→ `--json` / `rgraph show <id> --full`), and `set --remove-ref`/`--replace-ref`/`--clear-ref` (→ `--rm-ref`).

### Changed

- **`find --limit` above 200 is now an error** (exit 1, pointing to `--offset`) instead of being silently clamped to 200. `find --status` is validated case-insensitively against the statuses of the selected kinds (all kinds when `--kind` is omitted), so `--kind work --status open` exits 1 and lists the valid values.
- **Compact `covers` on write**: Every write that touches a Question's positions (`position`, `position --hold`, `position --amend`, `apply` `position`/`position_amend`) keeps the full snapshot only on the latest position and stores in each earlier one just the entries it newly reviewed (an outcome first seen, or seen again with a different hash). Readers use only the latest position's `covers`, so the unreviewed set is unchanged and v0.0.6 graphs stay valid; compaction is idempotent and adds no new fields.
- **`rgraph show` positions** now read `position #N [hash8]: at | text [검토: …]`: numbers stay absolute when older positions are elided, the review note lists only what that position newly reviewed (newest outcome first, at most 4 plus `외 N건`, without `@hash8`), and `--full` shows every entry with its hash.
- **`shows` and `ref` paths are project-root-relative** (the graph folder's parent). `outcome`, `outcome --amend` and `apply` `outcome`/`outcome_amend` rewrite a legacy graph-folder-relative `shows` path to its root-relative form, with a `참고:` note, only when the file exists under the graph folder and not already at the root; absolute, `~`, URL, missing and project-escaping paths are kept as written. Rules, help, `apply --schema`, the import guide and `docs/graph-model.md` document the reader contract (`<root>/<path>` first, then `<graph_dir>/<path>`).
- **Claim advisories name the command to run**: `check` and write warnings for an `open` Claim with linked evidence now end with the exact `rgraph set <id> --status …` command, and the folded summary appends the generic form. Linking evidence still never changes a Claim's status (`set --help` says so).
- **Comma-joined `ref` advisory** now suggests `rgraph set <id> --rm-ref "<value>" --ref "<value>"`, and the long-position advisory suggests `position --amend <N>` instead of adding another position.

### Fixed

- **Antigravity write-gap pulse starvation**: Passive 2-hour / 15-turn CLI syntax refreshes and 8-hour rules refreshes no longer increment or reset the write-gap backoff counter (`sessions::write_gap` tracks only nudges that actually delivered the write-gap reminder, treating legacy `v0.0.6` `syntax: true` / `rules: true` log rows as non-gap refreshes). When a write-gap reminder coincides with a syntax or rules refresh, both the recording directive and the refresh are delivered together, and `현재 상태` now names up to three stuck `running` Work IDs with zero outcomes.

## [0.0.6] - 2026-12-14

Comprehensive release combining storage/integrity hardening, decision-oriented reading (`brief` + `find` + sessionless `where` `frontier`), atomic batch transactions (`rgraph apply` + optional `rgraph mcp`), and backward-compatible provenance fields on `research-graph/v3`.

### Added

- **Deterministic graph search (`rgraph find`)**: Pure read-only search and filtering across `graph.jsonl` by multi-token query, `--kind`, `--status`, `--under` (subtree + `was` alias resolution), `--ref` (paths and `shows`), `--since`/`--until`, `--limit`, and `--json`, removing the need for agents or reviewers to parse raw JSONL with ad-hoc scripts.
- **Atomic transactional batch writes (`rgraph apply`)**: Single-lock declarative JSON batch engine (`add`, `outcome`, `outcome_amend`, `set`, `position`) with `--schema`, pure read-only `--dry-run` (zero `.graph/` writes), strict 12-hex `expect_hash` conflict checking, two-phase WAL `request_id` idempotency (`.graph/applied.jsonl` with per-graph scoping, payload-hash verification, `RLIMIT_FSIZE` pre-flight budget checks, `SIGXFSZ` handling, and `UF_APPEND` append-only compatibility), cross-record validation, and all-or-nothing rollback (zero bytes written on error).
- **Optional built-in stdio MCP server (`rgraph mcp`)**: Zero-dependency JSON-RPC 2.0 stdio subcommand inside the existing static binary exposing three schema-pinned tools (`rgraph_brief`, `rgraph_find`, `rgraph_apply`) backed directly by the shared Rust engine with strict JSON-RPC 2.0 request/ID/parameter validation and per-request absolute graph path and session isolation (opt-in; zero idle prompt overhead on non-research chats).
- **Lock-protected draft promotion (`rgraph switch`)**: Replaces racy shell `mv` in `research-import` with an atomic `.graph/lock`-serialized switch (canonicalizing cross-directory and dangling `.graph` symlinks to avoid `EEXIST` or self-deadlock), rejecting hard-link/same-file collisions on `draft` or `--backup`, validating the draft (`ensure_clean` + zero hard violations + non-empty records), enforcing `--expect-hash <12-hex|none>` against concurrent modifications, writing optional `--backup` atomically, and pairing with the 12-hex SHA-1 fingerprint (`지문`) now printed by `rgraph survey`.
- **Backward-compatible provenance fields (additive on `research-graph/v3`)**:
  - **Stable outcome IDs (`id`, e.g. `o1`, `o2`)**: Automatically assigned on new outcomes, addressable in `--amend`, `--supported-by w#oN` / `--weakened-by w#oN`, and cited in `brief`/`find`/`show`.
  - **Low-cost position confirmation (`rgraph position <q> --hold [--covers w#oN]`)**: Records `reviewed_at`, `reviewed_ts`, and hash-stamped outcome refs (`covers`) in place on the latest `position`, clearing staleness for covered outcomes without duplicating position prose while keeping uncovered or amended outcomes pending.
  - **Intra-day timestamps (`ts`)**: Recorded alongside `YYYY-MM-DD` dates on new records, positions, and outcomes for accurate intra-day ordering and unreviewed outcome tracking.
  - **Post-outcome `expect` immutability**: `rgraph set --expect` and `apply` now refuse overwriting a `Work`'s pre-registered `expect` once outcomes exist.
- **Sessionless `where` project frontier (`frontier`)**: `rgraph where --json` and `rgraph where` now surface active open leaf frontier branches in a separate `frontier` field when `session` is `null`, preserving `focus: []` for conversation ownership semantics.
- **Antigravity lightweight syntax refresh**: Splits Antigravity's periodic hook refresh into a compact ~450 B CLI quick-reference refresh (~2h or 15 turns) and the existing 8h full rules+map refresh to reduce long-session CLI amnesia without 9 KB map spam.

### Changed

- **Decision-oriented `rgraph brief [question]`**: Targeted `brief <q>` now renders a decision briefing separating recorded `Claim` status from `(supports / weakens)` counts and exact `work#outcome` citations, surfacing unreviewed direct outcomes, same-day ordering ambiguity notices, refuted approaches, next `expect` criteria, and pending decisions—and halts with a clear `rgraph check` directive if the graph contains corrupt lines, duplicate IDs, or Question cycles.
- **Actionable CLI amnesia hints & parent-review nudge**: Unrecognized subcommands (`edit`, `update`, `link`, `list`, `search`, `query`, `log`, `status`, `batch`) and common mistyped flags (`outcome --status`/`--text`, `add --id`/`--parent`/`--summary`/`--log`, `position --text`) now print exact replacement commands; `outcome --done` (and `set --status done`) emits a non-coercive 1-line prompt pointing to `position --hold` or `position "…"`; `--at` help explicitly documents the local-today default.
- **Skill reading & scope output safety**: Updated `plugin/rules/AGENTS.md` to read `SKILL.md` with the file-reading tool instead of shell `cat` (preventing ~9.8 KB truncation of long skills), tightened default `SCOPE_BUDGET` to `8,800 B`, and updated `rules.md`/`rules_compact.md` with `find`, `apply`, `position --hold`, and `&&` command chaining.

### Fixed

- **Unicode line separators (`U+2028`, `U+2029`, `U+0085`) splitting JSONL records**: JSONL parsing now splits only on physical LF/CRLF (`split_jsonl_lines`) and serialization escapes these separators cleanly, preventing valid text from breaking `check` and `ensure_clean`.
- **Silent drop of malformed nested fields**: Invalid JSON types inside `positions`, `outcomes`, `bears`, `shows`, `replaces`, `uses`, `was`, `ref`, or `on` are now recorded in `bad_lines`, failing `check` and blocking `ensure_clean` mutations instead of disappearing on save.
- **Concurrent `init` TOCTOU overwrite race**: `rgraph init` now re-checks target file existence after acquiring `.graph/lock`.
- **`splice --expect-hash ""` and prefix bypass**: Explicit empty strings and non-12-hex fingerprints are now rejected before modifying the draft.
- **Read-only `$HOME` multi-graph selection**: `sessions::find` now collects all candidate graphs under workspace roots, ignores `off` and mode-off write-only logs, ranks active `on` over `ended` by latest `on`/`joined` timestamp, and refuses ambiguous ties across distinct graphs.
- **Cross-branch evidence linking hijacking `primary_focus`**: Multi-ID writes (`add claim --supported-by <work>`, `set claim --supported-by <work>`, `apply`) now record the primary target so `session_focus` never jumps to an evidence Work's branch while peer change notifications still fire for every modified ID.
- **Empty evidence flags silently ignored**: `--supported-by ""`, `--weakened-by ",,"`, `--supports ""`, and `--weakens ""` now fail before writing instead of distorting Claim status inference.
- **`on` / `brief` 9,000 B stdout cap breaches**: Accounted for trailing newline (`ON_BUDGET - 1`), truncated long query echoes in notes, bounded `on --no-rules`, fixed `fit()` Pass 4 suffix overflow, and applied a unified final byte-budget joiner.
- **Multi-hop `Question` `under` cycles passing `check`**: `check` and write validation now detect cyclic `under` chains (across `was` aliases) and `outline` flags unrooted cyclic questions.
- **`was` alias omission in focused `where`**: `where_cmd` now resolves record homes via `g.home()` instead of raw `under` strings.
- **Direct-outcome stale warnings wrongly folded onto a child's newer date**: Separated `StaleReason::Direct` from `StaleReason::Ancestor` so direct stale warnings retain their own date and never fold onto descendant warnings.
- **Omitted refs/refuted claims in `brief` pointing to wrong branch**: Follow-up commands now target the actual owning branch when single-branch or `rgraph find` when multi-branch.
- **Hook change-alert omitted-count loss**: `hooks::changes` now computes omitted counts from the original total while reserving footer bytes under `CHANGES_BUDGET`.
- **`where --json --compact` silently dropping newest `pending` Decision**: Sorted `pending_decisions` and `project_pending` newest-first and added `project_pending_omitted` telemetry.
- **`rgraph off --graph <path>` turning off a sibling graph**: Explicit `--graph` now requires the file to exist and match the session log's latest `on.graph` canonical path.

## [0.0.5] - 2026-12-11

Focused on CLI boundary safety, Claim evidence-to-status consistency, bounded `rgraph show` history output, and single-source help/rules rendering.

### Added

- **Advisory warnings for `open` Claims with linked evidence**: `rgraph check` (grouped cleanly at ≥5 records unless `--all`, and surfaced on scoped `rgraph check --ids <id> --all`) and write commands (`add`, `set`, `outcome`, and `outcome --amend`, including text-only amendments) now warn when an `open` Claim already has `supports`/`weakens` `bears` pointing to it.
- **Duplicate `was` alias validation**: `rgraph check` and write validation now reject records whose `was` alias collides with another record's `id` or `was` entry.

### Changed

- **Automatic `Claim` status inference on `rgraph add claim`**: Omitting `--status` when linking single-direction evidence (`--supported-by` or `--weakened-by`) infers `supported` or `weakened` directly from the resolved graph (`supports_weakens`); mixed evidence stays `open` with an advisory warning.
- **Bounded default history in `rgraph show`**: Default `rgraph show` now displays the latest 6 `positions` and 6 `outcomes` (and limits outcome-derived `이어진 기록:` links to the visible window) while preserving real 1-based `#N` numbers and `[hash]` tags; `rgraph show --full` renders the full history and linked records.
- **Single-source status & `--shows` guidance**: `add --help`, `set --help`, `rgraph rules`, `rules_compact`, and `--shows` parse errors now render valid per-kind statuses and `<supports|weakens|context>` directions directly from `graph::KINDS` and `graph::SHOWS_DIRECTIONS`, and `--amend` help/errors point to `rgraph show --full`.

### Fixed

- **Empty `--amend ""` and `--expect-hash ""` silently treated as omitted**: Explicit empty values on `--amend` or `--expect-hash` now exit 1 without touching `graph.jsonl`, preventing unchecked overwrites when a caller extracts an empty hash from folded `show` output.
- **Subcommand parse errors printing top-level usage & swallowed flags**: Unrecognized arguments on subcommands now print that subcommand's own usage instead of `TOP_USAGE`, and missing option values followed by another `--flag` or `-h` token are rejected without storing the flag as data (while preserving `--opt=--literal`, negative numeric values, and quoted multi-word flag strings).
- **Late or misleading `--shows` validation**: Invalid `--shows` values (including bare paths and 2-part `path|caption` inputs missing `dir`) now fail immediately at CLI parse time with the canonical `<supports|weakens|context>|<경로>|<설명>` format.
- **No-outcome recovery hint on newly added Claims**: When `--supported-by`/`--weakened-by` targets a `Work` with no outcomes yet, the error hint now advises recording the outcome first before re-linking, so the suggested command succeeds for both `add` and `set`.

## [0.0.4] - 2026-12-10

Focused on CLI ergonomics, combined stdout budgeting for `rgraph on`/`brief`, atomic claim-to-work evidence linking, and cleaner staleness/budget signals on deep multi-day graphs.

### Added

- **Direct `Claim` evidence flags (`--supported-by` / `--weakened-by`)**: `rgraph add claim` and `rgraph set <claim>` now accept repeatable/comma-separated `--supported-by <work-id>` and `--weakened-by <work-id>` options that atomically attach `supports`/`weakens` `bears` edges onto each referenced `Work`'s latest outcome, validate both records before saving, and log all modified IDs together.
- **Actionable CLI error & warning hints**: Passing unrecognized `--bears`, `--supports`, or `--weakens` flags to `rgraph add` or `rgraph set` now prints a direct hint pointing to `--supported-by`/`--weakened-by` and `rgraph outcome --amend`, and writing an unlinked `supported`/`weakened`/`refuted` claim emits a concrete follow-up command hint.
- **Advisory check for comma-joined `ref` entries**: `rgraph check` now warns when a stored `ref` value looks like multiple paths joined with commas (grouped cleanly unless `--all`).

### Changed

- **Combined `9,000 B` stdout budget for `rgraph on` and `rgraph brief` (`ON_BUDGET`)**:
  - Updated `rgraph/rules.md` to declare `CLI={rgraph}` once (reducing `{rgraph}` expansions from 11 down to 3, saving >1 KB under long plugin installation paths).
  - `cmd_on` and `cmd_brief` now dynamically budget `rules` + `outline` + `scope`/`project_brief` + active peers strictly within `9,000 B` so long provider paths and mature branches never trigger shell middle-truncation.
- **Cleaner budget shrinking in `fit()` & `rgraph brief`**:
  - Added a fair floor-reduction pass (`keep > 1 → 1`) before draining any protected section to zero, so tight multi-focus budgets preserve at least one live row in core sections (`최근 결과`, `최근 결정`) instead of starving them behind multi-item higher-priority sections.
  - Collapsed zero-item omitted sections into a single grouped `생략됨:` footer line (never emitting orphan `### Heading` blocks with 0 bullets) and interpolated the actual active frontier ID (`rgraph scope <id>`) in `project_brief` instead of a literal `<질문>` placeholder.
- **7-day ancestor staleness grace (`effective_stale_date`)**: Direct `Work` outcomes still mark their parent `Question` stale immediately (`>= 1` day), while indirect ancestor `Question`s receive a 7-day grace window in `check`, `outline`, `scope`, `where`, and hooks—paired with updated rule #5 guidance in `rules.md`/`rules_compact.md` to prevent daily copy-paste `position` bloat up deep question trees.
- **Broader Antigravity skill-picker trigger rule**: Updated `plugin/rules/AGENTS.md` to recognize unquoted standalone `$research-*` tokens placed at either the start or end of a user message.

### Fixed

- **Comma-separated `--ref a,b,c` stored as one broken path**: Unified `--ref` handling across `add`, `set`, and `outcome` (`push_refs`) to split comma-joined path lists into distinct deduplicated `ref` entries, while preserving any literal file on disk whose filename genuinely contains a comma.

## [0.0.3] - 2026-12-09

Focused on visual-skill user experience (`research-where` and `research-explain`) and reliable, truncation-free `rgraph where` snapshots on mature multi-week graphs.

### Added

- **Epistemic context in `rgraph where --json`**: Added separate `refuted_claims` (up to 2 non-replaced refuted dead-ends in scope, keeping `key_claims` live-only) and `recent_decisions` (up to 2 `made` decisions with `why` rationale), trimmed early before core milestones/focus evidence under tight budgets so `research-explain` gets failure history and pivot rationale in a single call.
- **Complete omitted telemetry**: Added `path_omitted` and `pending_omitted` alongside dynamically derived `siblings_omitted` and `children_omitted` counts so `+k` chips and `…` breadcrumbs stay accurate after trimming.

### Changed

- **Clearer, concrete `research-explain` storyboards (`No Naked Metaphors`)**:
  - Replaced abstract Rule 3 examples with domain-neutral action translations and added an explicit `No Naked Metaphors` rule requiring every metaphorical nickname to pair inline with its concrete physical/implementation operation.
  - Added a compact 1-line mechanism spec (`무엇을 · 언제 · 누가 정함`) to STEP 3 cards, tightened card counts (STEP 2 ≤ 2, STEP 3 ≤ 3) and normal desktop height (`~1350px`, `<1600px`), added theme-independent visual distinction (`--info` dashed/outline vs. `--accent` solid fill + `--foreground` badge labels), and wired `refuted_claims`, `recent_decisions`, and `rgraph brief` into Rule 2.
- **Grounded, scannable `research-where` compasses**:
  - Simplified KPI grounding so KPI values come strictly from recorded `focus[].running/recent_done[].outcomes[]` or `key_claims` counts—never from `milestones[].summary` (stepper-only) or `…`-truncated strings.
  - Aligned non-focus sibling card instructions with compact sibling slimming, documented `path_omitted`, `pending_omitted`, and title-only fallback when a milestone `summary` is trimmed, and instructed both visual skills to read per-invocation redirect files (`where-<short>.json`) with the file-reading tool instead of shell `cat`.
- **`rgraph where --json --compact` tightened to `9,000 B` (matching `HOOK_BUDGET`)**:
  - Slimmed focused compact projections (stubbed intermediate ancestors, non-focused roots, and child questions; dropped redundant `under`/`under_title`/`at` on `focus[0]` works and duplicate `project_pending` entries; preserved `ref` paths on `focus[0]` works).
  - Replaced 6-pass ad-hoc trimming with a single value-ordered trim ladder (`MilestoneTrim`, `TrimOutcome`) that trims surplus milestones to a status-balanced floor (1 latest `done`, up to 2 newest `running`, 1 next `planned`) before touching siblings, pending decisions, overlapping peers, or focus works.
  - In both `--json` and `--json --compact`, the focused root is pinned at `roots[0]` before any root truncation, active works rank by `(in_session, latest_date, line)` before chronological display, and many-root graphs trim in O(R log R) time.

### Fixed

- **Live `running` & `planned` milestones silently dropped under compact budget**: Replaced tail-`pop()` trimming on `milestones` with priority-aware status-balanced trimming so active `running`, next `planned`, and newest `done` works survive together.
- **Newest / `in_session` active works displaced by older works**: Unified selection and trimming priority on `(in_session, latest_date, line)` for both `focus[0]` works and `milestones`, so recently updated or `in_session` works are never dropped ahead of older inactive runs.
- **`rgraph where` text mode hiding `running` works**: Selected `running` and `planned` works separately under `FOCUS_WORK_CAP` so newer `planned` items can no longer displace live `running` works.
- **Hard byte caps exceeded on deep paths or oversized labels/IDs**: Bounded `graph.project` upfront, added ancestor elision and oversized-title shrinking in emergency trimming, and introduced a bounded fallback response preserving consumer keys (`focus`, `roots`, `milestones`, `wrap`) strictly within `9,000 B` (compact) and `20,000 B` (full).
- **Open grandchildren leaking from `parked` branches**: Replaced flat `descendants()` filtering with open-only BFS (`open_subtree_questions`) so an `open` grandchild under a `parked` intermediate question no longer leaks into focus milestones or claims, while explicit focus on a non-open question continues to work.
- **Full-mode `milestone.summary` preservation**: Restricted `done` milestone `summary` stripping to compact emergency trimming so full `--json` keeps `summary` on every retained milestone.
- **Date-relative `tests/test_survey.py`**: Made the fixture's running-work date relative to today so the test suite stays deterministic across calendar dates.

## [0.0.2] - 2026-12-09

Focused on start-time context ergonomics, mature-branch legibility, autonomous-loop hook continuity, and read-only graph access.

### Added

- **Read-only project digest (`rgraph brief [query]`)**: Pure read-only CLI digest (zero session writes or `.graph/` side effects) returning the question outline, Active Frontier spotlight, pending decisions, running/planned works, recent outcomes & decisions, newest `ref` paths, refuted dead-ends, and active peer sessions—preventing read-only, presentation, or forked sessions from reading raw multi-hundred-KB `graph.jsonl` files. Added read-only guidance in `plugin/rules/AGENTS.md` for Antigravity.
- **Open-branch operational brief & Active Frontier spotlight on bare `rgraph on`**: Starting research mode without arguments now automatically surfaces the Active Frontier question (ranked by newest direct activity with a fresh `running` tie-breaker), pending decisions, running/planned works, recent outcomes & made decisions, key `ref` files, refuted claims, and active peer sessions. Re-running bare `rgraph on` in a session with prior focus restores that branch's scope consistently.
- **Lightweight focus switching (`rgraph on --no-rules <id>`)**: Updates persistent session focus and renders only the target branch's `scope` + peer sessions without repeating the full rules and outline.
- **Compact hook rules (`rgraph/rules_compact.md`)**: Single `CLI=` path binding (~1.8 KB expanded vs. ~4.3 KB full rules) used inside lifecycle hooks (`HOOK_BUDGET = 9,000 B`), freeing ~7 KB for real graph context on compaction, resume, agent handover, and Antigravity periodic refreshes.
- **Architecture & design documentation (`docs/`)**: Added [`docs/architecture.md`](docs/architecture.md), [`docs/graph-model.md`](docs/graph-model.md), and [`docs/multi-agent.md`](docs/multi-agent.md), alongside a refreshed thesis-first `README.md` with editorial visuals.

### Changed

- **Safer, boundary-aware `research-start` skill & target matching**:
  - Removed unquoted `$ARGUMENTS` interpolation from the `research-start` shell preprocessing command (`!` now runs bare `rgraph on`, keeping free-form user prose out of the shell and eliminating quote/glob/redirection/`-` flag pitfalls).
  - Hardened `resolve_start_target` so only exact record IDs, `was` aliases, or exact full question titles lock persistent `on.question` focus; prose suggestions require identifier/whitespace boundaries and never falsely lock onto unrelated words.
  - Updated `research-start` response flow: concise 5–8 line orientation + prompt asking what to work on next when started without a task; switches persistent focus via `rgraph on --no-rules <id>` and proceeds directly when a task is given.
- **Balanced mature-branch `scope` & graceful budget shrinking**:
  - Added `refuted` claims (`기각된 주장 (재시도 주의)`), deduplicated newest `ref` paths (`핵심 참조 파일 (ref)`), `ref` + running latest-outcome lines on `work_item`, resolved 1-line `uses` summaries, and open-subtree `pending`/`running` rollups on parent questions.
  - Rebalanced section caps/priorities (`running` ≤ 6 sorted by latest activity, `claims` ≤ 8, guaranteed `keep = 2` on recent decisions and outcomes) and replaced single-pass byte slicing in `fit()` with a 3-pass graceful shrink so multibyte Korean rows never split mid-sentence inside hook budgets.
  - Secondary focus scopes in `mode_context` require at least `1,200 B` (preventing chopped stubs) and peer sessions sort overlapping `[겹침]` sessions first with overflow counts.
- **Antigravity autonomous-loop wakeup & 8-hour mode refresh**:
  - `PreInvocation` deduplication now re-evaluates unchanged `lastUserInput` when `>= 20` minutes have elapsed since the previous `seen` (or `invocationNum == 1` after `>= 1` minute), preventing hooks and pulses from stalling during multi-hour autonomous background experiment loops.
  - Tightened Antigravity's periodic refresh from `24h` to `8h` and upgraded it from rules-only to compact rules + outline + active focus scope (strictly within `9,000 B`).

### Fixed

- **Strict `9,000 B` hook output cap**: Bounded `changes` to `2,400 B` (truncating long IDs in display lines) and enforced a single final byte clamp on assembled newcomer/pulse payloads so hooks can never exceed `HOOK_BUDGET`.
- **Same-date outcome ordering**: Added descending outcome-index tie-breakers in both `scope` and `project_brief` so newest outcomes appended on the same date appear first instead of oldest.
- **`scope --full` ref completeness**: Removed the 20-ref cap in `--full` mode and wired omitted `ref` counts into budgeted `scope` and `project_brief`.
- **Stale `running` frontier bias**: `frontier_questions` now ranks by `max_direct_date` first so an old unclosed `running` work no longer outranks recent activity on another branch.

## [0.0.1] - 2026-12-07

Initial public release of the `research` multi-harness plugin and `rgraph` Rust CLI.

### Highlights

- **Structured reasoning graph (`research-graph/v3`)**: Single git-friendly `research/graph.jsonl` with four record kinds (`Question`, `Claim`, `Work`, `Decision`), short natural-language `title` support, dated `positions`/`outcomes`, `bears`/`shows`/`uses`/`on`/`replaces` links, and unknown-field preservation.
- **Atomic, zero-dependency Rust CLI (`rgraph`)**: Ships prebuilt binaries for Apple silicon macOS (`darwin-arm64`) and static musl x86_64 Linux (`linux-x86_64`) with advisory file locking (`.graph/lock`), pre-write integrity validation (`ensure_clean`), non-fatal session logging, and CLI commands:
  - Read & inspect: `outline`, `scope [--full]`, `show [--full]`, `where [--json [--compact]]`, `rules`, `check [--all] [--ids]`, `survey`, `--version`
  - Atomic mutations: `init`, `add`, `outcome [--amend <N> --expect-hash <H> --done --detail]`, `position`, `set [--append-detail]`, `splice [--expect-hash <H>]`
  - Mode & setup: `on`, `off`, `hook`, `setup [--apply]`
- **Explicit per-conversation research mode across Claude Code, Codex, and Antigravity**:
  - Opt-in via `research-start` (`rgraph on`) with zero overhead on normal conversations.
  - Unified T3 Code thread identity (`T3CODE_THREAD_ID`) so switching agents (`Claude → Codex → Antigravity`) keeps one continuous session.
  - Read-only `$HOME` sandbox support (all essential session logs live under `<graph dir>/.graph/sessions/`).
- **Lifecycle hooks (`session-start`, `prompt`, `session-end`)**:
  - Budgeted (`≤ 9 KB`) re-injection of writing rules, question outline, and active branch scope after compaction, resume, or agent takeover.
  - Cross-conversation change notifications (in-scope edits, `uses` and `bears` cross-branch dependencies, sessionless CLI edits, and external `git pull` drift detection).
  - Exponential-backoff write-gap reminder pulse (`5 → +10 → +20` turns or `6 → 12 → 24` hours without a graph write, resetting on write) plus 24-hour periodic rules refresh on Antigravity.
- **Four explicit-invocation skills**:
  - `research-start` — Switch research mode on and orient to a question branch.
  - `research-where` — Compact single-screen visual session compass powered by `rgraph where --json --compact` (hard `11 KB` cap, `in_session` badges, grounded KPI tiles, and `.svg`/`.png` export).
  - `research-explain` — Intuitive 4-act visual method & bottleneck storyboard in plain action language with simple 2D SVGs and zero equations.
  - `research-import` — Initialize `research/graph.jsonl` from existing docs/logs/git history or catch up and tidy a live graph safely via CLI.
