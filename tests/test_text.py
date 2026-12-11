"""What the agent reads: outline, scope, show and the context research mode injects."""

import json
import re
import unittest
from pathlib import Path

from util import FIXTURES, ProjectCase, command_name, run, size

SID = "abcd1234-0000-4000-8000-000000000009"


def big_graph() -> str:
    """One root, 40 questions with 3 sub-questions each, and one crowded question."""
    lines = [{"schema": "research-graph/v3", "project": "big"}]
    lines.append({"id": "root", "kind": "Question", "text": "The root question?", "status": "open", "at": "2026-11-01"})
    for i in range(40):
        lines.append({
            "id": f"q{i}", "kind": "Question",
            "text": f"Question number {i} asks something long enough to matter here?",
            "status": "open", "at": "2026-11-01", "under": "root",
            "positions": [{"at": f"2026-11-0{i % 9 + 1}", "text": f"Position {i} says a full sentence about it. More."}],
        })
        for j in range(3):
            lines.append({
                "id": f"q{i}-{j}", "kind": "Question",
                "text": f"Sub-question {i}.{j} with words?",
                "status": "open", "at": "2026-11-02", "under": f"q{i}",
            })
    for k in range(120):
        lines.append({
            "id": f"c{k}", "kind": "Claim",
            "text": f"Claim {k} states a finding with a number {k}.5 that is long enough to cost bytes.",
            "status": "supported", "at": f"2026-11-{k % 28 + 1:02d}", "under": "q0",
        })
    for k in range(40):
        lines.append({
            "id": f"w{k}", "kind": "Work",
            "text": f"Work {k} runs an experiment.",
            "status": ["running", "planned", "done"][k % 3],
            "at": "2026-11-05", "under": "q0",
            "need": "Settles q0.", "expect": "A number.",
            "outcomes": [{"at": f"2026-11-{k % 28 + 1:02d}", "text": f"Work {k} found {k}."}],
        })
    lines.append({
        "id": "d-pending", "kind": "Decision", "text": "Pick one or the other.",
        "status": "pending", "at": "2026-11-09", "under": "q0", "by": "user",
    })
    return "\n".join(json.dumps(x, ensure_ascii=False) for x in lines) + "\n"


class BigCase(ProjectCase):
    def setUp(self) -> None:
        super().setUp()
        Path(self.graph).write_text(big_graph(), encoding="utf-8")

    def out(self, *args: str) -> str:
        r = self.rgraph(*args)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout[:-1]


class OutlineTest(ProjectCase):
    def test_small_graph_whole(self):
        text = self.rgraph("outline").stdout
        self.assertIn("`data-q` [open] 2026-11-20 입장: Station data beats the satellite feed by 2 °C, so the model reads stations.", text)
        self.assertIn("입장 없음", text)
        self.assertIn("주장 1 · 진행 1 · 결정 대기 1", text)  # the replaced claim is not counted
        self.assertNotIn("생략", text)


class BigOutlineTest(BigCase):
    def test_budget_and_omission_notes(self):
        text = self.out("outline")
        self.assertLessEqual(size(text), 4096)
        self.assertIn("`root`", text)
        notes = re.findall(r"… 하위 질문 (\d+)개 생략 — rgraph scope (\S+)", text)
        self.assertTrue(notes)
        shown = len(re.findall(r"^\s*- `", text, re.M))
        self.assertEqual(shown + sum(int(n) for n, _ in notes), 1 + 40 + 120)

    def test_shallow_questions_go_in_before_deep_ones(self):
        text = self.out("outline")
        self.assertIn("`q0`", text)
        self.assertNotIn("`q39`", text)
        self.assertIsNone(re.search(r"`q\d+-\d`", text))

    def test_open_deep_question_beats_parked_and_dropped_leaves_in_outline(self):
        # Build a graph with many parked/dropped questions at depth 1-2 (including a parked parent of an open deep q)
        lines = [
            {"schema": "research-graph/v3", "project": "deep-open"},
            {"id": "root", "kind": "Question", "title": "루트", "text": "루트 질문?", "status": "open", "at": "2026-11-01"},
        ]
        for i in range(25):
            lines.append({
                "id": f"parked-{i}", "kind": "Question", "title": f"보류 분기 {i}",
                "text": f"아주 긴 보류 질문 설명 {i} " * 5, "status": "parked", "at": "2026-11-01", "under": "root",
            })
        # One untitled parked leaf (should still keep a short identifiable text snippet)
        lines.append({
            "id": "untitled-parked", "kind": "Question",
            "text": "제목 없는 옛 보류 질문 식별 문구", "status": "parked", "at": "2026-11-01", "under": "root",
        })
        # Deep open question sitting under a parked parent!
        lines.append({
            "id": "deep-open-q", "kind": "Question", "title": "깊은 활성 분기",
            "text": "현재 활발히 실험 중인 깊은 질문?", "status": "open", "at": "2026-11-28", "under": "parked-0",
            "positions": [{"at": "2026-11-28", "text": "최신 핵심 결론이 여기에 있다."}],
        })
        Path(self.graph).write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in lines) + "\n", encoding="utf-8")
        text = self.out("outline")
        self.assertLessEqual(size(text), 4096)
        self.assertIn("깊은 활성 분기 (`deep-open-q`) [open]", text)
        self.assertIn("보류 분기 0 (`parked-0`) [parked]", text)  # ancestor preserved atomically
        # Parked titled questions omit the 90-char fallback text
        self.assertNotIn("입장 없음 — 아주 긴 보류 질문 설명", text)
        # Untitled parked question keeps a short snippet
        if "`untitled-parked`" in text:
            self.assertIn("제목 없는 옛 보류 질문", text)


class ScopeTest(ProjectCase):
    def test_sections_of_a_small_question(self):
        k = self.turn_on(SID)
        text = self.rgraph("scope", "data-q", session=SID).stdout
        for part in ("## 질문 `data-q` [open]", "현재 입장 (2026-11-20)", "이전 입장 1개", "### 사용자 결정 대기",
                     "`buy-satellite-license`", "### 진행 중인 작업", "need: The north has few stations.",
                     "### 살아 있는 주장", "`stations-beat-satellite` [supported]", "(지지 1)",
                     "→ supports `stations-beat-satellite` [근거 1]", "### 최근 결정",
                     "why: The comparison was clear.", "on: `compare-sources`"):
            self.assertIn(part, text)
        self.assertNotIn("`stations-are-enough` [", text)
        self.assertEqual(self.log(k)[-1]["ids"], ["data-q"])

    def test_scope_of_a_record_is_its_question(self):
        r = self.rgraph("scope", "try-gbm")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.startswith("## 질문 `model-q` [parked]"))

    def test_scope_refuses_a_record_with_no_question(self):
        r = run("--graph", FIXTURES / "broken.jsonl", "scope", "no-under")
        self.assertEqual((r.returncode, r.stdout), (1, ""))
        self.assertIn("scope는 Question을 받습니다", r.stderr)

    def test_scope_shows_refuted_refs_open_subtree_and_protects_decisions(self):
        self.rgraph("add", "claim", "sat-is-enough", "--title", "위성 단독 충분",
                    "--text", "위성 자료만으로 충분하다.", "--under", "data-q", "--status", "refuted")
        self.rgraph("set", "fetch-more-stations", "--ref", "scripts/fetch_north.py")
        # Add 25 live claims so a crowded branch must STILL preserve recent decisions, outcomes & refs
        for i in range(25):
            self.rgraph("add", "claim", f"crowd-c-{i}", "--title", f"주장 {i}",
                        "--text", f"충분히 긴 검증 주장 번호 {i}의 결론 문장입니다.",
                        "--under", "data-q", "--status", "supported")
        data_scope = self.rgraph("scope", "data-q").stdout
        self.assertIn("### 기각된 주장 (재시도 주의)", data_scope)
        self.assertIn("위성 단독 충분 (`sat-is-enough`) [refuted]", data_scope)
        self.assertIn("### 핵심 참조 파일 (ref)", data_scope)
        self.assertIn("scripts/fetch_north.py", data_scope)
        self.assertIn("logs/compare.md", data_scope)
        self.assertIn("### 최근 결정", data_scope)
        self.assertIn("`use-stations`", data_scope)

        # Parent/root scope rolls up open sub-branch pending decisions & running works, skipping parked ones
        root_scope = self.rgraph("scope", "root-q").stdout
        self.assertIn("`buy-satellite-license`", root_scope)
        self.assertIn("`fetch-more-stations`", root_scope)
        self.assertNotIn("`try-gbm`", root_scope)

    def test_same_date_outcomes_newest_first_full_refs_and_stale_running_frontier(self):
        # 1. Nine outcomes on the same date -> newest (#9..#5) must appear, not oldest (#1..#5)
        for i in range(1, 10):
            self.rgraph("outcome", "fetch-more-stations", f"동일자 측정 차수 #{i} 완료.", "--at", "2026-11-26")
        sc = self.rgraph("scope", "data-q").stdout
        br = self.rgraph("brief").stdout
        self.assertIn("차수 #9 완료", sc)
        self.assertIn("차수 #9 완료", br)
        self.assertNotIn("차수 #1 완료", br)

        # 2. 23 distinct refs -> `--full` keeps all 23, budgeted scope keeps 5 and reports omitted count
        for i in range(23):
            self.rgraph("set", "fetch-more-stations", "--ref", f"logs/ref-{i:02d}.md")
        sc_cap = self.rgraph("scope", "data-q").stdout
        sc_full = self.rgraph("scope", "data-q", "--full").stdout
        self.assertIn("logs/ref-22.md", sc_full)
        self.assertIn("logs/ref-00.md", sc_full)
        self.assertIn("개 더 — rgraph scope data-q --full", sc_cap)

        # 3. Abandoned stale `running` work from months ago MUST NOT outrank fresh branch activity
        self.rgraph("add", "question", "old-q", "--title", "오래된 분기", "--text", "오래된 질문?",
                    "--under", "root-q", "--at", "2026-08-01")
        self.rgraph("add", "work", "w-abandoned", "--title", "방치된 작업", "--text", "닫지 않은 실행.",
                    "--under", "old-q", "--status", "running", "--at", "2026-08-01")
        self.rgraph("add", "question", "fresh-q", "--title", "최신 활성 분기", "--text", "최근 질문?",
                    "--under", "root-q", "--at", "2026-12-08")
        self.rgraph("add", "work", "w-fresh", "--title", "어제 실험", "--text", "최신 실험 실행.",
                    "--under", "fresh-q", "--status", "running", "--at", "2026-12-08")
        self.rgraph("outcome", "w-fresh", "어제 최신 결과 확보.", "--at", "2026-12-08", "--done")
        br2 = self.rgraph("brief").stdout
        self.assertIn("활성 최전선: 최신 활성 분기 (`fresh-q`)", br2)

    def test_brief_collapses_zero_item_sections_and_interpolates_frontier_id(self):
        # Crowd outline + all brief sections so `project_brief` hits budget and drains keep=0 sections
        for i in range(12):
            self.rgraph("add", "question", f"extra-q-{i}", "--under", "root-q", "--title", f"보조 질문 분기 {i}",
                        "--text", f"보조 질문 분기 {i}의 연구 범위와 측정 목표를 설명하는 문장입니다?")
        for i in range(6):
            self.rgraph("add", "decision", f"pend-{i}", "--under", "data-q", "--title", f"대기 결정 {i}",
                        "--text", f"충분히 긴 대기 결정 문장 번호 {i}로 관측소 라이선스와 데이터 정책 방향을 확정합니다.",
                        "--status", "pending", "--by", "user")
            self.rgraph("add", "decision", f"made-{i}", "--under", "data-q", "--title", f"확정 결정 {i}",
                        "--text", f"충분히 긴 확정 결정 문장 번호 {i}로 이전 대조군 비교 결과를 근거로 채택합니다.",
                        "--status", "made", "--by", "user",
                        "--why", f"충분히 긴 채택 근거 설명 {i}로 겨울 산간 오차 감소 수치를 기록합니다.")
            self.rgraph("add", "work", f"run-{i}", "--under", "data-q", "--title", f"진행 작업 {i}",
                        "--text", f"충분히 긴 진행 작업 문장 번호 {i}로 다중 구간 비교 실험과 재현성 검사를 실행합니다.",
                        "--status", "running", "--need", "핵심 구간별 오차 비교와 게이트 판정 필요성 설명",
                        "--expect", "기준선 대비 오차 0.5도 이상 감소 및 분산 안정성 확보",
                        "--ref", f"runs/crowded/exp_report_long_path_{i:02d}.json")
            self.rgraph("outcome", f"run-{i}",
                        f"중간 측정 결과 {i}: 겨울 산간 구간 오차가 기준 대비 크게 줄고 안정성이 재현됐다.")
            self.rgraph("add", "work", f"plan-{i}", "--under", "data-q", "--title", f"계획 작업 {i}",
                        "--text", f"계획된 후속 작업 문장 번호 {i}.", "--status", "planned")
            self.rgraph("add", "claim", f"cl-{i}", "--under", "data-q", "--title", f"주장 {i}",
                        "--text", f"충분히 긴 활성 최전선 주장 문장 번호 {i}.", "--status", "supported")
            self.rgraph("add", "claim", f"ref-{i}", "--under", "data-q", "--title", f"기각 주장 {i}",
                        "--text", f"기각된 대안 가설 {i}는 겨울 산간 오차를 줄이지 못했다.", "--status", "refuted")
        br = self.rgraph("brief").stdout
        self.assertLessEqual(size(br), 9000)
        # Never emit orphan headings with 0 items (`### 계획된 작업\n…`) or literal `<질문>` placeholder
        self.assertNotIn("### 계획된 작업\n…", br)
        self.assertNotIn("### 활성 최전선 주요 주장\n…", br)
        self.assertNotIn("rgraph scope <질문>", br)
        self.assertIn("생략됨:", br)
        self.assertIn("rgraph scope data-q", br)


class BigScopeTest(BigCase):
    def test_budget_with_follow_up_command(self):
        text = self.out("scope", "q0")
        self.assertLessEqual(size(text), 10240)
        self.assertIn("개 더 — rgraph scope q0 --full", text)
        self.assertIn("`d-pending`", text)
        full = self.out("scope", "q0", "--full")
        self.assertNotIn("개 더", full)
        self.assertEqual(len(re.findall(r"^- `c\d+`", full, re.M)), 120)


class ShowTest(ProjectCase):
    def test_record_details_and_links(self):
        k = self.turn_on(SID)
        text = self.rgraph("show", "use-stations", session=SID).stdout
        self.assertIn("- **Decision `use-stations`** [made]", text)
        self.assertIn("why: The comparison was clear.", text)
        self.assertIn("- `compare-sources` [Work done]", text)
        self.assertEqual(self.log(k)[-1]["ids"], ["use-stations"])

    def test_alias_and_missing_id(self):
        k = self.turn_on(SID)
        text = self.rgraph("show", "old-need", "stations", session=SID).stdout
        self.assertIn("`old-need`는 `compare-sources`에 합쳐졌습니다", text)
        self.assertIn("`stations`: 그래프에 없음 (비슷한 id:", text)
        self.assertEqual(self.log(k)[-1]["ids"], ["compare-sources"])

    def test_show_folds_long_position_and_outcome_histories_unless_full(self):
        # data-q starts with 2 positions; at 6 total no fold, at 7 folds 1, at 14 folds 8 (latest 6 shown)
        for i in range(1, 5):
            self.rgraph("position", "data-q", f"입장 갱신 차수 #{i}.", "--at", f"2026-12-{i:02d}")
        at_limit_q = self.rgraph("show", "data-q").stdout
        self.assertNotIn("이전 position", at_limit_q)

        for i in range(5, 13):
            self.rgraph("position", "data-q", f"입장 갱신 차수 #{i}.", "--at", f"2026-12-{i:02d}")
        folded_q = self.rgraph("show", "data-q").stdout
        self.assertIn("… 이전 position 8건 생략 — rgraph show data-q --full", folded_q)
        self.assertIn("입장 갱신 차수 #12.", folded_q)
        self.assertIn("입장 갱신 차수 #7.", folded_q)
        self.assertNotIn("입장 갱신 차수 #6.", folded_q)
        full_q = self.rgraph("show", "--full", "data-q").stdout
        self.assertNotIn("이전 position", full_q)
        self.assertIn("입장 갱신 차수 #1.", full_q)
        self.assertIn("입장 갱신 차수 #12.", full_q)

        # fetch-more-stations: outcome #1 links to `hidden-claim`, #7 links to `visible-claim`
        self.rgraph("add", "claim", "hidden-claim", "--under", "data-q", "--title", "숨김 주장", "--text", "초기 주장.")
        self.rgraph("add", "claim", "visible-claim", "--under", "data-q", "--title", "최근 주장", "--text", "최근 주장.")
        self.rgraph("outcome", "fetch-more-stations", "실험 결과 차수 #1.", "--at", "2026-12-01", "--supports", "hidden-claim")
        for i in range(2, 7):
            self.rgraph("outcome", "fetch-more-stations", f"실험 결과 차수 #{i}.", "--at", f"2026-12-{i:02d}")
        at_limit_w = self.rgraph("show", "fetch-more-stations").stdout
        self.assertNotIn("이전 outcome", at_limit_w)
        self.assertIn("`hidden-claim`", at_limit_w)

        self.rgraph("outcome", "fetch-more-stations", "실험 결과 차수 #7.", "--at", "2026-12-07", "--supports", "visible-claim")
        folded_w = self.rgraph("show", "fetch-more-stations").stdout
        self.assertIn("… 이전 outcome 1건 생략 — rgraph show fetch-more-stations --full", folded_w)
        self.assertIn("outcome #2 [", folded_w)
        self.assertIn("outcome #7 [", folded_w)
        self.assertNotIn("outcome #1 [", folded_w)
        self.assertIn("`visible-claim`", folded_w)
        self.assertNotIn("`hidden-claim`", folded_w)
        full_w = self.rgraph("show", "--full", "fetch-more-stations").stdout
        self.assertNotIn("이전 outcome", full_w)
        self.assertIn("outcome #1 [", full_w)
        self.assertIn("outcome #7 [", full_w)
        self.assertIn("`hidden-claim`", full_w)


class ModeContextTest(BigCase):
    def test_rules_outline_and_scopes_fit_the_hook_budget(self):
        k = self.turn_on(SID, "q0")
        self.log_append(k, "read", ids=["q0", "q1", "q2"])
        r = self.hook("session-start", {"session_id": SID, "source": "compact"})
        text = json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"]
        self.assertLessEqual(len(text), 10000)
        self.assertLessEqual(size(text), 9000)
        self.assertIn(f"{command_name()} scope", text)
        self.assertIn("## 질문 `q0`", text)
        self.assertIn("### 최근 결과", text)
        self.assertIn("### 사용자 결정 대기", text)

    def test_unfocused_compaction_injects_project_brief_within_hook_budget(self):
        self.turn_on(SID)
        r = self.hook("session-start", {"session_id": SID, "source": "compact"})
        text = json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"]
        self.assertLessEqual(size(text), 9000)
        self.assertIn("## 현재 프로젝트 핵심 현황 (open 분기 기준)", text)
        self.assertIn("`d-pending`", text)

    def test_korean_multibyte_compaction_never_hard_cuts_and_preserves_decisions(self):
        # Heavy Korean 65-char fields across 3 focuses: must NEVER mid-row cut ("여기서 자름")
        lines = [
            {"schema": "research-graph/v3", "project": "kr-heavy"},
            {"id": "root", "kind": "Question", "title": "루트 목표", "text": "한글로 길게 작성된 전체 연구 목표 문장입니다.", "status": "open", "at": "2026-11-01"},
        ]
        for q in ("q-a", "q-b", "q-c"):
            lines.append({
                "id": q, "kind": "Question", "title": f"한글 핵심 질문 분기 {q}",
                "text": f"충분히 긴 한글 질문 설명 문장이 여기에 들어가서 바이트를 차지합니다 ({q})?",
                "status": "open", "at": "2026-12-01", "under": "root",
                "positions": [{"at": "2026-12-08", "text": "충분히 긴 한글 입장 문장으로 현재까지의 핵심 측정 결과와 다음 방향을 요약합니다."}],
            })
            for i in range(12):
                lines.append({
                    "id": f"{q}-c{i}", "kind": "Claim", "title": f"한글 주장 {i}",
                    "text": f"충분히 긴 한글 주장 문장 번호 {i}이며 세 가지 지표 변화와 이유를 한 줄로 요약합니다.",
                    "status": "supported" if i < 10 else "refuted", "at": "2026-12-07", "under": q,
                })
            for i in range(3):
                lines.append({
                    "id": f"{q}-w{i}", "kind": "Work", "title": f"한글 진행 작업 {i}",
                    "text": f"충분히 긴 한글 작업 설명으로 실험 조건과 비교 대조군 구성을 명확히 적습니다 ({i}).",
                    "status": "running", "at": "2026-12-08", "under": q,
                    "need": "충분히 긴 필요성 설명으로 이 실행이 어떤 게이트를 판정하는지 적습니다.",
                    "expect": "충분히 긴 사전 기대 기준으로 통과와 기각의 경계 수치를 명확히 적습니다.",
                    "ref": [f"logs/{q}_run_{i}.md"],
                    "outcomes": [{"at": "2026-12-08", "text": f"중간 측정 결과 {i}: 오차가 기준 대비 크게 줄었으며 안정성이 확인됐다."}],
                })
            for i in range(4):
                lines.append({
                    "id": f"{q}-d{i}", "kind": "Decision", "title": f"한글 결정 {i}",
                    "text": f"충분히 긴 한글 결정 문장으로 채택할 방향과 보류할 대안을 명확히 적습니다 ({i}).",
                    "status": "pending" if i < 2 else "made", "at": "2026-12-08", "under": q, "by": "user",
                    "why": "충분히 긴 결정 근거 문장으로 수치 비교와 리스크 평가 결과를 상세히 남깁니다." * 2,
                })
        Path(self.graph).write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in lines) + "\n", encoding="utf-8")
        self.turn_on(SID, "q-a")
        self.rgraph("set", "q-b-w0", "--need", "갱신", session=SID)
        self.rgraph("set", "q-c-w0", "--need", "갱신", session=SID)
        # Also test 4 peer sessions where the overlapping peer sorts first
        for idx, (pq, psid) in enumerate([("q-a", "p1"), ("q-a", "p2"), ("q-b", "p3"), ("q-c", "p4")]):
            self.turn_on(f"peer-{psid}-0000-4000-8000-00000000000{idx}", pq)
        r = self.hook("session-start", {"session_id": SID, "source": "compact"})
        text = json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"]
        self.assertLessEqual(size(text), 9000)
        self.assertNotIn("여기서 자름", text)
        self.assertIn("## 질문 한글 핵심 질문 분기 q-c (`q-c`)", text)
        self.assertIn("### 사용자 결정 대기", text)
        self.assertIn("### 진행 중인 작업", text)
        self.assertIn("### 최근 결과", text)
        self.assertIn("### 최근 결정", text)
        self.assertIn("[겹침]", text)


if __name__ == "__main__":
    unittest.main()
