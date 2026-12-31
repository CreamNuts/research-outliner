"""Cross-session restoration, ownership and evidence on a synthetic project."""
import json
from pathlib import Path

import test_agents as agents


class Continuity(agents.AgentCase):
    def setUp(self):
        super().setUp()
        self.on("data-q", session=agents.C, thread=agents.T)

    def cli(self, *args, payload=None):
        r = self.rgraph(*args, session=agents.C, thread=agents.T, stdin=json.dumps(payload) if payload else "")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def restore(self, source="compact"):
        return self.context(self.hook("session-start", self.claude(agents.C, "SessionStart", source=source), thread=agents.T))

    def test_maintenance_and_restore(self):
        self.cli("apply", "--maintenance", payload={"ops":[
            {"op":"set","id":"model-q","status":"open"},
            {"op":"set","id":"try-gbm","title":"Updated title"}]})
        self.cli("set","buy-satellite-license","--why","Cost is unknown.")
        j = json.loads(self.cli("where","--json","--compact"))
        self.assertEqual(j["session"]["primary_focus"], "data-q")
        self.assertIn("Cost is unknown.", str(j["continuity"]))
        self.assertIn("Cost is unknown.", self.restore())
        self.assertIn("compare-sources#1", self.cli("show","stations-beat-satellite"))

    def test_partial_position(self):
        for i in range(2):
            self.cli("outcome","fetch-more-stations",f"sample {i}")
        self.cli("position","data-q","One sample checked.","--covers","fetch-more-stations#o1")
        self.assertIn("검토 대기 결과 1개", self.cli("scope","data-q"))
        self.cli("apply",payload={"ops":[{"op":"position","question":"data-q","text":"Still partial.","covers":["fetch-more-stations#o1"]}]})
        self.assertIn("검토 대기 결과 1개", self.cli("scope","data-q"))

    def test_return(self):
        self.hook("session-start",self.codex(agents.X,"SessionStart",source="startup"),thread=agents.T,env=agents.CODEX_ENV)
        self.on("root-q",session=agents.X,agent="codex",thread=agents.T)
        self.assertIn("질문 `root-q`", self.restore("startup"))

    def test_other_result(self):
        self.cli("set","fetch-more-stations","--title","New title")
        r=self.rgraph("outcome","fetch-more-stations","Other result.",session=agents.X,agent="codex")
        self.assertEqual(r.returncode,0,r.stderr)
        msg=self.context(self.hook("prompt",self.claude(agents.C,"UserPromptSubmit",prompt="next"),thread=agents.T))
        self.assertIn("다른 대화",msg)
        self.assertNotIn("이 대화가 기록한 결과",msg)

    def test_corrupt(self):
        with Path(self.graph).open("a") as f:
            f.write("{broken\n")
        self.assertNotEqual(self.rgraph("where","--json").returncode,0)
        self.assertIn("구조 오류",self.restore())

    def test_recent_resume_and_compaction(self):
        self.hook("prompt",self.claude(agents.C,"UserPromptSubmit",prompt="next"),thread=agents.T)
        resumed = self.restore("resume")
        self.assertIn("그래프 변경 없음", resumed)
        self.assertLess(len(resumed.encode()), 1500)
        self.assertIn("## 질문 `data-q`", self.restore())
        self.cli("set","fetch-more-stations","--title","Adjusted input")
        self.assertIn("## 질문 `data-q`", self.restore("resume"))

    def test_multiple_focus_changes_and_unconfirmed_hook(self):
        for q in ["root-q","data-q"]*4:
            self.on(q,session=agents.C,thread=agents.T)
        self.cli("set","fetch-more-stations","--title","Updated input")
        self.cli("set","buy-satellite-license","--why","Pending comparison.")
        snapshot=json.loads(self.cli("where","--json","--compact"))
        self.assertNotIn("prompt_hook_unconfirmed", snapshot)
        self.assertEqual(snapshot["session"]["primary_focus"],"data-q")
        self.assertIn("buy-satellite-license",str(snapshot["changed_since_previous_prompt"]))
        self.assertIn("Pending comparison.",self.cli("show","data-q"))
        self.assertIn("Pending comparison.",self.restore())
        self.hook("prompt",self.claude(agents.C,"UserPromptSubmit",prompt="next"),thread=agents.T)
        self.assertNotIn("prompt_hook_unconfirmed",json.loads(self.cli("where","--json")))

    def test_batch_review_preserves_prior_evidence(self):
        self.cli("apply",payload={"ops":[{"op":"outcome","work":"fetch-more-stations","text":"Observed first."}]})
        msg=self.context(self.hook("prompt",self.claude(agents.C,"UserPromptSubmit",prompt="next"),thread=agents.T))
        self.assertIn("이 대화가 기록한 결과",msg)
        self.cli("position","data-q","Reviewed first.","--covers","fetch-more-stations#o1")
        self.cli("outcome","fetch-more-stations","Observed second.")
        self.cli("outcome","fetch-more-stations","Observed third.")
        self.cli("position","data-q","Reviewed second.","--covers","fetch-more-stations#o2")
        self.assertIn("검토 대기 결과 1개",self.cli("scope","data-q"))
        self.cli("position","data-q","--hold","--covers","fetch-more-stations#o3")
        self.assertNotIn("검토 대기 결과",self.cli("scope","data-q"))

    def test_link_only_edit_does_not_claim_ownership(self):
        other=self.rgraph("outcome","fetch-more-stations","Other observation.",session=agents.X,agent="codex")
        self.assertEqual(other.returncode,0,other.stderr)
        self.cli("outcome","fetch-more-stations","--amend","o1","--supports","stations-are-enough")
        msg=self.context(self.hook("prompt",self.claude(agents.C,"UserPromptSubmit",prompt="next"),thread=agents.T))
        self.assertNotIn("이 대화가 기록한 결과",msg)

    def test_mcp_maintenance_preserves_focus(self):
        request = {
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "rgraph_apply", "arguments": {
                "graph": self.graph, "session_key": agents.key(thread=agents.T), "maintenance": True,
                "ops": [{"op": "set", "id": "model-q", "status": "open"},
                        {"op": "set", "id": "try-gbm", "title": "Changed through MCP"}],
            }},
        }
        response = json.loads(self.cli("mcp", payload=request))
        self.assertFalse(response["result"].get("isError"), response)
        self.assertIn("Changed through MCP", self.cli("show", "try-gbm"))
        self.assertIn("질문 `data-q`", self.restore())

    def test_contrary_evidence_and_decision_survive_handoff(self):
        self.cli("outcome", "fetch-more-stations", "Contrary measurement.",
                 "--weakens", "stations-beat-satellite")
        self.hook("session-start", self.codex(agents.X, "SessionStart", source="startup"),
                  thread=agents.T, env=agents.CODEX_ENV)
        for output in (self.restore("startup"), self.restore(), self.cli("where", "--json", "--compact")):
            self.assertIn("use-stations", output)
            self.assertIn("Contrary measurement.", output)
        evidence = self.cli("show", "stations-beat-satellite")
        self.assertIn("weakens", evidence)
        self.assertIn("supports", evidence)

    def prompt(self):
        r = self.hook("prompt", self.claude(agents.C, "UserPromptSubmit", prompt="next"), thread=agents.T)
        return self.context(r) if r.stdout else ""

    def test_cli_before_resume_cannot_borrow_another_agents_seen(self):
        self.prompt()
        self.hook("session-start", self.codex(agents.X, "SessionStart", source="startup"),
                  thread=agents.T, env=agents.CODEX_ENV)
        for args in [("outcome", "fetch-more-stations", "Contrary observation.", "--weakens", "stations-beat-satellite"),
                     ("position", "data-q", "Reconsider.")]:
            r = self.rgraph(*args, session=agents.X, agent="codex", thread=agents.T)
            self.assertEqual(r.returncode, 0, r.stderr)
        self.hook("prompt", self.codex(agents.X, "UserPromptSubmit", prompt="next"),
                  thread=agents.T, env=agents.CODEX_ENV)
        self.cli("show", "root-q")
        msg = self.restore("resume")
        self.assertNotIn("그래프 변경 없음", msg)
        self.assertIn("Contrary observation.", msg)

    def test_same_antigravity_input_after_handoff(self):
        def invoke():
            return self.injected(self.hook("prompt", self.agy(agents.G, "PreInvocation",
                lastUserInput="계속", invocationNum=1), agent="antigravity", thread=agents.T))
        invoke()
        self.restore("startup")
        self.rgraph("outcome", "fetch-more-stations", "Peer result.", session="other-session")
        self.assertIn("지난 턴 이후", invoke())
        self.assertEqual(self.log(agents.key(thread=agents.T))[-1]["e"], "seen")

    def test_following_scope_hint_never_reviews_a_new_or_rewritten_result(self):
        import re
        self.cli("outcome", "fetch-more-stations", "First.")
        hint = re.search(r"`rgraph position data-q --hold --covers ([^`]+)`", self.cli("scope", "data-q"))[1]
        self.cli("outcome", "fetch-more-stations", "Second.")
        self.cli("position", "data-q", "--hold", "--covers", hint)
        self.assertIn("검토 대기 결과 1개", self.cli("scope", "data-q"))
        self.cli("outcome", "fetch-more-stations", "--amend", "o1", "Revised.")
        self.assertNotEqual(self.rgraph("position", "data-q", "--hold", "--covers", hint).returncode, 0)

    def test_partial_legacy_round_trip_and_cross_branch(self):
        self.cli("outcome", "try-gbm", "Unrelated.")
        self.cli("outcome", "fetch-more-stations", "First.")
        self.cli("outcome", "fetch-more-stations", "Second.")
        self.cli("position", "data-q", "Reviewed first.", "--covers", "fetch-more-stations#o1")
        path = Path(self.graph)
        records = [json.loads(line) for line in path.read_text().splitlines()]
        q = next(r for r in records if r.get("id") == "data-q")
        q["positions"][-1].pop("partial")  # Older writers retain record-level extensions only.
        path.write_text("".join(json.dumps(r) + "\n" for r in records))
        self.assertIn("검토 대기 결과 1개", self.cli("scope", "data-q"))
        before = path.read_bytes()
        op = {"op": "position", "question": "data-q", "hold": True, "covers": ["try-gbm#o1"]}
        for r in [self.rgraph("position", "data-q", "--hold", "--covers", "try-gbm#o1"),
                  self.rgraph("apply", stdin=json.dumps({"ops": [op]}))]:
            self.assertNotEqual(r.returncode, 0)
            self.assertEqual(path.read_bytes(), before)
        self.cli("apply", payload={"ops": [{**op, "covers": ["fetch-more-stations#o2"]}]})
        self.assertNotIn("partial_position_ts", path.read_text())
        self.assertNotIn("검토 대기 결과", self.cli("scope", "data-q"))

    def test_maintenance_does_not_restart_reminders(self):
        self.cli("outcome", "fetch-more-stations", "First.")
        turns = [self.prompt() for _ in range(3)]
        self.cli("apply", "--maintenance", payload={"ops": [{"op": "set", "id": "try-gbm", "title": "Updated title"}]})
        turns += [self.prompt(), self.prompt()]
        self.assertEqual(["이 대화가 기록한 결과" in s for s in turns], [True, True, False, True, False])
        self.assertIn("마지막 그래프 기록 이후", turns[-1])

    def test_korean_budget_retains_user_and_counterevidence(self):
        for i in range(6):
            self.cli("add", "decision", f"choice-{i}", "--under", "data-q", "--text", "설정을 유지한다.",
                     "--why", "추가 검증이 필요하다. " * 7, "--by", "agent", "--status", "made")
        for i in range(5):
            self.cli("add", "work", f"sample-{i}", "--under", "data-q", "--text", "비교 조건을 확인한다. " * 7,
                     "--status", "running", "--need", "측정값을 다시 비교한다. " * 6, "--expect", "오차를 비교한다. " * 7 + "끝기준")
            self.cli("outcome", f"sample-{i}", "반박 관측값을 확인한다. " * 7, "--weakens", "stations-beat-satellite")
        self.prompt()
        snapshot = json.loads(self.cli("where", "--json", "--compact"))
        self.assertIn("use-stations", str(snapshot["continuity"]))
        self.assertTrue(snapshot["changed_since_previous_prompt"])
        for text in [self.restore("resume"), self.restore(), str(snapshot["continuity"])]:
            self.assertIn("Use station data", text)
            self.assertIn("끝기준", text)
            self.assertIn("weakens", text)
        self.assertIn("Use station data", self.cli("show", "data-q"))
        self.assertNotIn("(on: )", self.cli("show", "data-q", "--full"))

    def test_corruption_blocks_all_summary_transports(self):
        with Path(self.graph).open("a") as f:
            f.write("{broken\n")
        for mode in ["where", "scope", "outline", "brief"]:
            args = {"graph": self.graph, "mode": mode, "question": "data-q"}
            payload = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                       "params": {"name": "rgraph_brief", "arguments": args}}
            result = json.loads(self.cli("mcp", payload=payload))["result"]
            self.assertTrue(result["isError"])
            self.assertIn("구조 오류", str(result))
            self.assertNotEqual(self.rgraph(mode, *(["data-q"] if mode == "scope" else [])).returncode, 0)

        payload["params"]["arguments"]["mode"] = "check"
        result = json.loads(self.cli("mcp", payload=payload))["result"]
        self.assertFalse(result["isError"])
        self.assertIn("읽을 수 없는 JSONL", str(result))

    def test_oversize_notice_still_gives_recovery_path(self):
        q = "long-" + "q" * 85
        w = "long-" + "w" * 125
        self.cli("add", "question", q, "--under", "root-q", "--text", "Which input?")
        self.cli("add", "work", w, "--under", q, "--text", "Compare.")
        self.cli("position", q, "Unknown.")
        for i in range(6):
            self.cli("outcome", w, f"Observation {i}")
        msg = self.prompt()
        self.assertTrue(msg)
        self.assertLessEqual(len(msg.encode()), 1200)
        self.assertIn("--covers", msg)

    def test_diagnostic_after_grace_period_only(self):
        self.turn_on(agents.C, "data-q", thread=agents.T, minutes_ago=45)
        for i in range(2):
            self.cli("set", "fetch-more-stations", "--title", f"New title {i}")
        self.assertTrue(json.loads(self.cli("where", "--json"))["prompt_hook_unconfirmed"])
        self.prompt()
        self.assertNotIn("prompt_hook_unconfirmed", json.loads(self.cli("where", "--json")))

    def test_changes_follow_last_prompt_when_writing_or_switching(self):
        self.prompt()
        self.cli("set", "compare-sources", "--title", "Previous")
        self.prompt()
        self.cli("set", "fetch-more-stations", "--title", "Current")
        changes = json.loads(self.cli("where", "--json"))["changed_since_previous_prompt"]
        self.assertEqual([e["id"] for e in changes], ["fetch-more-stations"])
        self.hook("session-start", self.codex(agents.X, "SessionStart", source="startup"),
                  thread=agents.T, env=agents.CODEX_ENV)
        changes = json.loads(self.cli("where", "--json"))["changed_since_previous_prompt"]
        self.assertEqual([e["id"] for e in changes], ["fetch-more-stations"])

    def test_concurrent_holds_do_not_cover_unseen_outcomes(self):
        from concurrent.futures import ThreadPoolExecutor
        import re

        self.cli("outcome", "fetch-more-stations", "First checked observation.")
        ref = re.search(r"--hold --covers ([^`]+)", self.cli("scope", "data-q"))[1]

        def record(i):
            if i % 4:
                args = ("outcome", "fetch-more-stations", f"Sample {i}")
            else:
                args = ("position", "data-q", "--hold", "--covers", ref)
            r = self.rgraph(*args, session=f"synthetic-{i}")
            self.assertEqual(r.returncode, 0, r.stderr)

        with ThreadPoolExecutor(8) as pool:
            list(pool.map(record, range(40)))
        self.assertIn("검토 대기 결과 30개", self.cli("scope", "data-q"))
        self.prompt()
        for source in ("compact", "resume"):
            msg = self.restore(source)
            self.assertIn("검토 대기", msg)
            self.assertIn("Use station data", msg)
            self.assertLessEqual(len(msg.encode()), 9000)
