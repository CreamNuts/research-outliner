"""The per-conversation session log, as the CLI writes it and as every reader of it relies on."""

import json
import unittest
from pathlib import Path

from util import ProjectCase, key

A = "aaaaaaaa-0000-4000-8000-000000000001"

# The session-log event union: kind -> the fields it carries besides `t` and `e`.
EVENTS = {"on": {"question", "graph", "agent", "native"}, "joined": {"agent", "native"},
          "off": set(), "ended": set(), "read": {"ids"}, "write": {"ids", "hash"},
          "seen": {"input", "hash", "native", "agent"}, "nudge": {"rules"}}


class LogFormatTest(ProjectCase):
    def test_each_event_carries_exactly_its_fields(self):
        k = self.turn_on(A, "data-q")
        self.log_append(k, "ended")
        written = len(self.log(k))
        payload = {"session_id": A}
        self.hook("session-start", {**payload, "source": "resume"})  # joined
        self.rgraph("show", "compare-sources", session=A)  # read
        self.hook("prompt", {**payload, "prompt": "x"})  # seen
        r = self.rgraph("set", "try-gbm", "--status", "running", session=A)  # write
        self.assertEqual(r.returncode, 0, r.stderr)
        self.hook("session-end", payload)  # ended
        self.rgraph("off", session=A)  # off
        lines = self.log(k)[written:]
        self.assertEqual([e["e"] for e in lines], ["joined", "read", "seen", "write", "ended", "off"])
        for e in lines:
            self.assertEqual(set(e), {"t", "e"} | EVENTS[e["e"]], e)
        self.assertEqual((lines[0]["agent"], lines[0]["native"]), ("claude", A))
        self.assertEqual(lines[3]["ids"], ["try-gbm"])
        stamps = [e["t"] for e in self.log(k)]
        for t in stamps:
            self.assertRegex(t, r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{6}\+00:00$")
        self.assertEqual(stamps, sorted(stamps))

    def test_mode_is_the_last_of_on_joined_off_ended(self):
        fields = {"read": {"ids": ["data-q"]}, "joined": {"agent": "claude"}}
        cases = [((), False), (("read", "seen"), True), (("off", "read"), False), (("ended",), False),
                 (("off", "on"), True), (("ended", "joined"), True)]
        for n, (kinds, on) in enumerate(cases):
            sid = f"mode{n}"
            k = self.turn_on(sid, "data-q") if kinds else key(sid)
            for kind in kinds:
                extra = {"question": "data-q", "graph": self.graph, "agent": "claude"} if kind == "on" else {}
                self.log_append(k, kind, **fields.get(kind, {}), **extra, **({"native": sid} if kind in ("on", "joined") else {}))
            r = self.hook("session-start", {"session_id": sid, "source": "compact"})
            self.assertEqual((r.returncode, bool(r.stdout)), (0, on), kinds)


class LogTest(ProjectCase):
    def test_each_conversation_writes_its_own_file(self):
        ka = self.turn_on("aaa", "data-q")
        kb = self.turn_on("bbb")
        self.rgraph("show", "compare-sources", session="aaa")
        self.hook("session-end", {"session_id": "bbb"})
        names = sorted(p.name for p in (Path(self.graph).parent / ".graph" / "sessions").iterdir())
        self.assertEqual(names, ["claude_3Aaaa.jsonl", "claude_3Abbb.jsonl"])
        self.assertEqual([(e["e"], e.get("ids")) for e in self.log(ka)], [("on", None), ("read", ["compare-sources"])])
        self.assertEqual([e["e"] for e in self.log(kb)], ["on", "ended"])

    def test_torn_line_is_skipped(self):
        k = self.turn_on("aaa", "data-q")
        with open(self.log_file(k), "a") as fh:
            fh.write('{"t": "x", "e": "of')
        r = self.hook("session-start", {"session_id": "aaa", "source": "compact"})
        self.assertIn("연구 모드가 켜졌습니다", json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"])

    def test_a_conversation_from_before_agents_were_told_apart(self):
        (self.home / "sessions").mkdir(parents=True)
        (self.home / "sessions" / A).write_text(self.graph + "\n")
        self.log_append(A, "on", question="data-q", graph=self.graph)
        r = self.hook("session-start", {"session_id": A, "source": "compact"})
        text = json.loads(r.stdout)["hookSpecificOutput"]["additionalContext"]
        self.assertIn("연구 모드가 켜졌습니다 (질문 `data-q`)", text)
        self.hook("session-end", {"session_id": A})
        self.assertEqual([e["e"] for e in self.log(A)], ["on", "ended"])

    def test_bad_session_id_never_becomes_a_path(self):
        self.home.mkdir()
        (self.home / "escape").write_text(self.graph + "\n")
        escaped = Path(self.graph).parent / ".graph" / "escape.jsonl"
        escaped.parent.mkdir()
        escaped.write_text(json.dumps({"t": "2026-11-01T00:00:00.000000+00:00", "e": "on", "question": None,
                                       "graph": self.graph}) + "\n")
        r = self.hook("session-start", {"session_id": "../escape", "source": "compact"})
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        r = self.rgraph("on", session="../escape")
        self.assertEqual(r.returncode, 1)
        r = self.rgraph("on", thread="../escape")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(len(escaped.read_text().splitlines()), 1)
        self.assertEqual(sorted(p.name for p in self.home.iterdir()), ["escape"])


if __name__ == "__main__":
    unittest.main()
