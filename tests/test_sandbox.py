"""Research mode where the home cannot be written, as in Antigravity's sandbox under T3 Code: the
pointers in RGRAPH_HOME are skipped, the conversation lives in the project, hooks find it from where
the agent works, and CLI writes work without touching HOME."""

import json
import subprocess
import unittest

from test_agents import G, T, AgentCase
from util import ROOT, key, run, short


class ReadOnlyHomeCase(AgentCase):
    def setUp(self) -> None:
        super().setUp()
        self.home.mkdir()
        self.home.chmod(0o555)
        self.elsewhere = self.tmp / "elsewhere"
        self.elsewhere.mkdir()

    def tearDown(self) -> None:
        self.home.chmod(0o755)
        super().tearDown()

    def agy_hook(self, event: str, payload: dict, thread: str | None = T) -> subprocess.CompletedProcess:
        """An Antigravity hook as it runs: in the plugin folder, with the thread's variables or without."""
        env = {**self.env, **({"T3CODE_THREAD_ID": thread} if thread else {})}
        return run("hook", event, "--agent", "antigravity", cwd=ROOT, env=env, stdin=json.dumps(payload))


class OnAndWriteTest(ReadOnlyHomeCase):
    def test_on_write_where_and_off_succeed_in_project_with_readonly_home(self):
        out = self.on("data-q", session=G, agent="antigravity", thread=T)
        k = key(thread=T)
        self.assertIn("연구 모드가 켜졌습니다 (질문 `data-q`)", out)
        on = self.log(k)[0]
        self.assertEqual((on["e"], on["agent"], on["native"]), ("on", "antigravity", G))
        self.assertEqual(list(self.home.iterdir()), [])  # no pointer written under read-only home

        r = self.rgraph("position", "data-q", "샌드박스 환경에서도 그래프 갱신이 동작한다.",
                        session=G, agent="antigravity", thread=T)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.log(k)[-1]["ids"], ["data-q"])

        w = json.loads(self.rgraph("where", "--json", session=G, agent="antigravity", thread=T).stdout)
        self.assertEqual(w["session"]["mode"], "on")
        self.assertEqual([f["question"] for f in w["focus"]], ["data-q"])

        r = self.rgraph("off", session=G, agent="antigravity", thread=T)
        self.assertEqual((r.returncode, r.stdout.strip()), (0, "연구 모드를 껐습니다. 다시 켜려면 /research-start."))
        self.assertEqual(self.mode(k), "off")


class HookTest(ReadOnlyHomeCase):
    def test_hooks_find_the_conversation_via_workspace_paths(self):
        self.on("data-q", session=G, agent="antigravity", thread=T)
        other = key("c-other")
        self.log_append(other, "on", question="data-q", graph=self.graph, agent="claude", native="c-other")
        self.log_append(other, "write", ids=["fetch-more-stations"])
        # cwd names a folder without the project; workspacePaths names the project
        prompt = self.agy(G, "PreInvocation", cwd=str(self.elsewhere), lastUserInput="계속", invocationNum=1)
        text = self.injected(self.agy_hook("prompt", prompt))
        self.assertIn(f"다른 대화 {short(other)}가 `fetch-more-stations`", text)
        self.assertEqual(self.log(key(thread=T))[-1]["e"], "seen")

    def test_a_hook_that_does_not_know_the_thread_finds_the_conversation_its_session_acted_in(self):
        self.on("data-q", session=G, agent="antigravity", thread=T)
        other = key("c-other")
        self.log_append(other, "on", question="data-q", graph=self.graph, agent="claude", native="c-other")
        self.log_append(other, "write", ids=["fetch-more-stations"])
        prompt = self.agy(G, "PreInvocation", lastUserInput="다음 질문", invocationNum=1)
        text = self.injected(self.agy_hook("prompt", prompt, thread=None))
        self.assertIn(f"다른 대화 {short(other)}가 `fetch-more-stations`", text)
        self.assertEqual(self.log(key(thread=T))[-1]["e"], "seen")

    def test_a_hook_with_no_pointer_and_no_graph_under_its_folder_is_silent(self):
        self.on("data-q", session=G, agent="antigravity", thread=T)
        written = len(self.log(key(thread=T)))
        nowhere = {"cwd": str(self.elsewhere), "workspacePaths": [str(self.elsewhere)]}
        for event, name in (("session-start", "SessionStart"), ("prompt", "PreInvocation")):
            r = self.agy_hook(event, self.agy(G, name, **nowhere))
            self.assertEqual((r.returncode, json.loads(r.stdout), r.stderr), (0, {}, ""), event)
        claude = {"session_id": "c-none", "cwd": str(self.elsewhere), "hook_event_name": "UserPromptSubmit", "prompt": "x"}
        r = run("hook", "prompt", cwd=self.elsewhere, env=self.env, stdin=json.dumps(claude))
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        self.assertEqual(len(self.log(key(thread=T))), written)
        self.assertEqual(list(self.elsewhere.iterdir()), [])

    def test_readonly_home_prefers_newest_active_graph_and_ignores_off_or_write_only_logs(self):
        # Create a second graph B under the same workspace
        g_b = self.project / "subproj" / "graph.jsonl"
        g_b.parent.mkdir(parents=True)
        g_b.write_text(
            '{"schema":"research-graph/v3","project":"proj-b"}\n'
            '{"id":"b-root","kind":"Question","text":"B root?","status":"open","at":"2026-11-01"}\n',
            encoding="utf-8",
        )
        # 1. Start on graph A, then explicitly switch to graph B under read-only HOME
        r_a = self.rgraph("on", "--graph", self.graph, "data-q", session=G, agent="antigravity", thread=T)
        self.assertEqual(r_a.returncode, 0, r_a.stderr)
        import time
        time.sleep(0.02)
        r_b = self.rgraph("on", "--graph", str(g_b), "b-root", session=G, agent="antigravity", thread=T)
        self.assertEqual(r_b.returncode, 0, r_b.stderr)

        # Without `--graph`, caller must resolve to B (newest `on` timestamp), NOT A
        w = json.loads(self.rgraph("where", "--json", session=G, agent="antigravity", thread=T).stdout)
        self.assertEqual(w["graph"]["project"], "proj-b")
        self.assertEqual([f["question"] for f in w["focus"]], ["b-root"])

        # 2. Turning B off falls back to A (still `on`) rather than picking off B
        self.assertEqual(self.rgraph("off", "--graph", str(g_b), session=G, agent="antigravity", thread=T).returncode, 0)
        # Turn A off too -> both off => resolving without --graph must report ambiguity (not guess A)
        self.assertEqual(self.rgraph("off", "--graph", self.graph, session=G, agent="antigravity", thread=T).returncode, 0)
        r_amb = self.rgraph("outline", session=G, agent="antigravity", thread=T)
        self.assertEqual(r_amb.returncode, 1)
        self.assertIn("여러 개", r_amb.stderr)


if __name__ == "__main__":
    unittest.main()
