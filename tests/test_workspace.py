"""Real local Git worktrees, with isolated agent state and synthetic graphs."""
import concurrent.futures
import json
import shutil
import subprocess
from pathlib import Path

import test_agents as agents
from util import run, key


class Workspace(agents.AgentCase):
    def git(self, *args):
        return subprocess.run(["git", "-c", "user.name=Fixture", "-c", "user.email=test@example.invalid",
                               *map(str, args)], cwd=self.project, env=self.env, capture_output=True,
                              text=True, check=True).stdout

    def cli(self, *args, cwd=None, payload=None):
        r = run(*args, cwd=cwd or self.project, env={**self.env, "T3CODE_THREAD_ID": agents.T},
                stdin=json.dumps(payload) if payload else "")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def trees(self):
        self.git("init", "-q")
        self.git("add", "research/graph.jsonl")
        self.git("commit", "-qm", "fixture")
        self.peer = self.tmp / "other tree"
        self.git("worktree", "add", "--detach", self.peer)
        self.live = self.project / ".git/research-memory-v1/research/graph.jsonl"

    def test_cross_project_isolation(self):
        self.on("data-q", session=agents.C, thread=agents.T)
        other = self.tmp / "unrelated"
        other.mkdir()
        r = run("set", "try-gbm", "--title", "must not leak", cwd=other,
                env={**self.env, "T3CODE_THREAD_ID": agents.T})
        self.assertNotEqual(r.returncode, 0)
        self.assertNotIn("must not leak", Path(self.graph).read_text())
        self.git("init", "-q", self.project / "nested")
        self.assertNotEqual(run("where", "--json", cwd=self.project/"nested", env=self.env).returncode, 0)

    def test_shared_restore_and_off(self):
        self.trees()
        self.on("data-q", session=agents.C, thread=agents.T)
        self.cli("workspace", "share")
        shutil.rmtree(self.home)
        sub = self.peer / "src"
        sub.mkdir()
        j = json.loads(self.cli("where", "--json", cwd=sub))
        self.assertTrue(j["workspace"]["shared"])
        self.assertIsNotNone(j["session"])
        self.assertFalse(j["workspace"]["code"]["dirty"])
        self.assertEqual(Path(j["graph"]["path"]), self.live.resolve())
        self.cli("set", "try-gbm", "--title", "peer write", cwd=sub)
        self.assertIn("peer write", self.live.read_text())
        self.assertNotIn("peer write", Path(self.graph).read_text())
        self.cli("off", cwd=self.peer)
        self.assertIsNone(json.loads(self.cli("where", "--json"))["session"])
        self.git("worktree", "remove", "--force", self.peer)
        self.cli("workspace", "export")
        self.assertEqual(Path(self.graph).read_bytes(), self.live.read_bytes())

    def test_concurrent_and_conflict(self):
        self.trees()
        self.cli("workspace", "share")
        def write(i):
            self.cli("set", "try-gbm", "--append-detail", f"sample {i}", cwd=[self.peer,self.project][i%2])
        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            list(pool.map(write, range(6)))
        before = self.live.read_bytes()
        for i in range(6):
            self.assertIn(f"sample {i}".encode(), before)
        snap = Path(self.graph)
        snap.write_text(snap.read_text().replace("Can we", "Could we"))
        for action in ("import", "export"):
            self.assertNotEqual(self.rgraph("workspace", action).returncode, 0)
        self.assertEqual(before, self.live.read_bytes())

    def test_wal_move_revert(self):
        p = {"request_id":"retry-one","ops":[{"op":"set","id":"try-gbm","title":"test move"}]}
        before = Path(self.graph).read_bytes()
        self.cli("apply", payload=p)
        self.project = self.project.rename(self.tmp/"moved")
        self.assertIn("이미 적용", self.cli("apply", payload=p))
        (self.project/"research/graph.jsonl").write_bytes(before)
        self.assertNotEqual(self.rgraph("apply", stdin=json.dumps(p)).returncode, 0)

    def test_readonly_takeover(self):
        self.on("data-q", session=agents.C, thread=agents.T)
        log = self.log_file(key(thread=agents.T))
        log.chmod(0o400)
        try:
            r = self.hook("prompt", self.agy(agents.G, "PreInvocation", lastUserInput="continue",
                          invocationNum=1), agent="antigravity", thread=agents.T)
            self.assertIn("data-q", self.injected(r))
        finally:
            log.chmod(0o600)

    def test_extensions_and_long_thread(self):
        path = Path(self.graph)
        rows = list(map(json.loads, path.read_text().splitlines()))
        for obj in [rows[0], rows[2]["positions"][0], rows[6]["outcomes"][0]]:
            obj["future"] = {"flag": True}
        path.write_text("".join(json.dumps(r)+"\n" for r in rows))
        thread = "thread:delegated-task:" + "a%3A"*60
        self.on("data-q", thread=thread)
        self.cli("set", "try-gbm", "--title", "sample")
        self.assertEqual(path.read_text().count('"future"'), 3)
        self.assertIsNotNone(json.loads(self.rgraph("where","--json",thread=thread).stdout)["session"])

    def test_pending_and_receipts(self):
        self.trees()
        self.on("data-q", session=agents.C, thread=agents.T)
        self.cli("workspace", "share")
        lock = self.live.parent / ".graph/lock"
        log = self.live.parent / ".graph/sessions" / self.log_file(key(thread=agents.T)).name
        lock.touch()
        lock.chmod(0o400)
        log.chmod(0o400)
        try:
            def prompt():
                return self.injected(self.hook("prompt", self.agy(agents.G, "PreInvocation",
                    lastUserInput="continue", invocationNum=1), agent="antigravity", thread=agents.T))
            self.assertIn("data-q", prompt())
            self.assertEqual(prompt(), "")
            for record in ("try-gbm", "model-q"):
                result = self.rgraph("set", record, "--title", "queued "+record, thread=agents.T)
                self.assertIn("대기 중", result.stderr)
                self.assertNotIn("[saved]", result.stdout)
            invalid = self.rgraph("set", "model-q", "--reason", "invalid", thread=agents.T)
            self.assertNotEqual(invalid.returncode, 0)
            self.assertEqual(json.loads(self.cli("workspace", "status"))["pending"], 2)
        finally:
            lock.chmod(0o600)
            log.chmod(0o600)
        self.assertEqual(json.loads(self.cli("workspace", "flush"))["pending"], 0)
        self.assertEqual(self.live.read_text().count("queued "), 2)
        self.assertEqual(self.cli("workspace", "flush"), self.cli("workspace", "status"))

    def test_two_exports_and_import(self):
        self.trees()
        self.cli("workspace","share")
        self.cli("set","try-gbm","--title","changed")
        self.cli("workspace","export")
        with (self.peer/"research/graph.jsonl").open("a") as f:
            f.write(json.dumps(dict(kind="Question", id="new-q", text="Another question?", status="open",
                                    at="2026-11-01"))+"\n")
        self.cli("workspace","import",cwd=self.peer)
        self.cli("workspace","export",cwd=self.peer)
        self.assertIn("new-q",self.live.read_text())
        self.assertIn("changed",self.live.read_text())

    def test_inherited_git_env_does_not_redirect(self):
        self.trees()
        self.cli("workspace","share")
        self.project = self.peer
        r = self.rgraph("set","model-q","--title","without git",env={"PATH":"/usr/bin:/bin","GIT_DIR":"/nonexistent"})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("without git", self.live.read_text())

    def test_non_git_boundary_and_nearest_graph(self):
        sub = self.project / "independent"
        sub.mkdir()
        self.assertNotEqual(run("where", "--json", cwd=sub, env=self.env).returncode, 0)
        shutil.copy(self.graph, sub / "graph.jsonl")
        self.git("init", "-q")
        found = json.loads(self.cli("where", "--json", cwd=sub))
        self.assertEqual(Path(found["graph"]["path"]), (sub / "graph.jsonl").resolve())

    def test_missing_snapshot_and_provenance(self):
        self.trees()
        self.cli("workspace", "share")
        shutil.rmtree(self.peer / "research")
        self.cli("outcome", "try-gbm", "A new observation", cwd=self.peer)
        work = next(o for o in map(json.loads, self.live.read_text().splitlines()) if o.get("id") == "try-gbm")
        item = work["outcomes"][-1]
        self.assertEqual(item["origin"]["head"], self.git("rev-parse", "HEAD").strip())
        self.assertIsNone(item["origin"]["branch"])
        self.assertTrue(item["uid"])
        self.cli("workspace", "export", cwd=self.peer)
        self.assertTrue((self.peer/"research/.graph/.gitignore").is_file())
        self.assertEqual((self.peer/"research/graph.jsonl").read_bytes(), self.live.read_bytes())

    def test_bare_with_two_checkouts(self):
        self.trees()
        bare = self.tmp / "bare"
        self.git("clone", "--bare", self.project, bare)
        for name in ("a", "b"):
            self.git("-C", bare, "worktree", "add", "--detach", self.tmp/name)
        self.cli("workspace", "share", cwd=self.tmp/"a")
        self.cli("set", "model-q", "--title", "Shared", cwd=self.tmp/"b")
        self.assertIn("Shared", (bare/"research-memory-v1/research/graph.jsonl").read_text())

    def test_conflicting_checkout_blocks_activation(self):
        self.trees()
        snap = self.peer / "research/graph.jsonl"
        snap.write_text(snap.read_text().replace("Can we", "Could we"))
        self.assertNotEqual(self.rgraph("workspace","share").returncode, 0)
        self.assertFalse(self.live.exists())
        self.assertIn("Could we",snap.read_text())

    def test_mcp_resolves_peer_source_and_compact_after_move(self):
        self.trees()
        self.on("data-q", session=agents.C, thread=agents.T)
        self.cli("workspace", "share")
        sub = self.peer / "src"
        sub.mkdir()
        request = {
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "rgraph_apply", "arguments": {
                "project_dir": str(sub), "session_key": key(thread=agents.T),
                "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "Peer evidence."}]
            }}
        }
        reply = json.loads(self.cli("mcp", payload=request))
        self.assertFalse(reply["result"]["isError"], reply)
        work = next(r for r in map(json.loads, self.live.read_text().splitlines())
                    if r.get("id") == "fetch-more-stations")
        self.assertIsNone(work["outcomes"][-1]["origin"]["branch"])
        shutil.rmtree(self.home)
        restored = self.context(self.hook("session-start", self.claude(
            agents.C, "SessionStart", cwd=str(sub), source="compact"), thread=agents.T))
        self.assertIn("data-q", restored)
        self.assertIn("Peer evidence.", restored)

    def test_queue_conflict_keeps_request(self):
        self.trees()
        self.cli("workspace", "share")
        lock = self.live.parent / ".graph/lock"
        lock.touch()
        lock.chmod(0o400)
        try:
            r = self.rgraph("apply", stdin=json.dumps({"request_id":"pending-one","ops":[
                {"op":"set","id":"model-q","title":"local change"}]}))
            self.assertIn("대기 중", r.stderr)
        finally:
            lock.chmod(0o600)
        self.cli("set","model-q","--title","peer change",cwd=self.peer)
        self.assertNotEqual(self.rgraph("workspace","flush").returncode, 0)
        self.assertEqual(json.loads(self.cli("workspace","status"))["pending"],1)
        self.assertIn("peer change",self.live.read_text())

    def test_native_reuse_cannot_enter_or_disable_another_thread(self):
        self.on("data-q", session=agents.C, thread=agents.T)
        for graph in ([], ["--graph", self.graph]):
            self.assertIsNone(json.loads(self.rgraph("where", "--json", session=agents.C,
                                                     thread="other").stdout)["session"])
            self.rgraph("off", *graph, session=agents.C, thread="other")
            self.assertEqual(json.loads(self.cli("where", "--json"))["session"]["primary_focus"], "data-q")
            shutil.rmtree(self.home, ignore_errors=True)

    def test_off_across_graphs_survives_cache_loss(self):
        self.on("data-q", session=agents.C, thread=agents.T)
        second = self.project / "other/graph.jsonl"
        second.parent.mkdir()
        shutil.copy(self.graph, second)
        self.on("model-q", "--graph", str(second), session=agents.C, thread=agents.T)
        self.cli("off")
        shutil.rmtree(self.home, ignore_errors=True)
        for cwd in (self.project, second.parent):
            r = self.hook("session-start", self.claude(agents.C, "SessionStart", source="compact",
                                                     cwd=str(cwd)), thread=agents.T)
            self.assertEqual(r.stdout, "")

    def test_inaccessible_store_cannot_reopen_stale_session(self):
        self.trees()
        self.on("data-q", session=agents.C, thread=agents.T)
        self.cli("workspace", "share")
        self.cli("off")
        store = self.live.parent.parent
        store.chmod(0)
        try:
            self.assertNotEqual(self.rgraph("where", "--json", thread=agents.T).returncode, 0)
            r = self.hook("session-start", self.claude(agents.C, "SessionStart", source="compact"),
                          thread=agents.T)
            self.assertEqual((r.returncode, r.stdout), (0, ""))
        finally:
            store.chmod(0o700)
        self.assertIsNone(json.loads(self.cli("where", "--json"))["session"])

    def test_pending_unreadable_and_delayed_focus(self):
        self.trees()
        self.on("data-q", session=agents.C, thread=agents.T)
        self.cli("workspace", "share")
        lock = self.live.parent / ".graph/lock"
        lock.touch()
        lock.chmod(0o400)
        try:
            r = self.rgraph("outcome", "fetch-more-stations", "Delayed.", thread=agents.T)
            self.assertIn("대기 중", r.stderr)
        finally:
            lock.chmod(0o600)
        queue = self.project / "research/.graph/pending"
        queue.chmod(0)
        try:
            self.assertNotEqual(self.rgraph("workspace", "status").returncode, 0)
            self.assertIsNone(json.loads(self.cli("where", "--json"))["workspace"]["pending"])
        finally:
            queue.chmod(0o700)
        self.cli("on", "root-q")
        self.cli("workspace", "flush")
        j = json.loads(self.cli("where", "--json", "--compact"))
        self.assertEqual(j["session"]["primary_focus"], "root-q")
        self.assertIn("fetch-more-stations", self.hook("prompt", self.claude(
            agents.C, "UserPromptSubmit", prompt="continue"), thread=agents.T).stdout)

    def test_resume_checks_code_even_with_identical_graph(self):
        self.trees()
        self.on("data-q", session=agents.C, thread=agents.T)
        self.cli("workspace", "share")
        self.hook("prompt", self.claude(agents.C, "UserPromptSubmit", prompt="next"), thread=agents.T)
        def resume(cwd):
            return self.context(self.hook("session-start", self.claude(
                agents.C, "SessionStart", source="resume", cwd=str(cwd)), thread=agents.T))
        self.assertIn("변경 없음", resume(self.project))
        self.assertIn("코드", resume(self.peer))
        (self.project / "modified").touch()
        self.assertIn("코드", resume(self.project))

    def test_amendment_provenance(self):
        self.trees()
        self.cli("on", "data-q")
        self.cli("workspace", "share")
        self.cli("outcome", "fetch-more-stations", "Initial.")
        def outcome():
            j = json.loads(self.cli("where", "--json", "--compact", cwd=self.peer))
            return next(w for w in j["focus"][0]["running"] if w["id"]=="fetch-more-stations")["outcomes"][-1]
        original = outcome()
        self.cli("outcome", "fetch-more-stations", "Correction.", "--amend", "o1", cwd=self.peer)
        changed = outcome()
        self.assertEqual(original["origin"], changed["origin"])
        self.assertNotEqual(changed["amended"]["origin"]["tree"], original["origin"]["tree"])
        self.cli("apply", payload={"ops":[{"op":"outcome_amend","work":"fetch-more-stations",
                                           "target":"o1","text":"Edited again."}]})
        self.assertEqual(original["origin"]["tree"], outcome()["amended"]["origin"]["tree"])

    def test_show_typo_explains_both_errors(self):
        r = self.rgraph("outcome", "try-gbm", "Result.", "--show", "supports:plot.png:text")
        self.assertEqual(r.returncode, 2)
        self.assertIn('--shows "supports|', r.stderr)
