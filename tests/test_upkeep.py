"""Upkeep of the graph reaches the agent that caused it, without the user asking."""

import json
import unittest

from util import ProjectCase, command_name, size

A, B = "aaaaaaaa-0000-4000-8000-000000000021", "bbbbbbbb-0000-4000-8000-000000000022"


class UpkeepCase(ProjectCase):
    def setUp(self):
        super().setUp()
        self.ok("add", "question", "snow-q", "--text", "눈이 오면 무엇이 달라지는가?", "--under", "root-q")
        self.ok("add", "work", "w-snow", "--text", "적설 구간의 센서를 비교한다.", "--under", "snow-q", "--status", "running")
        self.turn_on(A, "snow-q", minutes_ago=5)
        self.turn_on(B, "snow-q", minutes_ago=5)

    def ok(self, *args: str, session: str | None = None) -> str:
        r = self.rgraph(*args, session=session)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def next_turn(self, sid: str) -> str:
        r = self.hook("prompt", {"session_id": sid, "transcript_path": f"/nowhere/{sid}.jsonl", "cwd": str(self.project),
                                 "permission_mode": "default", "hook_event_name": "UserPromptSubmit", "prompt": "계속"})
        self.assertEqual(r.returncode, 0, r.stderr)
        return json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"] if r.stdout else ""


class NextTurnTest(UpkeepCase):
    HOLD = "CLI position snow-q --hold --covers"

    def test_results_the_position_has_not_taken_in_are_named_until_it_does(self):
        self.ok("position", "snow-q", "적설은 오차를 키운다.", session=A)
        self.assertEqual(self.next_turn(A), "")
        self.ok("outcome", "w-snow", "적설 오차는 2도였다.", session=A)
        told = self.next_turn(A)
        self.assertIn(f"`{self.HOLD} w-snow#o1@", told)
        self.assertIn(f"`CLI={command_name()}`", told)
        self.ok("position", "snow-q", "--hold", "--covers", "w-snow#o1", session=A)
        self.assertEqual(self.next_turn(A), "")

    def test_an_ignored_notice_comes_back_less_and_less_often(self):
        self.ok("position", "snow-q", "적설은 오차를 키운다.", session=A)
        self.ok("outcome", "w-snow", "적설 오차는 2도였다.", session=A)
        self.assertEqual([t for t in range(1, 17) if self.HOLD in self.next_turn(A)], [1, 2, 4, 8, 16])

    def test_results_linked_to_no_claim_are_counted(self):
        self.ok("add", "claim", "snow-hurts", "--text", "적설은 오차를 키운다.", "--under", "snow-q", session=A)
        self.ok("position", "snow-q", "적설은 오차를 키운다.", session=A)
        self.ok("outcome", "w-snow", "적설 오차는 2도였다.", "--supports", "snow-hurts", session=A)
        self.assertNotIn("연결 안 된", self.next_turn(A))
        self.ok("outcome", "w-snow", "히터를 켜도 그대로였다.", session=A)
        self.assertIn("연결 안 된 결과 1개", self.next_turn(A))

    def test_a_long_backlog_stays_within_a_small_budget(self):
        for i in range(5):
            q, w = f"q-{i}-{'long-' * 10}question", f"w-{i}-{'long-' * 10}work"
            self.ok("add", "question", q, "--text", "무엇이 달라지는가?", "--under", "root-q", session=A)
            self.ok("position", q, "모른다.", session=A)
            self.ok("add", "work", w, "--text", "비교한다.", "--under", q, session=A)
            for n in range(12):
                self.ok("outcome", w, f"{n}도였다.", session=A)
        told = self.next_turn(A)
        self.assertIn("결과 12개", told)
        self.assertRegex(told, r"질문 \d개 더")
        self.assertLessEqual(size(told), 1200)

    def test_the_named_command_does_not_review_a_result_it_did_not_name(self):
        self.ok("position", "snow-q", "적설은 오차를 키운다.", session=A)
        self.ok("outcome", "w-snow", "적설 오차는 2도였다.", session=A)
        self.ok("outcome", "w-snow", "녹은 뒤에는 오차가 줄었다.", session=B)
        self.ok("position", "snow-q", "--hold", "--covers", "w-snow#o1", session=A)
        self.assertIn(f"`{self.HOLD} w-snow#o2@", self.next_turn(B))

    def test_a_question_with_results_and_no_position_asks_for_one(self):
        self.assertEqual(self.next_turn(A), "")
        self.ok("outcome", "w-snow", "적설 오차는 2도였다.", session=A)
        told = self.next_turn(A)
        self.assertIn('`CLI position snow-q "…" --covers w-snow#o1@', told)
        self.assertNotIn("--hold", told)

    def test_only_the_conversation_that_recorded_the_result_is_told(self):
        self.ok("position", "snow-q", "적설은 오차를 키운다.", session=A)
        self.ok("add", "claim", "snow-hurts", "--text", "적설은 오차를 키운다.", "--under", "snow-q", session=B)
        self.ok("outcome", "w-snow", "적설 오차는 2도였다.", session=A)
        self.assertIn(self.HOLD, self.next_turn(A))
        self.assertNotIn(self.HOLD, self.next_turn(B))

    def test_a_closed_question_needs_no_upkeep(self):
        self.ok("position", "snow-q", "적설은 오차를 키운다.", session=A)
        self.ok("outcome", "w-snow", "적설 오차는 2도였다.", session=A)
        self.assertIn(self.HOLD, self.next_turn(A))
        self.ok("set", "snow-q", "--status", "parked", session=A)
        self.assertNotIn(self.HOLD, self.next_turn(A))


class EveryViewTest(UpkeepCase):
    def assert_all_views_notice(self, *when: str):
        def views() -> tuple[bool, ...]:
            wrap = json.loads(self.ok("where", "--json", session=A))["wrap"]
            return (
                "검토 대기 결과" in self.ok("scope", "snow-q"),
                any("`snow-q`" in l and "입장" in l for l in self.ok("check", "--all").splitlines()),
                any("`snow-q`" in l and "[낡음]" in l for l in self.ok("outline").splitlines()),
                any("`snow-q`" in w for w in wrap),
            )

        self.ok("outcome", "w-snow", "적설 오차는 2도였다.", session=A)
        self.ok("position", "snow-q", "적설은 오차를 키운다.", session=A)
        self.assertEqual(views(), (False,) * 4)
        self.ok("outcome", "w-snow", "녹은 뒤에도 오차가 남았다.", *when, session=A)
        self.assertEqual(views(), (True,) * 4)

    def test_a_later_result_of_the_same_day_is_unreviewed(self):
        self.assert_all_views_notice()

    def test_a_result_recorded_later_under_an_earlier_date_is_unreviewed(self):
        self.assert_all_views_notice("--at", "2026-01-02")


if __name__ == "__main__":
    unittest.main()
