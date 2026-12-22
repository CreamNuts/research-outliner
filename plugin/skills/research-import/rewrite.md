# Writing `graph.jsonl` records from a project's sources

For whoever writes records during an import: this conversation or a subagent given one branch.
The graph tracks the flow of thought (what was asked, believed, tried, found, decided), not the procedure.

## Readable prose, not log dumps or dense clauses

`outline`, `scope`, and `research-where` are read by a person and an agent scanning the thought flow in 5 seconds
without opening run logs.

- **Always give a short `title` (2–6 words, ≤ 30 chars recommended, warning > 40 chars, natural language)** on every `Question`, `Work`, `Claim`,
  and `Decision` (e.g. `"title": "겨울 산간 정확도"` for `"id": "winter-mountain-accuracy-question"`). `outline`,
  `scope`, and `research-where` lead with `title` and demote kebab-case `id` to a small secondary tag.
- **Keep `text` concise: ≤ 90 chars recommended (hard upper bound 160 chars).** Do NOT cram multiple baselines,
  comparison arms, or 3–4 constraints into one reviewer-defense sentence. Move comparison arms and experimental
  constraints into `detail` or the report linked via `ref`. `expect` is only for criteria that were registered
  before the run (see below), never a place to park a long sentence.
- **`position` and `outcome` must read as plain natural-language conclusions with 1–3 representative numbers at
  most.** Never pack internal codenames, experiment IDs, CLI flags, hypothesis lists, or dense metric tables into
  `text`, `position`, or `outcome`.
- **Bad vs Good:**
  - Bad (`text`, dense clauses & baseline list): `관측소·위성·재분석 자료를 계절·지역·고도별로 나눠 비교할 때 겨울 북부 산간에서도 관측소가 위성·재분석보다 1.5도 이내 오차를 유지하는가?`
  - Good (`text`, concise & scannable): `겨울 산간 지역에서도 관측소 데이터가 가장 정확한가?` *(비교 대상과 조건은 `detail`·`ref`에 기록)*
  - Bad (`outcome`/`position`, log dump): `run-0412(H12/H13)에서 st_mae 1.08, sat_mae 3.11, sat_mae_DJF 6.02, --snow-mask on으로 baseline 대비 개선.`
  - Good (`outcome`/`position`): `관측소 오차는 1.1도로 위성(3.1도)보다 훨씬 작았고, 겨울에는 위성 오차가 두 배로 커졌다.` *(세부 지표·가설 번호·플래그는 `ref` 실행 로그에 기록)*

## Where every word comes from

- **An `outcome` is one dated sentence with 1–3 key numbers, taken from a file.** Read the run log or the report.
  Name the file in the Work's `ref` (a path relative to the repository). If no file holds the result, leave
  `outcomes` empty (and do not mark the Work `done`) and report it. Never fabricate an unverified result.
- **A status comes from the latest evidence.** Before writing `done`, `running`, or `planned`, check run logs,
  reports, and `git log`. Notes often lag behind finished runs.
- **`expect` holds what was registered before the run, as it was registered** (a pre-registration in a run log or
  a threshold in a design doc). Never write a threshold you inferred after seeing the result.
- **A Decision with `"by": "user"` needs a source showing the user deciding:** a user message in a past
  conversation (grep for it, quote a few words in `why`), or a note that says so. Without one, omit `by`.
- **A Question's `positions`** hold dated conclusions (`{"at": "YYYY-MM-DD", "text": "..."}`), oldest first.
  **Every `open` parent question with work or answered child questions underneath it must have a `position`**
  synthesizing its branches' takeaways in 1–2 plain sentences so `outline` and `where` do not show blank
  "입장 없음" cards. Leave `positions` empty only when a question truly has no findings yet.
- **A Claim** is a belief the project actually asserted and acted on. Set its status (`open`, `supported`,
  `weakened`, `refuted`) consistent with the `bears` links on outcomes pointing to it.
- **Figures go in `shows` (inside the relevant `outcome`) only if the file exists.** Use a path relative to the
  project root (the graph folder's parent, e.g. `research/figs/err.png` or `runs/a/plot.png`), the same as `ref`,
  and add a short `caption` saying what to look at.
- When sources disagree, the later dated source wins. Note the earlier claim in `detail`.

## JSONL v3 fragment format (`research-graph/v3`)

Each fragment file (`.graph/import/<question-id>.jsonl`) contains **one UTF-8 JSON object per line** (do NOT
include a `{"schema": ...}` header line in fragments; `rgraph init` puts the schema header in `graph.draft.jsonl`
and `rgraph splice` merges fragment records into it). Keep Korean/non-ASCII text unescaped UTF-8.

### Allowed kinds & statuses

| `kind` | Allowed `status` values |
|---|---|
| `Question` | `open`, `parked`, `settled`, `dropped` |
| `Claim` | `open`, `supported`, `weakened`, `refuted` |
| `Work` | `planned`, `running`, `done`, `parked`, `dropped` |
| `Decision` | `made`, `pending`, `declined`, `reversed` |

### Record schema (one compact JSON object per line)

Common fields on every record:
- `"id"`: lowercase kebab-case (`^[a-z0-9][a-z0-9-]*$`), globally unique
- `"kind"`: `"Question" | "Claim" | "Work" | "Decision"`
- `"title"`: short natural-language headline (optional in schema, **strongly recommended**; 2–6 words, ≤ 30 chars recommended, warning > 40 chars)
- `"text"`: one plain natural-language sentence (**≤ 90 chars recommended**, ≤ 160 chars max)
- `"status"`: one of the allowed statuses for `kind`
- `"at"`: `"YYYY-MM-DD"`
- `"under"`: parent Question id (required on every record except the single root Question)
- Optional on any record: `"ref": ["path/to/log.md"]`, `"uses": ["other-record-id"]` (on a Work: the earlier Work, Claim or Decision the source says led to it; `scope` follows it to show the line of experiments), `"was": ["merged-old-id"]`,
  `"body": "..."`, `"detail": "..."` (omit empty optional fields; omit `"in"` during import)

Kind-specific fields:
- **Question**:
  - `"positions": [{"at": "YYYY-MM-DD", "text": "..."}]` (oldest first; `rgraph` also supports optional additive `"ts"`, `"reviewed_at"`, `"reviewed_ts"`, and `"covers"` provenance fields)
- **Claim**:
  - `"replaces": [{"id": "old-claim-id", "why": "왜 대체했는지 한 줄"}]` (only when replacing another Claim; `"id"` must be an existing Claim id)
- **Work**:
  - `"need"`: why this run/gate is needed (especially for `running`/`planned`)
  - `"expect"`: pre-registered expectation, comparison arms, or pass/reject criteria (only if actually pre-registered; `rgraph` blocks post-outcome edits to `expect`)
  - `"outcomes"`: list of dated results (required when `status == "done"`, keep ≤ 5 per Work; `rgraph outcome` auto-assigns stable `"id"` such as `"o1"`, `"o2"` and intra-day `"ts"`):
    ```json
    {
      "at": "2026-03-04",
      "text": "관측소 오차는 1.1도, 위성 오차는 3.1도였으며 겨울철에 위성 오차가 두 배로 커졌다.",
      "bears": [{"dir": "supports", "claim": "stations-good"}],
      "shows": [{"dir": "supports", "path": "figs/error-by-season.png", "caption": "겨울 막대에서 위성 오차가 2배로 벌어짐"}]
    }
    ```
    - `bears[].dir`: `"supports"` or `"weakens"`, `claim`: existing Claim id
    - `shows[].dir`: `"supports"`, `"weakens"`, or `"context"`
- **Decision**:
  - `"by"`: `"user"` or `"agent"` (optional; only `"user"` if evidenced)
  - `"why"`: required when `status == "made"`
  - `"on"`: `["record-id"]` — ids of the Question/Claim/Work/Decision this decision acts on (optional)

### Concrete example fragment (4 lines, one JSON object per line)

```jsonl
{"id":"source-question","kind":"Question","title":"학습 데이터 소스 선정","text":"학습용 기온 데이터로 지상 관측소와 위성 중 무엇이 더 적합한가?","status":"open","at":"2026-03-01","under":"root-question","positions":[{"at":"2026-03-04","text":"관측소 오차가 위성의 1/3 수준이고 겨울철 편향이 없어 지상 관측소를 우선 사용한다."}]}
{"id":"stations-good","kind":"Claim","title":"지상 관측소 우위","text":"지상 관측소 데이터는 계절별 편향이 작아 학습 기준선으로 충분하다.","status":"supported","at":"2026-03-02","under":"source-question"}
{"id":"compare-sources","kind":"Work","title":"소스별 계절 오차 비교","text":"2025년 실측으로 관측소와 위성의 계절별 오차를 비교한다.","status":"done","at":"2026-03-02","under":"source-question","need":"어느 소스가 학습에 쓸 만큼 정확한지 확인","expect":"관측소 오차 1.5도 이내 (logs/compare.md 사전 기록)","outcomes":[{"at":"2026-03-04","text":"관측소 오차 1.1도, 위성 3.1도로 나타났고 겨울철에 위성 오차가 두 배로 커졌다.","bears":[{"dir":"supports","claim":"stations-good"}],"shows":[{"dir":"supports","path":"figs/error-by-season.png","caption":"겨울 막대에서 위성 오차가 2배로 벌어짐"}]}],"ref":["logs/compare.md"]}
{"id":"use-stations","kind":"Decision","title":"지상 관측소 고정","text":"초기 학습 데이터셋은 지상 관측소 기온 데이터로 고정한다.","status":"made","at":"2026-03-05","under":"source-question","by":"user","why":"겨울철 위성 편향이 목표 기준(1.5도)을 크게 초과함","on":["compare-sources"]}
```

## Grain

- **One Work per run whose result decided what came next — never lump a multi-stage track into one long-lived
  Work.** If the sources show a Go/No-Go point between two runs, they are two Works (e.g. `compare-sources [done]`,
  then `winter-check [planned]`), so `rgraph where` lists each as its own milestone. Use the stages the sources
  actually had: never invent gate numbers or split a past run the logs treat as one. Sub-checks inside one run
  are `outcomes` (keep ≤ 5).
- **A line of work spanning weeks over many gates/rounds is a Question.** Its gates/rounds are Works under it.
- **A Claim is a belief the project acted on.** A passing remark is not a Claim.
- **A Decision is a choice between paths**, with `by` and `why` (and `on` when it changes a specific plan/work). A
  routine step is not a Decision.
- **Cross-branch links:** when a Work or Claim in branch B depends on a record in branch A, link it via
  `"uses": ["record-in-a"]` so changes in A notify sessions working in B.
- **Keep every existing id when tidying/merging.** Merged ids go into the survivor's `"was"` array.

## What to return (a subagent)

Write only your fragment file (`.graph/import/<question-id>.jsonl`), starting with the branch's own `Question`
record followed by its `Claim`, `Work`, and `Decision` records in reading order. Verify every line is valid JSON.

Return one line: how many records you wrote, how many you merged, and what you left empty, with counts.
