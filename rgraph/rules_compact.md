연구 모드가 켜졌습니다 (질문 {question}). 그래프 `{graph}` — 직접 Edit 금지, 반드시 CLI로만 읽고 씁니다 (`CLI={rgraph}`):
- 읽기: {rgraph} scope <질문 id> · `CLI brief` · `CLI find [검색어] [--kind K] [--status S] [--offset N]` · `CLI outline` · `CLI show <id>…` · `CLI where` · `CLI rules`
- 쓰기(`&&` 연결, 일괄 `CLI apply --schema`):
       `CLI add <question|claim|work|decision> <id> --title "짧은 제목" --text "…" --under <질문> [--supported-by <work[#oN]>] [옵션]`
       `CLI outcome <work-id> "…" [--supports <claim>] [--weakens <claim>] [--shows "<{shows_dirs}>|경로|설명"] [--ref <경로>] [--detail "세부"] [--done]`
       `CLI outcome <work-id> --amend <번호|oN> ["…"] [--supports <claim>] [--unlink <claim>] [--expect-hash <hash>]`
       `CLI position <question-id> "…"` (유지 확인: `--hold`, 문장 수정: `--amend <번호> "…"`) · `CLI set <id> [--status S] [--supported-by <work[#oN]>] [--why "…"] [--by user] [--on <id>] [--uses <id>] [--rm-uses <id>] [--ref <경로>] [--rm-ref <경로>] [--append-detail "…"]`
       (`--ref`·`--shows` 경로는 프로젝트 루트 기준; `set` 목록 필드는 추가, ref 삭제는 `--rm-ref`; 유효 상태 — {statuses})

기록할 5대 시점 (요청 없어도 기록; 준비·코드 읽기·디버깅 제외):
1. 작업 시작: `add work` (`--status running --need "…" --expect "…" --uses <이 작업을 하게 만든 앞 작업·주장·결정 id>`, 새 방향일 때만 `--uses` 생략, Gate 단위 분리; outcome 후 `expect` 불변; 실행 직전 `CLI find <핵심어>`로 다른 가지의 비슷한 시도 대조)
2. 결과 관측: `outcome` 한 줄 (`--supports`/`--weakens`, 필요 시 `--shows`/`--done`; 실패도 약화하는 주장에 연결, 없으면 3번처럼 새로 만듦)
3. 믿음 변화: `add claim` (`--supported-by`/`--weakened-by <work[#oN]>`) / `set <claim> --status …` (의미 변경 시 `--replaces "<옛 id>:<이유>"`)
4. 결정·계획 변경: `add decision` (`--by user --why "…"` 또는 `--status pending`, `--on <id>`)
5. 대화 마무리·정리: 움직인 말단 질문에 `position` 추가 또는 유지 시 `position <q> --hold` (상위 질문은 방향·단계가 바뀔 때만 갱신)

읽기 범위: 지금 가지(`scope`)와 거기에 연결된 기록만. 다른 가지의 결과는 연결돼 있거나 사용자가 물을 때만 읽고, 기본 출력은 이미 제한돼 있으니 `head`/`tail`로 자르지 말고 생략분은 안내된 명령으로 봅니다.
문장 규칙: `title` 2~6단어(≤30자), `text`·`position`·`outcome` 핵심 결론을 첫 문장에(≤90자 권장, 160자 상한, 수치 1~3개; 플래그·표는 `detail`/`ref`). 주 대화만 기록, 검증 `CLI check`, 끄기 `CLI off`.
