"""Each hook, run as Claude Code runs it: `bin/rgraph hook <event>` with the hook's stdin JSON."""

import json
import unittest
from pathlib import Path

from util import ProjectCase, short, size

A, B = "aaaaaaaa-0000-4000-8000-000000000001", "bbbbbbbb-0000-4000-8000-000000000002"


class HookCase(ProjectCase):
    def payload(self, sid: str, event: str, **extra) -> dict:
        """Claude Code's hook input."""
        return {"session_id": sid, "transcript_path": f"/nowhere/{sid}.jsonl", "cwd": str(self.project),
                "permission_mode": "default", "hook_event_name": event, **extra}

    def context(self, r) -> str:
        self.assertEqual(r.returncode, 0, r.stderr)
        return json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"]


class SilentWhenOffTest(HookCase):
    def test_every_hook_is_silent_without_the_mode(self):
        for event, name in (("session-start", "SessionStart"), ("prompt", "UserPromptSubmit"), ("session-end", "SessionEnd")):
            r = self.hook(event, self.payload(A, name, source="compact", prompt="hi"))
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""), event)
        self.assertFalse((Path(self.graph).parent / ".graph").exists())

    def test_silent_after_off(self):
        k = self.turn_on(A, "data-q")
        self.log_append(k, "off")
        r = self.hook("session-start", self.payload(A, "SessionStart", source="compact"))
        self.assertEqual((r.returncode, r.stdout), (0, ""))


class SessionStartTest(HookCase):
    def test_compaction_gets_rules_outline_and_scope(self):
        self.turn_on(A, "data-q")
        text = self.context(self.hook("session-start", self.payload(A, "SessionStart", source="compact")))
        self.assertIn("연구 모드가 켜졌습니다 (질문 `data-q`)", text)
        for token in ("[saved]", "&& CLI check --ids", "--why"):
            self.assertIn(token, text)
        self.assertIn("질문 지도", text)
        self.assertIn("## 질문 `data-q`", text)
        self.assertLessEqual(len(text), 10000)

    def test_a_new_start_of_the_same_session_is_silent(self):
        self.turn_on(A, "data-q")
        for source in ("startup", "clear"):
            r = self.hook("session-start", self.payload(A, "SessionStart", source=source))
            self.assertEqual((r.returncode, r.stdout), (0, ""), source)


class ResumeTest(HookCase):
    def test_resume_reopens_a_conversation_that_only_exited(self):
        k = self.turn_on(A, "data-q")
        self.log_append(k, "ended")
        text = self.context(self.hook("session-start", self.payload(A, "SessionStart", source="resume")))
        self.assertIn("연구 모드가 켜졌습니다 (질문 `data-q`)", text)
        self.assertEqual(self.mode(k), "on")
        last = self.log(k)[-1]
        self.assertEqual((last["e"], last["agent"], last["native"]), ("joined", "claude", A))

    def test_off_stays_off_and_compaction_does_not_reopen(self):
        ka = self.turn_on(A, "data-q")
        self.log_append(ka, "off")
        self.assertEqual(self.hook("session-start", self.payload(A, "SessionStart", source="resume")).stdout, "")
        kb = self.turn_on(B, "data-q")
        self.log_append(kb, "ended")
        self.assertEqual(self.hook("session-start", self.payload(B, "SessionStart", source="compact")).stdout, "")
        self.assertEqual(self.mode(kb), "ended")


class PromptTest(HookCase):
    def test_another_conversations_write_in_scope_is_one_line(self):
        ka = self.turn_on(A, "data-q")
        kb = self.turn_on(B, "model-q")
        self.log_append(kb, "write", ids=["fetch-more-stations", "try-gbm"])
        text = self.context(self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="계속")))
        self.assertIn(f"다른 대화 {short(kb)}가 `fetch-more-stations`를 고쳤습니다", text)
        self.assertEqual(self.log(ka)[-1]["e"], "seen")
        again = self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="또"))
        self.assertEqual(again.stdout, "")

    def test_cross_branch_uses_dependency_notifies_the_dependent_branch(self):
        # `try-gbm` (under model-q) has `uses: ["use-stations"]` (under data-q).
        # When B writes `use-stations`, A working in `model-q` hears about it.
        ka = self.turn_on(A, "model-q")
        kb = self.turn_on(B, "data-q")
        self.log_append(kb, "write", ids=["use-stations"])
        text = self.context(self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="계속")))
        self.assertIn(f"다른 대화 {short(kb)}가 `use-stations`를 고쳤습니다", text)
        self.assertEqual(self.log(ka)[-1]["e"], "seen")

    def test_own_writes_are_not_news(self):
        k = self.turn_on(A, "data-q")
        self.log_append(k, "write", ids=["fetch-more-stations"])
        self.assertEqual(self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="x")).stdout, "")

    def test_changes_keep_branch_three_and_ignore_root_position_rollup(self):
        # Add 3 sibling open branches; A works in all 3 and rolls up a position to root-q.
        for q in ("q1", "q2", "q3", "q-other"):
            self.rgraph("add", "question", q, "--title", q, "--text", f"{q}?", "--under", "root-q")
            self.rgraph("add", "work", f"w-{q}", "--title", f"w-{q}", "--text", f"Work {q}.",
                        "--under", q, "--status", "running")
        self.turn_on(A, "q1")
        for q in ("q1", "q2", "q3"):
            self.rgraph("set", f"w-{q}", "--need", f"need {q}", session=A)
        # Wrap-up rollup position on root-q must NOT expand A's notification scope to q-other!
        self.rgraph("position", "root-q", "루트 요약.", session=A)

        kb = self.turn_on(B, "q1")
        self.log_append(kb, "write", ids=["w-q1", "w-q-other"])
        text = self.context(self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="계속")))
        self.assertIn("`w-q1`", text)        # branch #3 (beyond 2-focus detail cap) STILL notifies!
        self.assertNotIn("`w-q-other`", text)  # root-q rollup did NOT widen scope to unrelated q-other!

        # Compaction's first scope matches latest active focus `q3` (not stale `on q1`), and notes omission.
        self.rgraph("add", "question", "q4", "--title", "q4", "--text", "q4?", "--under", "root-q")
        self.rgraph("add", "work", "w-q4", "--title", "w-q4", "--text", "Work q4.", "--under", "q4", "--status", "running", session=A)
        comp = self.context(self.hook("session-start", self.payload(A, "SessionStart", source="compact")))
        scopes = [l for l in comp.splitlines() if l.startswith("## 질문")]
        self.assertTrue(scopes and "`q4`" in scopes[0], scopes)
        self.assertIn("이 대화가 다룬 다른 질문: `q1`", comp)

    def test_cross_branch_bears_sessionless_writes_and_external_drift(self):
        # 1. Cross-branch `bears`: B adds an outcome on `try-gbm` (under model-q) supporting `stations-beat-satellite` (under data-q).
        ka = self.turn_on(A, "data-q")
        self.assertEqual(self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="baseline")).stdout, "")
        # B has research mode OFF, yet its CLI write still logs to B's file so A sees it while B stays silent & out of other_sessions.
        r = self.rgraph("outcome", "try-gbm", "GBM에서도 관측소 데이터가 우위.", "--supports", "stations-beat-satellite", session=B)
        self.assertEqual(r.returncode, 0, r.stderr)
        # B's own prompt hook stays completely silent (mode off)
        self.assertEqual(self.hook("prompt", self.payload(B, "UserPromptSubmit", prompt="hi")).stdout, "")
        # A's `where --json` does NOT list B in other_sessions (B has no `on` event)
        where_a = json.loads(self.rgraph("where", "--json", session=A).stdout)
        self.assertEqual(where_a["other_sessions"], [])
        # A's prompt hook receives the cross-branch `bears` change notification (NOT a false external drift)!
        text = self.context(self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="next")))
        self.assertIn("`try-gbm`를 고쳤습니다", text)
        self.assertNotIn("외부에서 graph.jsonl이 변경되었습니다", text)

        # 2. Out-of-scope CLI write by another session does NOT trigger false external drift either!
        r_add = self.rgraph("add", "claim", "unrelated-c", "--title", "무관한 주장", "--text", "모델 분기만의 독립 주장.",
                            "--under", "model-q", session=B)
        self.assertEqual(r_add.returncode, 0, r_add.stderr)
        self.assertEqual(self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="check-no-drift")).stdout, "")

        # 3. Direct external edit (e.g. git pull / draft switch) DOES trigger 1-line external drift notice!
        with open(self.graph, "a", encoding="utf-8") as fh:
            fh.write(json.dumps({"id": "pulled-c", "kind": "Claim", "title": "원격 주장", "text": "외부에서 들어온 주장.",
                                 "status": "open", "at": "2026-11-29", "under": "model-q"}, ensure_ascii=False) + "\n")
        drift = self.context(self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="after-pull")))
        self.assertIn("외부에서 graph.jsonl이 변경되었습니다", drift)
        after_drift = self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="after-drift"))
        # Turn 5 triggers the write-gap pulse, NOT a repeat of the external-drift notice
        self.assertNotIn("외부에서 graph.jsonl이 변경되었습니다", after_drift.stdout)

    def test_write_gap_pulse_backoff_reset_time_and_newcomer_budget(self):
        ka = self.turn_on(A, "data-q")
        # Turns 1..4 silent; turn 5 fires first pulse; turns 6..14 silent; turn 15 fires second pulse (+10)
        fired = []
        for turn in range(1, 16):
            r = self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt=f"turn {turn}"))
            if r.stdout:
                fired.append((turn, self.context(r)))
        self.assertEqual([t for t, _ in fired], [5, 15], [t for t, _ in fired])
        self.assertIn("마지막 그래프 기록 이후 5턴 경과", fired[0][1])
        self.assertIn(" rules)", fired[0][1])
        self.assertIn("마지막 그래프 기록 이후 15턴 경과", fired[1][1])
        self.assertEqual([e["e"] for e in self.log(ka)].count("nudge"), 2)

        # A write resets the gap completely -> next 4 turns are silent again, turn 5 fires!
        self.rgraph("set", "fetch-more-stations", "--need", "기록 리셋 확인", session=A)
        for turn in range(1, 5):
            self.assertEqual(self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt=f"post {turn}")).stdout, "")
        r5 = self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="post 5"))
        self.assertIn("5턴 경과", self.context(r5))

        # 6-hour time trigger fires on the very next turn even with seen_since_write == 1
        kb = self.turn_on(B, "data-q", minutes_ago=370)
        rb = self.hook("prompt", self.payload(B, "UserPromptSubmit", prompt="after 6h"))
        txt_b = self.context(rb)
        self.assertIn("약 6시간 경과", txt_b)
        self.assertEqual(self.log(kb)[-1]["e"], "nudge")

        # Newcomer takeover turn skips pulse AND caps combined mode_context + long-ID changes strictly <= 9000 B
        thread = "thread_budget_check"
        kt = self.turn_on("old-claude", "data-q", thread=thread, minutes_ago=500)
        long_ids = []
        for i in range(6):
            lid = f"very-long-record-identifier-number-{i}-" + ("x" * 70)
            long_ids.append(lid)
            self.rgraph("add", "claim", lid, "--title", f"긴 아이디 주장 {i}",
                        "--text", f"아주 긴 한글 설명 문장이 들어 있는 동료 변경 기록 {i}번입니다. " * 2,
                        "--under", "data-q", session=B)
        self.log_append(kb, "write", ids=long_ids)
        rt = self.hook("prompt", self.payload("new-claude", "UserPromptSubmit", prompt="takeover"), thread=thread)
        txt_t = self.context(rt)
        self.assertIn("연구 모드가 켜졌습니다", txt_t)
        self.assertNotIn("연구 모드 켜짐 (", txt_t)  # pulse skipped on newcomer turn
        self.assertLessEqual(size(txt_t), 9000)

    def test_changes_budget_preserves_exact_omitted_count_across_truncation(self):
        self.turn_on(A, "data-q")
        kb = self.turn_on(B, "data-q")
        # 10 long peer records -> truncated first to 6 (+4), then trimmed further by 2,400 B budget
        long_ids = []
        for i in range(10):
            lid = f"peer-change-item-{i:02d}-" + ("z" * 45)
            long_ids.append(lid)
            self.rgraph("add", "claim", lid, "--title", f"동료 변경 {i}",
                        "--text", f"동료 대화에서 기록한 매우 긴 한글 변경 내역 항목 번호 {i:02d}의 핵심 결론 문장입니다.",
                        "--under", "data-q", session=B)
        self.log_append(kb, "write", ids=long_ids)
        text = self.context(self.hook("prompt", self.payload(A, "UserPromptSubmit", prompt="check-counts")))
        shown_items = [l for l in text.splitlines() if l.startswith("- 다른 대화 ")]
        import re
        m = re.search(r"- … (\d+)건 더 — rgraph show <id>", text)
        self.assertIsNotNone(m, text)
        self.assertEqual(len(shown_items) + int(m.group(1)), 10, text)


class SessionEndTest(HookCase):
    def test_end_turns_the_mode_off(self):
        k = self.turn_on(A, "data-q")
        self.hook("session-end", self.payload(A, "SessionEnd", reason="other"))
        self.assertEqual(self.log(k)[-1]["e"], "ended")
        self.assertEqual(self.mode(k), "ended")


class NeverFailsTest(HookCase):
    def test_garbage_stdin(self):
        r = self.rgraph("hook", "prompt", stdin="not json")
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertEqual(len(r.stderr.strip().splitlines()), 1)
        r = self.rgraph("hook", "prompt", "--agent", "antigravity", stdin="not json")
        self.assertEqual((r.returncode, r.stdout.strip()), (0, "{}"))
        self.assertEqual(len(r.stderr.strip().splitlines()), 1)

    def test_broken_graph(self):
        self.turn_on(A, "data-q")
        Path(self.graph).write_text('{"schema":"unknown/v0"}\n')
        r = self.hook("session-start", self.payload(A, "SessionStart", source="resume"))
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertEqual(len(r.stderr.strip().splitlines()), 1)


if __name__ == "__main__":
    unittest.main()
