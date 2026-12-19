"""Research mode in Claude Code, Codex and Antigravity, and in a T3 Code thread that changes agent.

Hook payloads are shaped like each agent's: Claude Code's and Codex's snake_case input (Codex adds
`turn_id` to turn events, `model` and `permission_mode` to SessionStart, keeps `rollout-` transcripts
and sets PLUGIN_ROOT for plugin hooks), Antigravity's camelCase input with `--agent antigravity`."""

import json
import math
import unittest
from pathlib import Path

from test_text import big_graph
from util import ROOT, ProjectCase, file_name, key, short

C = "c1a0de00-0000-4000-8000-000000000001"  # Claude Code session
X = "019ec558-fae9-7140-b737-a4bbb3f8e46f"  # Codex thread
G = "5bf10faf-f42c-4865-93d5-bdd71393514a"  # Antigravity conversation
T = "thread_7.b"  # T3 Code thread

CODEX_ENV = {"PLUGIN_ROOT": str(ROOT), "CLAUDE_PLUGIN_ROOT": str(ROOT)}


class AgentCase(ProjectCase):
    def claude(self, sid: str, event: str, **extra) -> dict:
        return {"session_id": sid, "transcript_path": str(self.user_home / ".claude" / "projects" / "-p" / f"{sid}.jsonl"),
                "cwd": str(self.project), "permission_mode": "default", "hook_event_name": event, **extra}

    def rollout(self, sid: str) -> str:
        return str(self.user_home / ".codex" / "sessions" / "2026" / "11" / "27" / f"rollout-2026-11-27T05-00-00-{sid}.jsonl")

    def codex(self, sid: str, event: str, **extra) -> dict:
        base = {"session_id": sid, "transcript_path": self.rollout(sid), "cwd": str(self.project), "hook_event_name": event}
        if event == "SessionEnd":
            return {**base, "reason": "other", **extra}
        base.update(model="codex-test", permission_mode="default")
        if event != "SessionStart":
            base.update(turn_id="019ec558-7aed-7b63-9f90-d2d4ab000001")
        return {**base, **extra}

    def agy(self, cid: str, event: str, **extra) -> dict:
        app = self.user_home / ".gemini" / "antigravity-acp"
        return {"conversationId": cid, "workspacePaths": [str(self.project)],
                "transcriptPath": str(app / "brain" / cid / ".system_generated" / "logs" / "transcript.jsonl"),
                "artifactDirectoryPath": str(app / "brain" / cid), "modelName": "auto", "lastUserInput": "",
                "hookEventName": event, "cwd": str(self.project), **extra}

    def context(self, r) -> str:
        self.assertEqual(r.returncode, 0, r.stderr)
        return json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"]

    def injected(self, r) -> str:
        """What Antigravity injects; empty when the hook printed `{}`."""
        self.assertEqual(r.returncode, 0, r.stderr)
        out = json.loads(r.stdout)
        return "\n".join(s["systemMessage"]["systemMessage"] for s in out.get("injectSteps", []))

    def logs(self) -> list[str]:
        return sorted(p.name for p in (Path(self.graph).parent / ".graph" / "sessions").iterdir())


class ThreadTest(AgentCase):
    def test_claude_then_codex_then_antigravity_is_one_conversation(self):
        self.on("data-q", session=C, thread=T)
        k = key(thread=T)
        self.assertEqual(self.log(k)[0]["agent"], "claude")

        # Claude leaves the thread first
        self.hook("session-end", self.claude(C, "SessionEnd", reason="other"), thread=T)
        self.assertEqual(self.mode(k), "ended")

        # Codex takes it over: its first session start gets the mode
        text = self.context(self.hook("session-start", self.codex(X, "SessionStart", source="startup"), thread=T, env=CODEX_ENV))
        self.assertIn("연구 모드가 켜졌습니다 (질문 `data-q`)", text)
        self.assertIn("## 질문 `data-q`", text)
        joined = self.log(k)[-1]
        self.assertEqual((joined["e"], joined["agent"], joined["native"]), ("joined", "codex", X))

        # Codex updates the graph via CLI
        r = self.rgraph("set", "try-gbm", "--need", "Picks the model family, again.", session=X, agent="codex", thread=T)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.log(k)[-1], {**self.log(k)[-1], "e": "write", "ids": ["try-gbm"]})

        # Antigravity takes it over
        text = self.injected(self.hook("session-start", self.agy(G, "SessionStart"), agent="antigravity", thread=T))
        self.assertIn("연구 모드가 켜졌습니다 (질문 `data-q`)", text)
        self.assertEqual((self.log(k)[-1]["agent"], self.log(k)[-1]["native"]), ("antigravity", G))
        first = self.hook("prompt", self.agy(G, "PreInvocation", lastUserInput="결과를 적어 줘", invocationNum=1), agent="antigravity")
        self.assertEqual(json.loads(first.stdout), {})

        # Antigravity appends an outcome via CLI
        r = self.rgraph("outcome", "fetch-more-stations", "북부 42개 관측소 확보 완료.", "--done",
                        session=G, agent="antigravity", thread=T)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.log(k)[-1]["ids"], ["fetch-more-stations"])

        # One conversation throughout, on one log and reflected in `rgraph where --json`
        self.assertEqual(self.logs(), [f"{file_name(k)}.jsonl"])
        self.assertEqual([(e["e"], e["agent"]) for e in self.log(k) if e["e"] in ("on", "joined")],
                         [("on", "claude"), ("joined", "codex"), ("joined", "antigravity")])
        where = json.loads(self.rgraph("where", "--json", session=G, agent="antigravity", thread=T).stdout)
        self.assertEqual((where["session"]["mode"], where["session"]["agent"], where["session"]["short"]),
                         ("on", "antigravity", short(k)))

    def test_the_old_agents_late_end_leaves_the_thread_on(self):
        k = self.turn_on(C, "data-q", thread=T)
        self.context(self.hook("session-start", self.codex(X, "SessionStart", source="startup"), thread=T, env=CODEX_ENV))
        self.hook("session-end", self.claude(C, "SessionEnd", reason="other"), thread=T)
        self.assertEqual(self.mode(k), "on")
        self.assertIn("질문 지도", self.context(self.hook("session-start", self.codex(X, "SessionStart", source="compact"), env=CODEX_ENV)))
        self.hook("session-end", self.codex(X, "SessionEnd"), env=CODEX_ENV)
        self.assertEqual(self.mode(k), "ended")

    def test_a_command_is_where_a_new_agent_joins_when_its_hooks_did_not(self):
        k = self.turn_on(C, "data-q", thread=T)
        r = self.rgraph("scope", "data-q", session=X, agent="codex", thread=T)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(r.stdout.startswith("연구 모드가 켜졌습니다 (질문 `data-q`)"), r.stdout[:80])
        self.assertIn("## 질문 `data-q`", r.stdout)
        self.assertEqual([e["e"] for e in self.log(k)][-2:], ["joined", "read"])
        self.assertEqual(self.log(k)[-2]["agent"], "codex")
        r = self.hook("prompt", self.codex(X, "UserPromptSubmit", prompt="계속"), env=CODEX_ENV)
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertEqual([e["e"] for e in self.log(k)][-1], "seen")
        r = self.rgraph("outline", session=X, agent="codex", thread=T)
        self.assertFalse(r.stdout.startswith("연구 모드"))

    def test_a_session_gets_the_mode_once_however_often_it_takes_over(self):
        k = self.turn_on(C, "data-q", thread=T)
        prompt = lambda sid: self.hook("prompt", self.codex(sid, "UserPromptSubmit", prompt="계속"), thread=T, env=CODEX_ENV)
        got = [bool(prompt(sid).stdout) for sid in (X, "019ec558-0000-7000-8000-000000000002", X, "019ec558-0000-7000-8000-000000000002")]
        self.assertEqual(got, [True, True, False, False])
        self.assertEqual([e["e"] for e in self.log(k)].count("joined"), 4)

    def test_antigravity_hears_another_conversations_write_once_per_input(self):
        k = self.turn_on(G, "data-q", agent="antigravity", thread=T)
        other = self.turn_on("c-other", "data-q")
        call = lambda text, n: self.hook("prompt", self.agy(G, "PreInvocation", lastUserInput=text, invocationNum=n), agent="antigravity")
        self.assertEqual(json.loads(call("첫 질문", 1).stdout), {})
        self.log_append(other, "write", ids=["fetch-more-stations"])
        self.assertEqual(json.loads(call("첫 질문", 2).stdout), {})
        self.assertIn(f"다른 대화 {short(other)}가 `fetch-more-stations`", self.injected(call("다음 질문", 1)))
        self.assertEqual(json.loads(call("다음 질문", 2).stdout), {})
        self.assertEqual([e["input"] is not None for e in self.log(k) if e["e"] == "seen"], [True, True])

    def test_a_t3_thread_switched_on_by_codex(self):
        self.on(session=X, agent="codex", thread=T)
        k = key(thread=T)
        self.assertEqual(self.pointer(X), [self.graph, k])
        self.assertEqual((self.home / "threads" / file_name(k)).read_text().splitlines(), [self.graph, k])

    def test_antigravity_8h_mode_refresh_fires_once_and_resets(self):
        k = self.turn_on(G, "data-q", agent="antigravity", thread=T, minutes_ago=9 * 60)
        r1 = self.hook("prompt", self.agy(G, "PreInvocation", lastUserInput="오랜만이야", invocationNum=1), agent="antigravity", thread=T)
        txt = self.injected(r1)
        self.assertIn("연구 모드 주기 갱신", txt)
        self.assertIn("연구 모드가 켜졌습니다 (질문 `data-q`)", txt)
        self.assertIn("질문 지도", txt)
        self.assertIn("## 질문 `data-q`", txt)
        self.assertLessEqual(len(txt.encode("utf-8")), 9000)
        self.assertEqual(self.log(k)[-1]["e"], "nudge")
        self.assertTrue(self.log(k)[-1]["rules"])
        # Same input and next fresh input do NOT re-send rules immediately
        r2 = self.hook("prompt", self.agy(G, "PreInvocation", lastUserInput="오랜만이야", invocationNum=2), agent="antigravity", thread=T)
        self.assertEqual(json.loads(r2.stdout), {})
        r3 = self.hook("prompt", self.agy(G, "PreInvocation", lastUserInput="다음 턴", invocationNum=1), agent="antigravity", thread=T)
        self.assertEqual(json.loads(r3.stdout), {})

    def test_antigravity_autonomous_wakeup_re_evaluates_same_input_after_gap(self):
        k = self.turn_on(G, "data-q", agent="antigravity", thread=T, minutes_ago=40)
        other = self.turn_on("c-peer", "data-q", minutes_ago=35)
        call = lambda n: self.hook("prompt", self.agy(G, "PreInvocation", lastUserInput="계속 돌려줘", invocationNum=n), agent="antigravity", thread=T)
        # Initial user prompt records `seen` with hashed input; immediate tool-loop call #2 stays silent
        self.assertEqual(json.loads(call(1).stdout), {})
        self.assertEqual(json.loads(call(2).stdout), {})
        # Backdate the previous `seen` by 25 minutes to simulate an autonomous background wakeup
        # with unchanged `lastUserInput` while a peer wrote to `data-q`
        p = self.log_file(k)
        rows = [json.loads(l) for l in p.read_text(encoding="utf-8").splitlines() if l.strip()]
        from util import now
        rows[-1]["t"] = now(25)
        p.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in rows) + "\n", encoding="utf-8")
        self.log_append(other, "write", ids=["fetch-more-stations"])
        woke = self.injected(call(3))
        self.assertIn(f"다른 대화 {short(other)}가 `fetch-more-stations`", woke)
        # Immediate follow-up tool call #4 stays deduped again
        self.assertEqual(json.loads(call(4).stdout), {})
        # Fresh autonomous turn (`invocationNum=1`) after >= 1 min also re-evaluates
        rows2 = [json.loads(l) for l in p.read_text(encoding="utf-8").splitlines() if l.strip()]
        rows2[-1]["t"] = now(2)
        p.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in rows2) + "\n", encoding="utf-8")
        self.log_append(other, "write", ids=["use-stations"])
        woke2 = self.injected(call(1))
        self.assertIn(f"다른 대화 {short(other)}가 `use-stations`", woke2)

    def test_antigravity_lightweight_syntax_refresh_separate_from_8h_rules_refresh(self):
        # At 2.5h elapsed (< 8h): fires lightweight ~450 B CLI syntax reminder (`syntax: true`, `rules: false`)
        k = self.turn_on(G, "data-q", agent="antigravity", thread=T, minutes_ago=150)
        r1 = self.hook("prompt", self.agy(G, "PreInvocation", lastUserInput="계속 진행", invocationNum=1),
                       agent="antigravity", thread=T)
        txt = self.injected(r1)
        self.assertIn("연구 CLI 문법 리마인드", txt)
        self.assertIn("apply --schema", txt)
        self.assertLess(len(txt.encode("utf-8")), 1000)
        last = self.log(k)[-1]
        self.assertEqual(last["e"], "nudge")
        self.assertFalse(last["rules"])
        self.assertTrue(last["syntax"])
        # Immediate next prompt stays silent (clock reset for syntax refresh)
        r2 = self.hook("prompt", self.agy(G, "PreInvocation", lastUserInput="다음 질문", invocationNum=1),
                       agent="antigravity", thread=T)
        self.assertEqual(json.loads(r2.stdout), {})

    def test_antigravity_syntax_refreshes_never_starve_write_gap_pulse(self):
        # Regression: repeated 2h / 15-turn syntax refreshes must not reset the write-gap clock
        # or push backoff to 20t/24h where 15t/2h syntax refreshes starve write-gap forever.
        from util import now
        k = self.turn_on(G, "data-q", agent="antigravity", thread=T, minutes_ago=400)
        # Add a running Work with 0 outcomes written by this session so status_line names its ID.
        r_add = self.rgraph("add", "work", "pending-sensor-run", "--title", "북부 관측 보강",
                            "--text", "북부 지점 측정값을 보강한다.", "--under", "data-q",
                            "--status", "running", session=G, agent="antigravity", thread=T)
        self.assertEqual(r_add.returncode, 0, r_add.stderr)

        # Simulate write at T-390m (~6.5h ago) followed by two legacy v0.0.6 2h syntax refreshes
        # at T-260m and T-130m (each lacking `gap` field) and two `seen` turns.
        p = self.log_file(k)
        rows = [json.loads(l) for l in p.read_text(encoding="utf-8").splitlines() if l.strip()]
        rows[-1]["t"] = now(390)
        rows.extend([
            {"t": now(260), "e": "seen", "input": "aaaa00000001"},
            {"t": now(260), "e": "nudge", "rules": False, "syntax": True},
            {"t": now(130), "e": "seen", "input": "aaaa00000002"},
            {"t": now(130), "e": "nudge", "rules": False, "syntax": True},
        ])
        p.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in rows) + "\n", encoding="utf-8")

        # Next turn is >2h since last syntax AND >6h since last write: BOTH fire together with
        # the recording action prompt, stuck Work ID preview, and `gap: true`.
        r_comb = self.hook("prompt", self.agy(G, "PreInvocation", lastUserInput="결과 정리", invocationNum=1),
                           agent="antigravity", thread=T)
        txt = self.injected(r_comb)
        self.assertIn("연구 모드 켜짐 · CLI 문법 리마인드", txt)
        self.assertIn("마지막 그래프 기록 이후 3턴·약 6시간 경과", txt)
        self.assertIn("새 실험·결과·판단·결정이 생겼으면", txt)
        self.assertIn("진행 중 작업(결과 없음) 1건 (`pending-sensor-run`)", txt)
        self.assertLessEqual(len(txt.encode("utf-8")), 9000)
        last = self.log(k)[-1]
        self.assertEqual((last["e"], last["rules"], last["syntax"], last["gap"]), ("nudge", False, True, True))

        # At max backoff (`shift == 2` -> 20 turns), turn +15 fires passive syntax refresh (`gap`
        # omitted/false) without resetting `seen_since_nudge`, so turn +20 STILL fires write-gap!
        rows2 = [json.loads(l) for l in p.read_text(encoding="utf-8").splitlines() if l.strip()]
        rows2.append({"t": now(1), "e": "nudge", "rules": False})  # second real write-gap nudge -> shift=2
        p.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in rows2) + "\n", encoding="utf-8")
        fired = {}
        for turn in range(1, 21):
            r = self.hook("prompt", self.agy(G, "PreInvocation", lastUserInput=f"auto-step-{turn}", invocationNum=1),
                          agent="antigravity", thread=T)
            if json.loads(r.stdout):
                fired[turn] = self.injected(r)
        self.assertIn(15, fired)
        self.assertIn("연구 CLI 문법 리마인드", fired[15])
        self.assertNotIn("새 실험·결과·판단·결정이 생겼으면", fired[15])
        self.assertIn(20, fired)
        self.assertIn("연구 모드 켜짐 (", fired[20])
        self.assertIn("새 실험·결과·판단·결정이 생겼으면", fired[20])


class ShapeTest(AgentCase):
    def test_codex_is_told_from_claude_by_its_input(self):
        cases = [(self.claude("s-claude", "SessionStart", source="compact"), {}, "claude"),
                 (self.codex("s-rollout", "SessionStart", source="compact"), {}, "codex"),
                 (self.codex("s-env", "SessionStart", source="compact", transcript_path=None), CODEX_ENV, "codex"),
                 (self.codex("s-turn", "UserPromptSubmit", prompt="x", transcript_path=None), {}, "codex")]
        for payload, env, agent in cases:
            k = self.turn_on(f"other-{agent}", "data-q", thread=f"t-{payload['session_id']}")
            event = "session-start" if payload["hook_event_name"] == "SessionStart" else "prompt"
            self.hook(event, payload, thread=f"t-{payload['session_id']}", env=env)
            joined = self.log(k)[-2 if event == "prompt" else -1]
            self.assertEqual((joined["e"], joined["agent"]), ("joined", agent), payload["session_id"])

    def test_antigravity_hooks_print_an_empty_object_when_the_mode_is_off(self):
        for event, name in (("session-start", "SessionStart"), ("prompt", "PreInvocation")):
            r = self.hook(event, self.agy(G, name), agent="antigravity")
            self.assertEqual((r.returncode, json.loads(r.stdout), r.stderr), (0, {}, ""), event)


class CodexBudgetTest(AgentCase):
    def setUp(self) -> None:
        super().setUp()
        Path(self.graph).write_text(big_graph(), encoding="utf-8")

    def test_reinjection_stays_under_codex_hook_output_cap(self):
        full = self.rgraph("scope", "q0", "--full").stdout
        self.assertGreater(len(full.encode()), 4 * 2500)
        k = self.turn_on(X, "q0", agent="codex")
        self.log_append(k, "read", ids=["q0", "q1", "q2", "q3"])
        text = self.context(self.hook("session-start", self.codex(X, "SessionStart", source="compact"), env=CODEX_ENV))
        self.assertIn("## 질문 `q0`", text)
        self.assertLessEqual(math.ceil(len(text.encode()) / 4), 2500)


if __name__ == "__main__":
    unittest.main()
