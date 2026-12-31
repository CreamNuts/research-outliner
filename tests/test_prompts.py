"""What a write tells the agent to do next."""

import json
import unittest

from util import ProjectCase

SID = "abcd1234-0000-4000-8000-000000000010"


class PromptCase(ProjectCase):
    def setUp(self):
        super().setUp()
        self.ok("add", "question", "snow-q", "--text", "눈이 오면 무엇이 달라지는가?", "--under", "root-q")

    def ok(self, *args: str, stdin: str = "") -> str:
        r = self.rgraph(*args, stdin=stdin)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def apply(self, *ops: dict) -> str:
        return self.ok("apply", stdin=json.dumps({"ops": list(ops)}))


class AmendedAfterReviewTest(PromptCase):
    HOLD = "rgraph position snow-q --hold"

    def setUp(self):
        super().setUp()
        self.ok("add", "work", "w-snow", "--text", "적설 구간의 센서를 비교한다.", "--under", "snow-q")
        self.ok("position", "snow-q", "적설은 오차를 키운다.", "--at", "2026-01-01")
        self.ok("outcome", "w-snow", "적설 오차는 2도였다.", "--at", "2026-01-02")
        self.ok("position", "snow-q", "--hold")

    def snow_warnings(self) -> str:
        return "\n".join(l for l in self.ok("check").splitlines() if "`snow-q`" in l)

    def test_rewording_a_reviewed_outcome_says_the_review_is_open_again(self):
        out = self.ok("outcome", "w-snow", "--amend", "o1", "적설 오차는 2.4도였다.")
        self.assertIn(self.HOLD, out)
        warned = self.snow_warnings()
        self.assertIn("수정됨", warned)
        self.assertIn(self.HOLD, warned)
        self.ok("position", "snow-q", "--hold")
        self.assertEqual(self.snow_warnings(), "")

    def test_rewording_an_outcome_older_than_the_position_is_also_warned_about(self):
        self.ok("position", "snow-q", "적설은 오차를 두 배로 키운다.", "--at", "2026-01-03")
        self.assertEqual(self.snow_warnings(), "")
        self.rgraph("on", "snow-q", session=SID)
        self.rgraph("outcome", "w-snow", "--amend", "o1", "적설 오차는 2.4도였다.", session=SID)
        self.assertIn(self.HOLD, self.snow_warnings())
        wrap = json.loads(self.rgraph("where", "--json", session=SID).stdout)["wrap"]
        told = [w for w in wrap if "`snow-q`" in w]
        self.assertEqual(len(told), 1)
        self.assertIn("수정되었습니다", told[0])
        self.assertIn(self.HOLD, told[0])

    def test_a_link_added_to_a_reviewed_outcome_keeps_the_review(self):
        self.ok("add", "claim", "snow-hurts", "--text", "적설은 오차를 키운다.", "--under", "snow-q")
        self.assertNotIn(self.HOLD, self.ok("outcome", "w-snow", "--amend", "o1", "--supports", "snow-hurts"))
        self.assertEqual(self.snow_warnings(), "")

    def test_a_new_outcome_is_not_reported_as_an_amended_one(self):
        self.ok("outcome", "w-snow", "--amend", "o1", "적설 오차는 2.4도였다.")
        self.ok("outcome", "w-snow", "다시 재니 3도였다.", "--at", "2026-01-03")
        warned = self.snow_warnings()
        self.assertIn("2026-01-03", warned)
        self.assertNotIn("수정됨", warned)

    def test_apply_says_it_unless_the_batch_reviews_the_new_wording(self):
        amend = {"op": "outcome_amend", "work": "w-snow", "target": "o1", "text": "적설 오차는 2.4도였다."}
        self.assertEqual(self.apply(amend).count(self.HOLD), 1)
        amend["text"] = "적설 오차는 2.5도였다."
        self.assertNotIn(self.HOLD, self.apply(amend, {"op": "position", "question": "snow-q", "hold": True}))


class MissingCriterionTest(PromptCase):
    def start(self, wid: str, *extra: str) -> str:
        return self.ok("add", "work", wid, "--text", "적설 구간을 잰다.", "--under", "snow-q", *extra)

    def test_a_work_started_without_a_criterion_is_told_how_to_add_one(self):
        self.assertIn('rgraph set w-a --expect "…"', self.start("w-a", "--status", "running"))
        self.assertNotIn("--expect", self.start("w-b", "--status", "running", "--expect", "1도 이내"))

    def test_a_planned_work_is_told_when_it_starts(self):
        self.assertNotIn("--expect", self.start("w-a"))
        self.assertIn('rgraph set w-a --expect "…"', self.ok("set", "w-a", "--status", "running"))
        self.assertNotIn("--expect", self.ok("set", "w-a", "--title", "적설 측정"))

    def test_apply_names_a_work_once_when_the_batch_adds_and_starts_it(self):
        out = self.apply({"op": "add", "kind": "work", "id": "w-a", "text": "적설 구간을 잰다.", "under": "snow-q"},
                         {"op": "set", "id": "w-a", "status": "running"})
        line = next(l for l in out.splitlines() if "--expect" in l)
        self.assertEqual(line.count("`w-a`"), 1)
        self.assertIn('rgraph set w-a --expect "…"', line)

    def test_apply_names_the_works_that_have_no_result_yet(self):
        work = {"op": "add", "kind": "work", "text": "적설 구간을 잰다.", "under": "snow-q", "status": "running"}
        out = self.apply({**work, "id": "w-a"}, {**work, "id": "w-b"}, {**work, "id": "w-c", "expect": "1도 이내"},
                         {**work, "id": "w-d"}, {"op": "outcome", "work": "w-d", "text": "1도였다."})
        line = next(l for l in out.splitlines() if "--expect" in l)
        self.assertIn("`w-a`, `w-b`", line)
        for other in ("w-c", "w-d"):
            self.assertNotIn(other, line)


class WordingTest(PromptCase):
    def test_a_long_outcome_is_told_where_the_numbers_go(self):
        self.ok("add", "work", "w-snow", "--text", "적설 구간의 센서를 비교한다.", "--under", "snow-q")
        long = "적설 구간에서 센서 오차가 커졌다. " * 12
        for out in (self.ok("outcome", "w-snow", long), self.ok("outcome", "w-snow", "--amend", "o1", long + "끝."), self.ok("check")):
            advice = next(l for l in out.splitlines() if "outcome이" in l and "이하 권장" in l)
            self.assertIn("`--detail`", advice)
            self.assertIn("비교 기준", advice)

    def test_a_refused_set_option_shows_the_ones_that_add_to_a_list(self):
        r = self.rgraph("set", "snow-q", "--add-ref", "a.json")
        self.assertEqual(r.returncode, 2)
        for option in ("[--ref P]", "[--uses ID]"):
            self.assertIn(option, r.stderr)


if __name__ == "__main__":
    unittest.main()
