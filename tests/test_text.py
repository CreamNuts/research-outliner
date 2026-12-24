"""What the agent reads: outline, scope, show and the context research mode injects."""

import json
import re
import shlex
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
        for part in ("## 질문 `data-q` [open]", "현재 입장 (2026-11-20)", "### 이전 입장", "### 사용자 결정 대기",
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


class BranchViewTest(ProjectCase):
    def test_scope_shows_the_path_and_the_evidence_under_each_claim(self):
        self.rgraph("add", "question", "winter-q", "--title", "겨울 오차", "--text", "겨울에도 관측소가 나은가?", "--under", "data-q")
        self.rgraph("position", "root-q", "관측소 입력을 기본으로 예보한다.", "--at", "2026-12-10")
        self.rgraph("add", "claim", "winter-holds", "--text", "겨울에도 관측소 오차가 더 작다.", "--under", "winter-q")
        self.rgraph("add", "work", "w-up", "--text", "평지 비교.", "--under", "winter-q")
        self.rgraph("outcome", "w-up", "평지에서는 오차가 절반이었다.", "--supports", "winter-holds", "--at", "2026-12-10")
        self.rgraph("add", "work", "w-down", "--text", "산지 비교.", "--under", "winter-q")
        self.rgraph("outcome", "w-down", "산지에서는 위성이 더 정확했다.", "--weakens", "winter-holds", "--at", "2026-12-11")
        self.rgraph("add", "work", "w-loose", "--text", "센서 점검.", "--under", "winter-q")
        self.rgraph("outcome", "w-loose", "센서 두 대가 멈춰 있었다.", "--at", "2026-12-12")
        text = self.rgraph("scope", "winter-q").stdout
        self.assertIn("상위: `root-q` > `data-q`", text)
        self.assertNotIn("관측소 입력을 기본으로 예보한다.", text)
        self.rgraph("add", "claim", "newer-claim", "--text", "센서는 매달 점검해야 한다.", "--under", "winter-q")
        ordered = self.rgraph("scope", "winter-q").stdout
        self.assertLess(ordered.index("- `winter-holds`"), ordered.index("- `newer-claim`"))
        self.assertIn("(지지 1 · 약화 1) · 엇갈림", text)
        self.assertIn("  반박 `w-down#o1` 2026-12-11: 산지에서는 위성이 더 정확했다.", text)
        self.assertIn("  지지 `w-up#o1` 2026-12-10: 평지에서는 오차가 절반이었다.", text)

        self.rgraph("set", "winter-holds", "--status", "refuted")
        refuted = self.rgraph("scope", "winter-q").stdout.split("### 기각된 주장 (재시도 주의)")[1]
        self.assertIn("  반박 `w-down#o1`", refuted)
        self.assertNotIn("엇갈림", refuted)

    def test_scope_names_only_linked_records_of_other_branches(self):
        self.rgraph("add", "claim", "calm-days", "--text", "바람이 약한 날에는 차이가 없다.", "--under", "model-q")
        self.rgraph("add", "claim", "windy-days", "--text", "바람이 센 날에만 차이가 난다.", "--under", "model-q")
        self.rgraph("set", "stations-beat-satellite", "--uses", "calm-days")
        linked = self.rgraph("scope", "data-q").stdout.split("### 연결된 다른 가지")[1]
        self.assertIn("- `calm-days` [Claim open] 바람이 약한 날에는 차이가 없다. (연결: `stations-beat-satellite`)", linked)
        self.assertNotIn("windy-days", linked)

        self.rgraph("add", "decision", "buy-more", "--text", "관측소를 늘린다.", "--under", "model-q", "--on", "compare-sources",
                    "--why", "북쪽이 비어 있다.")
        self.rgraph("add", "claim", "refined", "--text", "관측소 우위는 평지에 한한다.", "--under", "model-q",
                    "--replaces", "stations-beat-satellite:범위를 좁힘")
        incoming = self.rgraph("scope", "data-q").stdout.split("### 연결된 다른 가지")[1]
        self.assertIn("- `buy-more` [Decision made]", incoming)
        self.assertIn("- `refined` [Claim open]", incoming)

    def test_linked_works_show_results_and_decisions_on_the_question_come_first(self):
        self.rgraph("outcome", "try-gbm", "트리 모델은 과적합으로 실패했다.", "--done")
        self.rgraph("set", "stations-beat-satellite", "--uses", "try-gbm")
        self.rgraph("add", "decision", "close-data", "--text", "자료 가지를 접을지 정한다.", "--under", "root-q", "--status", "pending",
                    "--on", "data-q")
        linked = self.rgraph("scope", "data-q").stdout.split("### 연결된 다른 가지")[1]
        self.assertIn("- `try-gbm` [Work done] 결과: 트리 모델은 과적합으로 실패했다.", linked)
        self.assertLess(linked.index("`close-data` [Decision pending]"), linked.index("- `try-gbm`"))

    def test_a_deep_path_never_crowds_out_the_branch_itself(self):
        parent = "data-q"
        for i in range(6):
            self.rgraph("add", "question", f"deep-{i}", "--title", f"깊은 질문 {i}", "--text", f"깊이 {i}의 질문인가?", "--under", parent)
            self.rgraph("position", f"deep-{i}", f"깊이 {i}의 입장은 " + "관측 자료를 더 모아야 분명해진다는 것이다 " * 5)
            parent = f"deep-{i}"
        self.rgraph("add", "decision", "deep-choice", "--text", "센서를 바꿀지 정한다.", "--under", parent, "--status", "pending")
        out = self.rgraph("on", parent, session=SID).stdout
        self.assertLessEqual(size(out), 9000)
        self.assertIn("현재 입장", out)
        self.assertIn("`deep-choice`", out)
        self.assertIn("깊은 질문 0 (`deep-0`)", out)
        self.assertNotIn("여기서 자름", out)


class LineOfWorkTest(ProjectCase):
    def setUp(self):
        super().setUp()
        self.rgraph("add", "question", "snow-q", "--text", "눈이 오면 무엇이 달라지는가?", "--under", "root-q")

    def work(self, wid: str, day: int, result: str, *extra: str, under: str = "snow-q") -> None:
        at = f"2026-12-{day:02d}"
        self.assertEqual(self.rgraph("add", "work", wid, "--text", f"{wid} 실행.", "--under", under, "--at", at, *extra).returncode, 0)
        self.assertEqual(self.rgraph("outcome", wid, result, "--at", at, "--done").returncode, 0)

    def section(self, title: str) -> str:
        return self.rgraph("scope", "snow-q").stdout.split(f"### {title}")[1].split("\n\n")[0]

    def test_scope_follows_the_newest_work_back_and_keeps_dead_ends_beside_it(self):
        self.work("baseline", 1, "기준 오차는 3도였다.")
        self.work("try-shield", 2, "가림막은 오차를 줄이지 못했다.", "--uses", "baseline")
        self.work("try-heater", 3, "히터는 오차를 1도로 줄였다.", "--uses", "baseline")
        self.work("tune-heater", 4, "온도를 낮춰도 유지됐다.", "--uses", "try-heater")
        line = self.section("실험 흐름")
        order = [line.index(f"`{w}`") for w in ("tune-heater", "try-heater", "baseline")]
        self.assertEqual(order, sorted(order))
        self.assertIn("기준 오차는 3도였다.", line)
        self.assertNotIn("try-shield", line)
        self.assertIn("`try-shield`: 가림막은 오차를 줄이지 못했다. ← `baseline`", self.section("최근 결과"))

    def test_resuming_a_crowded_branch_shows_every_part_of_it(self):
        self.rgraph("position", "snow-q", "히터 방식으로 간다.", "--at", "2026-12-01")
        for i in range(12):
            self.work(f"try-{i}", 2 + i, f"조건 {i}의 겨울 산간 구간에서 관측 오차가 기준보다 작아지는지 재 봤고 1.{i}도였다.",
                      *(("--uses", f"try-{i - 1}") if i % 2 else ()))
            self.rgraph("add", "claim", f"claim-{i}", "--under", "snow-q", "--status", "refuted" if i == 3 else "supported",
                        "--text", f"겨울 산간 구간의 관측 오차는 조건 {i}을 바꿔도 기준보다 일관되게 작게 유지된다.")
            self.rgraph("add", "question", f"other-{i}", "--under", "data-q",
                        "--text", f"다른 가지에서 {i}번째 자료를 더하면 여름 해안 구간의 예측 오차가 눈에 띄게 줄어드는가?")
        self.rgraph("add", "work", "run-now", "--text", "새 조건을 재고 있다.", "--under", "snow-q", "--status", "running",
                    "--need", "다음 조건을 고른다.", "--expect", "1도 미만", "--uses", "try-11")
        self.rgraph("add", "decision", "ask-budget", "--text", "예산을 늘릴까?", "--under", "snow-q", "--status", "pending")
        for q in ("data-q", "root-q", "snow-q"):
            self.turn_on(SID, q)
        hook = self.hook("session-start", {"session_id": SID, "source": "compact"}).stdout
        for out in (self.rgraph("on", session=SID).stdout, json.loads(hook)["hookSpecificOutput"]["additionalContext"]):
            self.assertLessEqual(size(out), 9000)
            for part in ("히터 방식으로 간다.", "`run-now`", "`ask-budget`", "`claim-3`", "### 실험 흐름", "### 최근 결과",
                         "### 살아 있는 주장", "다른 가지에서 0번째 자료"):
                self.assertIn(part, out)
        self.assertRegex(out, "이 대화가 다룬 다른 질문: .*`data-q`")

    def test_a_claim_or_decision_leads_back_to_the_work_behind_it(self):
        self.work("try-heater", 1, "히터는 오차를 1도로 줄였다.")
        self.rgraph("add", "claim", "heater-helps", "--text", "히터가 오차를 줄인다.", "--under", "snow-q", "--supported-by", "try-heater")
        self.work("repeat-heater", 3, "다른 지역에서도 줄었다.", "--uses", "heater-helps")
        self.rgraph("outcome", "repeat-heater", "산지에서도 줄었다.", "--supports", "heater-helps", "--at", "2026-12-03")
        line = self.section("실험 흐름")
        self.assertLess(line.index("`repeat-heater`"), line.index("`try-heater`"))

        self.rgraph("add", "decision", "keep-heater", "--text", "히터를 기본으로 쓴다.", "--under", "snow-q", "--on", "repeat-heater",
                    "--why", "두 번 확인했다.")
        self.work("ship-heater", 5, "설치를 마쳤다.", "--uses", "keep-heater")
        self.assertIn("`repeat-heater`", self.section("실험 흐름").split("`ship-heater`")[1])

    def test_a_line_takes_one_step_into_another_branch_and_no_further(self):
        self.work("far-origin", 1, "먼 가지의 첫 결과.", under="data-q")
        self.work("far-result", 2, "먼 가지의 둘째 결과.", "--uses", "far-origin", under="data-q")
        self.work("near-result", 3, "이 가지의 결과.", "--uses", "far-result")
        out = self.rgraph("scope", "snow-q").stdout
        self.assertIn("`far-result` [done, 2026-12-02] (다른 가지 `data-q`)", out)
        self.assertNotIn("far-origin", out)

    def test_a_wrong_link_can_be_taken_back(self):
        self.work("baseline", 1, "기준 오차는 3도였다.")
        self.work("try-heater", 2, "히터는 오차를 1도로 줄였다.", "--uses", "baseline")
        self.rgraph("add", "claim", "heater-helps", "--text", "히터가 오차를 줄인다.", "--under", "snow-q", "--weakened-by", "try-heater")
        flipped = self.rgraph("outcome", "try-heater", "--amend", "o1", "--unlink", "heater-helps", "--supports", "heater-helps")
        self.assertEqual(flipped.returncode, 0, flipped.stderr)
        self.assertIn("(지지 1)", self.rgraph("scope", "snow-q").stdout)
        self.assertEqual(self.rgraph("set", "try-heater", "--rm-uses", "baseline").returncode, 0)
        self.assertNotIn("실험 흐름", self.rgraph("scope", "snow-q").stdout)

        before = Path(self.graph).read_text(encoding="utf-8")
        for args in (("set", "try-heater", "--rm-uses", "baseline"), ("outcome", "try-heater", "--amend", "o1", "--unlink", "use-stations"),
                     ("outcome", "try-heater", "새 결과.", "--unlink", "heater-helps")):
            self.assertEqual(self.rgraph(*args).returncode, 1, args)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)

        ops = {"ops": [{"op": "outcome_amend", "work": "try-heater", "target": "o1", "unlink": ["heater-helps"]},
                       {"op": "set", "id": "try-heater", "uses": ["baseline"]},
                       {"op": "set", "id": "try-heater", "remove_uses": ["baseline"]}]}
        applied = self.rgraph("apply", stdin=json.dumps(ops))
        self.assertEqual(applied.returncode, 0, applied.stderr)
        out = self.rgraph("scope", "snow-q").stdout
        self.assertNotIn("(지지 1)", out)
        self.assertNotIn("실험 흐름", out)

    def test_the_named_work_comes_before_one_guessed_from_a_claim(self):
        self.work("baseline", 1, "기준 오차는 3도였다.")
        self.rgraph("add", "claim", "icing", "--text", "결빙이 원인이다.", "--under", "snow-q")
        self.work("side-check", 2, "결빙은 드물었다.", "--uses", "baseline")
        self.rgraph("outcome", "side-check", "--amend", "o1", "--weakens", "icing")
        self.work("far-check", 2, "다른 가지 결과.", under="data-q")
        self.work("next-step", 3, "히터가 통했다.", "--uses", "baseline", "--uses", "icing", "--uses", "far-check")
        line = self.section("실험 흐름")
        self.assertIn("`next-step` [done, 2026-12-03] · 함께 근거로: `icing`, `far-check`", line)
        self.assertIn("- `baseline`", line)
        self.assertNotIn("- `side-check`", line)

    def test_a_newer_work_without_a_past_leaves_the_line_in_place(self):
        self.work("baseline", 1, "기준 오차는 3도였다.")
        self.work("try-heater", 2, "히터는 오차를 1도로 줄였다.", "--uses", "baseline")
        self.work("clean-disk", 3, "디스크를 비웠다.")
        self.assertIn("`try-heater`", self.section("실험 흐름"))
        self.assertIn("`clean-disk`", self.section("최근 결과"))

    def test_a_tried_work_shows_its_newest_outcome_and_the_verdict_before_it(self):
        self.rgraph("add", "claim", "heater-helps", "--text", "히터가 오차를 줄인다.", "--under", "snow-q")
        self.work("try-heater", 1, "히터는 오차를 1도로 줄였다.")
        self.rgraph("outcome", "try-heater", "--amend", "o1", "--supports", "heater-helps")
        self.rgraph("outcome", "try-heater", "평가 오류로 앞 결과는 무효다.", "--at", "2026-12-02")
        tried = self.section("최근 결과")
        self.assertIn("- 2026-12-02 `try-heater`: 평가 오류로 앞 결과는 무효다.", tried)
        self.assertIn("  앞선 판정 2026-12-01: 히터는 오차를 1도로 줄였다. → supports `heater-helps`", tried)

    def test_running_and_given_up_works_say_what_they_came_from(self):
        self.work("baseline", 1, "기준 오차는 3도였다.")
        self.rgraph("add", "work", "try-radar", "--text", "레이더를 붙인다.", "--under", "snow-q", "--status", "dropped", "--uses", "baseline",
                    "--append-detail", "사용 허가를 받지 못해 중단.")
        self.rgraph("add", "claim", "icing", "--text", "결빙이 원인이다.", "--under", "snow-q")
        self.rgraph("add", "work", "try-heater", "--text", "히터를 켠다.", "--under", "snow-q", "--status", "running", "--uses", "icing")
        tried = self.section("최근 결과")
        self.assertRegex(tried, r"`try-radar` \[dropped, .*사용 허가를 받지 못해 중단\. ← `baseline`")
        self.assertIn("  이어받음: `icing`", self.section("진행 중인 작업"))

    def test_works_that_name_each_other_do_not_loop(self):
        self.work("first", 1, "첫 결과.")
        self.work("second", 2, "둘째 결과.", "--uses", "first")
        self.rgraph("set", "first", "--uses", "second")
        self.assertEqual(self.section("실험 흐름").count("\n- "), 2)

    def test_a_new_work_that_names_nothing_is_offered_the_recent_ones(self):
        first = self.rgraph("add", "work", "first", "--text", "첫 실행.", "--under", "snow-q").stdout
        self.assertNotIn("이어받은 앞 기록 없음", first)
        second = self.rgraph("add", "work", "second", "--text", "둘째 실행.", "--under", "snow-q").stdout
        self.assertIn("  - `first` [planned]", second)
        self.assertIn("rgraph set second --uses <id>", second)
        self.assertNotIn("compare-sources", second)
        linked = self.rgraph("add", "work", "third", "--text", "셋째 실행.", "--under", "snow-q", "--uses", "second").stdout
        self.assertNotIn("이어받은 앞 기록 없음", linked)
        ops = {"ops": [{"op": "add", "kind": "work", "id": "fourth", "text": "넷째 실행.", "under": "snow-q"}]}
        self.assertIn("rgraph set fourth --uses <id>", self.rgraph("apply", stdin=json.dumps(ops)).stdout)


class UnlinkedOutcomeTest(ProjectCase):
    def setUp(self):
        super().setUp()
        self.rgraph("add", "question", "snow-q", "--text", "눈이 오면 무엇이 달라지는가?", "--under", "root-q")
        self.rgraph("add", "work", "w-snow", "--text", "적설 구간의 센서를 비교한다.", "--under", "snow-q")

    def claim(self, cid: str, text: str, under: str = "snow-q", *extra: str) -> None:
        self.assertEqual(self.rgraph("add", "claim", cid, "--text", text, "--under", under, *extra).returncode, 0)

    def follow(self, printed: str, flag: str, cid: str) -> None:
        command = next(c for c in re.findall(r"`rgraph ([^`]+)`", printed) if flag in c)
        args = [cid if a in ("<id>", "<claim>") else "센서 히터가 적설 오차를 줄인다." if a == "…" else a for a in shlex.split(command)]
        done = self.rgraph(*args)
        self.assertEqual(done.returncode, 0, done.stderr)

    def scope_section(self, heading: str) -> str:
        return self.rgraph("scope", "snow-q").stdout.split(f"### {heading}")[1].split("### ")[0]

    def test_the_offered_command_records_what_the_outcome_showed_as_a_new_claim(self):
        out = self.rgraph("outcome", "w-snow", "Heating the sensor halved the error.").stdout
        self.follow(out, "--supported-by", "heater-helps")
        live = self.scope_section("살아 있는 주장")
        self.assertIn("`heater-helps`) [supported]", live)
        self.assertIn("`w-snow#o1`", live)

    def test_the_offered_command_records_a_failed_idea_among_the_refuted_claims(self):
        out = self.rgraph("outcome", "w-snow", "Heating the sensor changed nothing.").stdout
        self.follow(out, "--weakened-by", "heater-helps")
        refuted = self.scope_section("기각된 주장")
        self.assertIn("`heater-helps`) [refuted]", refuted)
        self.assertIn("`w-snow#o1`", refuted)

    def test_a_linked_outcome_is_recorded_without_a_prompt(self):
        self.claim("heater-helps", "센서 히터를 켜면 적설 오차가 줄어든다.")
        linked = self.rgraph("outcome", "w-snow", "다시 재도 같았다.", "--weakens", "heater-helps").stdout
        self.assertNotIn("연결 없음", linked)

    def test_only_the_live_claims_a_work_builds_on_are_named(self):
        self.claim("heater-helps", "센서 히터를 켜면 적설 오차가 줄어든다.")
        self.claim("power-is-enough", "전력은 충분하다.")
        self.claim("heater-dropped", "센서 히터는 적설 오차와 무관하다.", "snow-q", "--status", "refuted")
        self.rgraph("set", "w-snow", "--uses", "power-is-enough", "--uses", "heater-dropped")
        out = self.rgraph("outcome", "w-snow", "센서의 히터를 켜도 적설 오차가 그대로였다.").stdout
        self.assertIn("  - `power-is-enough` [open]", out)
        for other in ("heater-helps", "heater-dropped"):
            self.assertNotIn(other, out)
        self.assertIn("rgraph outcome w-snow --amend o1 --supports|--weakens <claim>", out)

    def test_apply_keeps_a_large_batch_short_and_a_dry_run_silent(self):
        self.claim("heater-helps", "센서 히터를 켜면 적설 오차가 줄어든다.")
        ops = json.dumps({"ops": [{"op": "outcome", "work": "w-snow", "text": f"센서 히터 측정 {i}번은 {i}도였다."} for i in range(20)]})
        self.assertNotIn("연결 없음", self.rgraph("apply", "--dry-run", stdin=ops).stdout)
        out = self.rgraph("apply", stdin=ops).stdout
        self.assertEqual(out.count("연결 없음:"), 2)
        self.assertIn("기록 18건 더", out)

    def test_apply_judges_links_after_the_whole_batch(self):
        outcome = {"op": "outcome", "work": "w-snow", "text": "히터를 켜자 오차가 줄었다."}
        claim = {"op": "add", "kind": "claim", "id": "heater-ok", "text": "히터가 오차를 줄인다.", "under": "snow-q",
                 "supported_by": ["w-snow"]}
        both = self.rgraph("apply", stdin=json.dumps({"ops": [outcome, claim]}))
        self.assertEqual(both.returncode, 0, both.stderr)
        self.assertNotIn("연결 없음", both.stdout)
        alone = self.rgraph("apply", stdin=json.dumps({"ops": [outcome]}))
        self.assertIn("--supported-by w-snow#o2`", alone.stdout.split("연결 없음:")[1])


class BigScopeTest(BigCase):
    def test_budget_with_follow_up_command(self):
        text = self.out("scope", "q0")
        self.assertLessEqual(size(text), 10240)
        for kind in ("work", "claim"):
            self.assertIn(f"rgraph find --kind {kind} --under q0", text)
            self.assertLessEqual(size(self.out("find", "--kind", kind, "--under", "q0")), 9000)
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

    def test_unfocused_compaction_asks_for_a_branch_within_hook_budget(self):
        self.turn_on(SID)
        r = self.hook("session-start", {"session_id": SID, "source": "compact"})
        text = json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"]
        self.assertLessEqual(size(text), 9000)
        self.assertIn("### 가지 고르기", text)
        self.assertNotIn("`d-pending`", text)

    def test_looking_up_a_record_does_not_choose_its_branch(self):
        self.turn_on(SID)
        self.assertEqual(self.rgraph("show", "d-pending", session=SID).returncode, 0)
        r = self.hook("session-start", {"session_id": SID, "source": "compact"})
        self.assertIn("### 가지 고르기", json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"])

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
