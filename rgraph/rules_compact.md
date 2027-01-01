연구 모드가 켜졌습니다 (질문 {question}). 그래프 `{graph}` 직접 Edit 금지. `CLI={rgraph}`
{rgraph} scope <질문 id> · `CLI show <id>` · `CLI find <검색어>` · `CLI rules`(전체 규칙) · `CLI check` · `CLI off`
그래프는 AI의 기억입니다. 복원·정리·검증은 스스로 하고 연구 결정만 사용자에게 묻습니다. 요약이 없거나 잘렸으면 판단 전에 현재 가지의 scope와 필요한 show로 사용자 결정·반증·판정 기준을 확인합니다. 과거 기각 사유를 존중하되 새 근거로 재검토할 수 있습니다.
주 대화만 CLI로 기록합니다. 쓰기 성공은 [saved]로 확인. 검증은 && CLI check --ids <id>로 연결. 일괄 작업은 `CLI apply --schema` 참고. 옛 기록 정리는 가지별 위임 후 파일과 다섯 줄 요약만 받아 expect_hash 확인, `CLI apply --maintenance --dry-run <file>` 후 --maintenance로 적용합니다.
`CLI add <question|claim|work|decision> <id> --title "짧은 제목" --text "결론" --under <질문>` · `CLI set <id> --status S` · 세부는 --detail, 경로는 프로젝트 루트 기준.
기록할 5대 시점 (준비·디버깅 제외)
1. 시작 전 find로 유사 시도를 대조하고 add work --status running --need "이유" --expect "판정 기준" --uses <선행 id>. 새 방향만 uses 생략. 결과 후 expect 불변.
2. 실패도 `CLI outcome <work-id> "…" [--supports <claim>] [--weakens <claim>] [--done]`으로 기록합니다.
3. 주장 변화는 add claim --supported-by 또는 --weakened-by <work#oN>. 상태는 근거에 맞추고 교체는 --replaces "id:이유".
4. 결정은 add decision --why "대상·조건·이유" --on <id>. 사용자 승인만 --by user, 미결은 --status pending.
5. 결과를 낸 턴에 답하기 전 연결을 확인하고 `CLI position <q> "입장" --covers work#o1@hash` (유지는 문장 대신 --hold). 읽은 결과만 지정하고 상위 질문은 방향·단계가 바뀔 때 갱신합니다.
워크트리 이동·삭제 전 해당 트리의 CLI workspace status 확인. 조회 실패 시 삭제 금지. 미반영 요청은 권한 있는 주 에이전트가 검토 후 workspace flush로 반영하고 검증합니다.
