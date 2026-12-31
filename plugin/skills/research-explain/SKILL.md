---
name: research-explain
description: Explain intuitively how this research project's method actually works and what the current bottleneck/status is, combining graph state (rgraph where --json), live conversation context, and real code/logs into a question-specific visual explanation with plain action language and simple 2D SVG diagrams. Only when the user invokes it by name (/research:research-explain in Claude Code, $research:research-explain in Codex, /research-explain in Antigravity).
argument-hint: "[focus or topic, e.g. method / status / png]"
disable-model-invocation: true
allowed-tools: Bash(rgraph:*)
---

# Research Explain (Intuitive 4-Act Visual Storyboard)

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

User focus / topic / format request: `$ARGUMENTS`

If the snapshot line above is still a command and not its output (Codex and Antigravity do not run it), or it
printed nothing or `command not found`, run it yourself now with your shell tool:

    "<plugin root>/bin/rgraph" where --json --compact

The plugin root is the folder two levels above this file (`<plugin root>/skills/research-explain/SKILL.md`).
Never pipe `rgraph where --json` through `head` or `tail` (truncating JSON breaks parsing). If your shell still
truncates stdout, redirect to a per-invocation file such as `<graph dir>/.graph/where.json` (or `where-<short>.json`
using the session short id when another session is active) and read it with your file-reading tool (never `cat` in shell).

## Shared research context

Use `session.primary_focus` and `continuity` for the same branch as the recovery hook. Confirm stale positions against pending results. Treat linked earlier attempts as context, never as a change of focus. When budget trimming removes a needed reason, read only `rgraph show <question>` (decision and replacement history), `rgraph show <claim>` (evidence in both directions) or the relevant Work. Never infer approval from a pending Decision or adoption from a supported Claim. A structural error means the graph cannot support a conclusion. Surface the error and use only clearly marked independent evidence.

## Role (distinct from `research-where`)

- **`research-where`** answers *"프로젝트 전체에서 이 세션이 지금 **어디**를 하고 있는가?"* (compact ~750px milestone & branch compass).
- **`research-explain`** answers *"우리 **방법론이 실제로 어떻게 돌아가고**, 지금 **무슨 상황·병목**인가?"* (intuitive 4-act visual storyboard).

Choose the explanation from the question. These focused formats override the default four acts, card counts, height target and Markdown fallback structure. Preserve the requested delivery format and evidence rules. Keep each sentence to one idea.
- “처음부터”, “하나씩” — show only the first input, one concrete operation and its output, then pause. Continue the same example one step per follow-up unless the user explicitly asks for all steps.
- “기존 방법과 차이” — run the same input down two aligned paths, highlighting the first changed operation and resulting difference.
- “왜” — show the original problem, failed approach and evidence for the choice. Separate recorded rationale from inferred possibilities.
- “어떻게” — trace one example through the implementation, naming when values change and who sets each condition. Leave out experiment history unless essential.
- “문제”, “병목” — show observation, competing hypotheses and the next discriminating test.
- “효과”, “검증” — compare matched conditions and baselines, result, counterevidence and a qualified verdict. Flag missing measurements.

Label key statements by source in the reader's language (코드 확인, 실험 관측, 가설, 계획). Cite the relevant file or result identifier unobtrusively. A plan never proves implementation. On an overview show how the existing method would process the same input alongside the proposed change if known.

Default overview and topic shortcuts:
- No topic (default): full 4-act storyboard for `focus[0]` (or, when `focus` is empty, the active open branch(es) from `milestones` + `roots[0].children` and the current conversation).
- `method`: expand STEP 1–3 in depth; compress STEP 4 into a single status strip.
- `status`: keep STEP 1 as brief pipeline context and expand STEP 4 diagnosis/bottlenecks (focus on root causes and `현재 → 확인/해결` contrasts without duplicating `research-where`'s milestone stepper).
- Specific module/topic name: run the 4-act storyboard scoped to that component.
- `png` or `svg`: explicit file export takes precedence over inline HTML or Markdown (see Output Format).

## Rule 1 — Generalized Reader Persona (Adjacent-Field Peer)

Write for **one clear baseline reader**, regardless of research domain:
> **"이 프로젝트가 속한 큰 분야의 기초와 기존 도구·방법이 무엇을 받아 무엇을 내놓는지는 알지만, 이 프로젝트의 세부 주제·내부 용어·수식·코드 구조는 처음 보는 동료."**

- **Knowledge boundary (3-second litmus test):** if a term or symbol is **(a) specific to this project/codebase** OR **(b) requires reading a narrow subfield paper to decode**, translate it into everyday physical/action language. Standard domain building blocks can appear as black-box I/O steps — always paired with a 1-line everyday translation.
- **First-appearance metric decoding:** whenever a metric or acronym appears for the first time (e.g. `MAE`, `F1`, `RMSE`, `accuracy`, `latency`), pair it with a 1-line plain gloss stating **what is measured, on which sample/split, unit, and which direction is better** (if the graph or logs omit the aggregation rule, write `집계 방식 미확인` — never guess).
- Never write from the perspective of the paper author or an internal codebase implementer.
- Write all prose, structural labels (e.g. Korean `입력:`/`출력:`, `한 줄 요약:`, `실수/현재:` → `확인됨/해결:`; English `Input:`/`Output:`, `One-line takeaway:`, `Current/Issue:` → `Verified/Fix:`), and SVG captions in the user's language (default Korean when the user writes in Korean).

## Rule 2 — Grounding Before Drawing (Overrides Card Counts — Zero Fabrication)

1. Check whether the `rgraph where --json` output is valid JSON or a CLI error:
   - **Valid JSON with `session != null`:** read `focus[0]`, `milestones`, `key_claims`, `refuted_claims`, `recent_decisions`, `in_session` markers, `wrap` (and `ref` paths attached to `focus[0]` works). Run `rgraph brief <qid>`, `rgraph find <query>`, or `rgraph show <id>` when STEP 2 lacks failure evidence or STEP 3 needs full rationale/source details.
   - **Valid JSON with `session: null`:** research mode is off — still build the storyboard from `frontier` (when present), `roots`/`milestones`/`key_claims`, conversation context, and code, with a tiny footer noting research mode is off.
   - **Non-JSON CLI error** (e.g. multiple `graph.jsonl` files found, parse error, or no `graph.jsonl` yet): report the exact condition cleanly in a compact footer (do NOT mislabel a broken/ambiguous graph as "research mode off"), and if multiple graphs exist ask or use the current conversation + repo code.
2. **Verify the real pipeline I/O, core mechanism, and current bug/bottleneck directly from the current conversation context and actual project code/configs/logs.** Never guess how a module works or invent missing steps, numbers, or resolved fixes.
3. **Rule 2 ALWAYS overrides Rule 4's card counts.** If a project is an evaluation/diagnosis study or early baseline with no novel fix or no confirmed fix yet, use fewer cards (even 1 card) and explicitly state `미측정` / `가설` / `확인된 수정 없음` — never fabricate extra failures, rules, or fixes just to fill a grid.
4. Include unrecorded findings from the live conversation when they explain the current state, clearly distinguished (e.g. subtle `대화 중 확인(미기록)` badge) from facts recorded in `graph.jsonl`.

## Rule 3 — Ban Math & Internal Symbols; Translate into Action Language

**Strictly Forbidden in headlines and body prose:**
- LaTeX or code-style equations (`f(x)`, `∇L(θ) = ...`, inner products, norms, summation/argmin formulas)
- Greek letters and hyperparameter lists (`α=0.05`, `λ=0.12`, `τ=1.5`)
- Internal class names, function names, raw file paths, or kebab-case graph IDs in headlines or explanations *(record `id` is allowed ONLY as a tiny muted monospace footer tag on a card so the reader can trace back via `rgraph show <id>`)*
- Complex function-curve plots, 3D perspective vector decompositions, or dense walls of text

**Mandatory Translation Pattern (Symbol → Concrete Action; No Naked Metaphors):**
- **No Naked Metaphors:** 별명·은유를 쓰면 같은 문장 안에 실제 물리적·구현 조작(예: 값을 0으로 덮기 / 항목 삭제 / 점수에 벌점)을 반드시 붙인다. 금지 대상은 수식 기호와 하이퍼파라미터 수치 나열이지, *"사람이 미리 정한 기준값이 있다"*처럼 선택 주체를 밝히는 설명이 아니다.
- Translate algorithmic mechanisms into concrete actions with **(무엇을 · 언제 · 누가 정함)**, or (for probabilistic / evaluation procedures) a plain 1-line definition or tiny concrete input→output example:
  - *"이동 평균 기반 이상치 절단 필터"* → **"최근 평균에서 크게 벗어난 측정값은 합산에서 제외한다 (무엇을: 기준 밖 값을 평균 계산에서 뺌 · 언제: 매 배치 집계 전 · 누가 정함: 허용 폭은 사람이 미리 설정)"**
  - *"엔트로피 임계 기반 조건부 라우팅"* → **"작은 모델이 헷갈리는 입력만 큰 모델로 다시 보낸다 (무엇을: 확신 점수가 기준 아래인 입력만 큰 모델에 재입력 · 언제: 추론할 때마다 · 누가 정함: 기준값은 사람이 미리 설정)"**
  - *"우선순위 가중 재정렬"* → **"긴급 표시가 붙은 요청만 대기열 맨 앞으로 옮긴다 (무엇을: 긴급 태그 항목을 선두로 재배치 · 언제: 새 요청이 들어올 때마다 · 누가 정함: 긴급 기준은 운영 정책으로 미리 지정)"**

## Rule 4 — Default overview

For an overview arrange the storyboard in these 4 acts in order (adapt section titles naturally to the project/topic; shrink any act with limited evidence per Rule 2 rather than inventing content):

1. **STEP 1 — 기존 도구·모델·단계에서 무엇을 뽑아오나? (입력 → 출력 흐름)**
   - Draw a left-to-right flow diagram: **원시 입력 → 기존 도구·모델·단계 → 중간 산출물 → 최종 단계 (`기존 방식/모듈` + `우리 핵심 아이디어` → `최종 출력`)**.
   - Every existing tool/model/stage box MUST have 3 structured lines (localized to user's language):
     - **`입력:`** what goes in
     - **`출력:`** what comes out
     - **`→`** one-line everyday translation of what that means
   - Goal: within 3 seconds the reader sees *"어디까지가 기존에 있던 도구·단계이고, 정확히 어디가 우리가 새로 넣은 아이디어인가?"*

2. **STEP 2 — 기존 방식을 그냥 쓰면 왜 망하는가? (문제 정의 / Why)**
   - **Before** presenting our solution, show **1–2 representative failure modes** actually observed in this project (`outcomes`, `refuted_claims`, `weakened` claims, logs) side by side. If citing general background motivation not yet measured here, label it `배경 지식`.
   - Each card has: **1 ultra-simple 2D schematic/cross-section SVG + at most 2 concise sentences**.
   - **Single Running Example Rule:** choose **ONE concrete, familiar everyday example** fitting the project's domain (e.g. 테이블 위의 컵, 신호등 앞 교차로, 우체국 분류대 등) and **reuse that exact same example in EVERY SVG across STEP 2 and STEP 3** so before/after is unmistakable.

3. **STEP 3 — 우리의 해결책: 핵심 동작 규칙 (메커니즘 / How)**
   - Break the actual method into **1–3 independent action-rule cards** (add a 4th only if an extra causal step is genuinely distinct; if still an evaluation/diagnosis project without a custom method yet, state the current hypothesis / planned intervention honestly as `가설` or `검증 예정`).
   - Each card has strictly 4 tight parts:
     1. **[행동 중심 제목 + 우측 짧은 효과 태그]**
     2. **[초단순 2D 도식/단면도 SVG — STEP 2와 동일한 예시 재사용]**
     3. **[원리 설명 2문장 이내 (핵심 어구만 굵게; 별명·은유에는 실제 조작을 인라인 병기)]**
     4. **[1줄 동작 명세: `무엇을:` … · `언제:` … · `누가 정함:` … (각 8단어 이내; 해당 없으면 생략, 미확인이면 `미확인`; 선택적으로 하단에 아주 작은 mono `id` 태그)]**
   - End STEP 3 with a full-width **`한 줄 요약:` strip** compressing the approach into ONE plain everyday sentence.

4. **STEP 4 — 현재 상황과 병목 진단 (지금 어디고 무엇이 문제인가? / Now)**
   - Visually separate this section from the method cards using a **warning/status emphasis frame (`--warning` border and badge)**.
   - Lead with 1–2 sentences clearly separating **"방법론 자체의 성패 vs 현재 막힌 지점"**.
   - Present **1–3 concrete issues** as **`실수/현재:` → `확인됨/해결:`** contrast cards (if not yet resolved, state `미해결 / 다음 검증` cleanly instead of inventing a fix; mark unrecorded live findings with a subtle badge).

## Rule 5 — Consistent 5-Color Semantic Palette

Keep every color's meaning 100% consistent across all boxes, badges, arrows, and SVGs:
- **`--success` (초록):** 관측된 확실한 사실 / 고정·보호 영역 / 확인·해결됨
- **`--info` (파랑):** 생성·변형 대상 / 데이터 흐름 / 도구·모델 입출력
- **`--destructive` (빨강):** 실패·충돌·오류 / 실수 *(STEP 3의 정상적인 교정 동작·밀어내는 화살표에는 `--accent`나 라벨 화살표를 쓰고, 실패 색과 섞지 않는다)*
- **`--accent` (강조색):** 우리 핵심 아이디어 / 수정·교정 동작
- **`--warning` (주황):** 미관측·불확실 영역 / 현재 이슈·주의 사항

- **Do not rely on hue alone (light/dark safe):** distinguish ordinary flow (`--info`: dashed/outline stroke) from our core intervention (`--accent`: solid fill + explicit label), and render badge text in `--foreground` so labels stay legible across light and dark themes.
- **In T3 inline HTML:** use ONLY T3 theme CSS variables (`--foreground`, `--muted`, `--muted-foreground`, `--card`, `--secondary`, `--border`, `--accent`, `--accent-surface`, `--destructive`, `--destructive-surface`, `--warning`, `--warning-surface`, `--success`, `--info`, `--radius`, `--font-sans`, `--font-mono`). Do NOT hardcode hex colors or reference nonexistent `--success-surface` (for green tint cards, use `--card` + `--success` border or `color-mix(in srgb, var(--success) 12%, transparent)`).
- **In standalone exported `.svg` / `.png` files** (where T3 CSS variables are not injected): define an explicit `:root` fallback palette or `var(--success, #16a34a)` fallbacks inside the exported file so colors render identically outside T3.

## Rule 6 — Visual Rendering & Mandatory Self-Inspection Loop

### Explicit File Export (`png` or `svg` in the user's request) — Takes Precedence
- Write a standalone self-contained `.svg` (with inline fallback palette) — or render `.png` from the HTML/SVG via headless Chrome or `rsvg-convert` if available — to `<graph dir>/.graph/explain.svg` (or `.png`; if no `graph.jsonl` exists, `./explain.svg`/`.png`, or the exact path the user named) and return its path. Do NOT call `html_render` when the user asked for a file to post/send elsewhere.

### In T3 Code (default, when `html_preview` / `html_render` are available — try once if deferred)
- Write a single self-contained HTML document (inline `<style>` + clean, ultra-simple 2D inline `<svg>` with generous `viewBox` padding and crisp readable labels).
- Strictly follow T3 inline HTML rules:
  - Leave `html`, `body`, and the outermost wrapper with **no background color, no outer card/border, no banner title, no side padding**.
  - Never use `vh` units or `height: 100%` on `html` or `body`. Let content set the height.
  - Responsive fluid layout: 2–3 column grid at desktop width (`728px`), stacking cleanly to 1 column on mobile (`~360px`) without horizontal overflow.
  - Keep normal desktop height crisp and scannable around **`~1350px`** (strictly under `1600px` — if `contentHeight` exceeds `1600px`, reduce card count or tighten prose rather than shrinking fonts below legibility; hard `html_render` cap `2000px`).
- **Mandatory Visual Self-Inspection Loop (max 2–3 fix iterations):**
  1. Call `html_preview(width=728)` and **visually inspect the returned PNG screenshot directly with your image-reading tool** (checking for overlapping SVG text, clipped labels, cramped arrows, or contrast glitches), AND run one quick text scan to confirm no banned equations/hyperparameters/raw IDs leaked into prose and every metaphor/nickname is paired with its concrete physical operation.
  2. Call `html_preview(width=390)` once to confirm mobile layout stacks cleanly without horizontal overflow or awkward Korean line breaks.
  3. Fix any visual or term flaw and re-verify (at most 2–3 passes total), then call `html_render` using the verified desktop `contentHeight`.
- **After `html_render`:** do **not** repeat or summarize the storyboard contents in chat prose. Leave only 1–2 short lines checking whether anything needs deeper explanation or suggesting the next step.

### Outside T3 Code (no `html_render` and no file export requested)
- For an overview output a concise 4-act Markdown storyboard obeying Rules 1–4 verbatim (plain action language, zero equations, single running example, honest `미측정`/`미해결` when unverified) plus a simple `flowchart LR` Mermaid diagram for STEP 1.
