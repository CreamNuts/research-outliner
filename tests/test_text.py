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


if __name__ == "__main__":
    unittest.main()
