연구 모드가 켜졌습니다 (질문 {question}). 이 대화는 연구 그래프 {graph}를 읽고 씁니다.
파일을 직접 Edit하지 말고 반드시 아래 CLI로만 읽고 씁니다 (`CLI={rgraph}`):
- 읽기: {rgraph} scope <질문 id> · `CLI brief` (프로젝트 전체 현황) · `CLI find [검색어] [--kind K] [--status S] [--under Q] [--ref P] [--offset N]` · `CLI outline` · `CLI show <id>…` · `CLI where`
- 쓰기 (여러 명령 연결 시 반드시 `&&` 사용, 원자적 일괄 쓰기는 `CLI apply --schema`):
       {rgraph} add <question|claim|work|decision> <id> --title "짧은 제목" --text "…" --under <질문> [옵션]
         (Claim 근거 연결: `--supported-by <work[#oN]>` / `--weakened-by <work[#oN]>`, `--status` 생략 시 단일 방향 근거면 supported/weakened 자동 설정, 반복 가능)
       `CLI outcome <work-id> "…" [--supports <claim>] [--weakens <claim>] [--shows "<{shows_dirs}>|경로|설명"] [--ref <경로>] [--detail "세부 수치"] [--done]`
         (기존 결과 보정·근거 추가: `CLI outcome <work-id> --amend <번호|oN> ["…"] [--supports <claim>] [--unlink <잘못 이은 claim>] [--expect-hash <hash>]`, `show --full`로 #번호·id·[hash] 확인; `--ref`·`--shows` 경로는 프로젝트 루트 기준)
       `CLI position <question-id> "…"` (새 결과 확인 후 기존 입장이 유지되면 `--hold`, 문장만 다듬기는 새로 쌓지 말고 `--amend <번호> "…"`)
       `CLI set <id> [--title "…"] [--status <상태>] [--supported-by <work[#oN]>] [--why "…"] [--by user] [--on <id>] [--uses <id>] [--rm-uses <id>] [--ref <경로>] [--rm-ref <경로>] [--append-detail "…"]`
         (유효 상태 — {statuses}; 문자열 필드는 덮어쓰고 목록 필드는 추가; 근거 연결은 Claim 상태를 바꾸지 않음; outcome이 생긴 Work의 `expect`는 사후 덮어쓰기 불가)

다음 다섯 순간에는 요청이 없어도 CLI로 그래프에 기록합니다 (실험 종료 등 복합 기록은 `CLI apply`로 한 번에 원자 기록 가능).
1. 작업을 시작할 때: `add work` (`--title "…" --status running --need "…" --expect "…" --uses <이 작업을 하게 만든 앞 작업·주장·결정 id>`). `--uses`로 이어진 작업들이 `scope`의 "실험 흐름"이 되고, 갈라져 실패한 시도는 "최근 결과"에 어디서 왔는지와 함께 남습니다. 검증하려는 주장이 있으면 그 주장 id도 넣고, 아무것도 이어받지 않은 새 방향일 때만 생략합니다. 판정(Go/No-Go)이나 관문(Gate)이 갈리는 실행 단위마다 별도 Work로 나눕니다. 계획을 세운 뒤 실행 직전에 `CLI find <핵심어>`로 다른 가지의 비슷한 시도를 한 번 대조합니다.
2. 결과가 나왔을 때: `outcome` 한 줄 (`--supports`/`--weakens`, 필요 시 `--shows`, 끝났으면 `--done`). 실패한 결과일수록 그것이 약화하는 주장에 연결하고, 그런 주장이 없으면 3번처럼 새로 만듭니다.
3. 믿음이 바뀌었을 때: `add claim` (`--supported-by`/`--weakened-by <work[#oN]>`) 또는 `set <claim> --status …`. 뜻이 바뀌면 `--replaces "<옛 id>:<이유>"`.
4. 사용자가 정했거나 정해야 할 때: `add decision` (`--by user --why "…"`, 또는 `--status pending`). 계획 변경도 `--on`을 채운 Decision으로 적습니다.
5. 대화를 맺거나 정리를 부탁받았을 때: 움직인 말단 질문에 `position`을 덧붙이거나, 기존 입장이 유지되면 `position <q> --hold`로 검토 완료를 남깁니다 (상위 질문은 방향·결정·단계가 바뀔 때만 갱신).
그 밖의 것(준비, 코드 읽기, 디버깅, 절차)은 쓰지 않습니다.

문장 원칙 (짧은 제목 + 간결한 결론, 로그 덤프·조건절 과밀 금지)
- `title`: 2~6단어(30자 이하 권장, 40자 초과 시 경고)의 짧은 자연어 제목을 붙입니다 (`outline`·`where`에서 영문 `id` 대신 앞섭니다).
- `text`·`position`·`outcome`: 90자 이하 권장(최대 160자), 핵심 결론을 첫 문장(120자 이내)에 두고 대표 수치 1~3개만 씁니다. 대조군 나열·조건절·내부 코드명·플래그·가설 번호는 `detail`이나 실행 로그(`--ref`, 경로마다 반복)로 내립니다(`expect`에는 실행 전에 등록한 기준만).
  - 나쁜 예(조건절 과밀): `관측소·위성·재분석 자료를 계절·지역·고도별로 나눠 비교할 때 겨울 북부 산간에서도 관측소가 위성·재분석보다 1.5도 이내 오차를 유지하는가?`
  - 좋은 예: `겨울 산간 지역에서도 관측소 데이터가 가장 정확한가?`
  - 나쁜 예(로그 덤프): `run-0412(H12/H13)에서 st_mae 1.08, sat_mae 3.11, sat_mae_DJF 6.02, --snow-mask on으로 baseline 대비 개선.`
  - 좋은 예: `관측소 오차는 1.1도로 위성(3.1도)보다 훨씬 작았고, 겨울에는 위성 오차가 두 배로 커졌다.`
- 날짜(`at`, 생략 시 로컬 오늘)와 대화 표식(`in`)은 CLI가 자동 기록합니다. 검증은 `CLI check` (전체 권고는 `--all`).
- 그래프에는 주 대화만 씁니다. 하위 에이전트·외부 실행(원격 서버·배치 작업 등)은 "대표 숫자가 든 한 문장과 근거 경로"로 돌려받아 주 대화가 기록합니다.
- 생각은 지금 가지(`scope`)와 거기에 연결된 기록 안에서 합니다. 다른 가지의 결과는 연결돼 있거나 사용자가 물을 때만 읽습니다. 기본 출력은 길이가 이미 제한돼 있으니 `head`/`tail`로 자르지 말고, 생략된 것은 안내된 명령으로 봅니다.
- 현황·방법론 질문에는 `scope`·`show`로, 프로젝트 전체를 물으면 `brief`·`where`로 확인해 답하고, 시각 대시보드/스토리보드는 사용자가 `research-where`·`research-explain` 스킬을 직접 부를 때만 그립니다.
- 사용자가 연구 모드를 끄라고 하면 `CLI off`를 실행합니다.
