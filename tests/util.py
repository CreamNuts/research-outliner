"""Shared test helpers. Tests drive only the CLI: arguments, stdin JSON, stdout, stderr, exit
codes and files on disk. `RGRAPH` picks the CLI under test (default: the plugin's `bin/rgraph`)."""

from __future__ import annotations

import datetime as dt
import hashlib
import json
import os
import shlex
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent / "plugin"
FIXTURES = Path(__file__).resolve().parent / "fixtures"
LAUNCHER = ROOT / "bin" / "rgraph"
RGRAPH = Path(os.environ.get("RGRAPH") or LAUNCHER).absolute()

# The variable each agent sets for its shell commands with its own session id.
AGENT_VARS = {"claude": "CLAUDE_CODE_SESSION_ID", "codex": "CODEX_SESSION_ID", "antigravity": "ANTIGRAVITY_CONVERSATION_ID"}
# What the agents and T3 Code put in the environment; a test sets only what it means to.
AGENT_ENV = (*AGENT_VARS.values(), "CODEX_THREAD_ID", "T3CODE_THREAD_ID", "CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT",
             "CODEX_HOME", "GEMINI_HOME", "RGRAPH_HOME")


def clean_env() -> dict:
    env = dict(os.environ)
    for name in AGENT_ENV:
        env.pop(name, None)
    return env


def run(*args: str, cwd=None, env: dict | None = None, stdin: str = "") -> subprocess.CompletedProcess:
    return subprocess.run([str(RGRAPH), *map(str, args)], input=stdin, capture_output=True, text=True,
                          cwd=cwd, env=env if env is not None else clean_env(), timeout=60)


def now(minutes_ago: float = 0) -> str:
    """A log timestamp, as the CLI writes it."""
    t = dt.datetime.now(dt.timezone.utc) - dt.timedelta(minutes=minutes_ago)
    return t.isoformat(timespec="microseconds")


def size(text: str) -> int:
    return len(text.encode("utf-8"))


def command_name() -> str:
    """How text for the agent names the CLI: the launcher's absolute path, quoted when it needs it."""
    p = os.path.realpath(LAUNCHER)
    return f'"{p}"' if p != shlex.quote(p) else p


# --- conversations, as the log files and pointers name them -------------------------------

def key(native: str | None = None, agent: str = "claude", thread: str | None = None) -> str:
    """A conversation's key: its T3 thread, else the agent's own session."""
    return f"t3:{thread}" if thread else f"{agent}:{native}"


def file_name(k: str) -> str:
    """The key as a file name: letters, digits and `-` as they are, any other byte as `_XX`."""
    return "".join(chr(b) if chr(b).isascii() and (chr(b).isalnum() or b == 0x2D) else f"_{b:02X}" for b in k.encode())


def short(k: str) -> str:
    """What the conversation's records carry as `in`."""
    return k[:8] if ":" not in k else hashlib.sha1(k.encode()).hexdigest()[:8]


class ProjectCase(unittest.TestCase):
    """A temp project with research/graph.jsonl (a copy of `fixture`), its own RGRAPH_HOME, HOME,
    CODEX_HOME and GEMINI_HOME."""

    fixture = "v3.jsonl"

    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="rgraph test "))
        self.project = self.tmp / "project"
        (self.project / "research").mkdir(parents=True)
        self.graph = str((self.project / "research" / "graph.jsonl").resolve())
        shutil.copy(FIXTURES / self.fixture, self.graph)
        self.home = self.tmp / "home"
        self.user_home = self.tmp / "user"
        self.env = {**clean_env(), "RGRAPH_HOME": str(self.home), "HOME": str(self.user_home),
                    "CODEX_HOME": str(self.user_home / ".codex"), "GEMINI_HOME": str(self.user_home / ".gemini")}

    def tearDown(self) -> None:
        shutil.rmtree(self.tmp, ignore_errors=True)

    def rgraph(self, *args: str, session: str | None = None, agent: str = "claude", thread: str | None = None,
               stdin: str = "", env: dict | None = None) -> subprocess.CompletedProcess:
        e = {**self.env, **(env or {})}
        if session:
            e[AGENT_VARS[agent]] = session
        if thread:
            e["T3CODE_THREAD_ID"] = thread
        return run(*args, cwd=self.project, env=e, stdin=stdin)

    def on(self, *args: str, **who) -> str:
        """`rgraph on` as the start skill runs it; returns its output."""
        r = self.rgraph("on", *args, **who)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def hook(self, event: str, payload: dict, agent: str | None = None, thread: str | None = None,
             env: dict | None = None) -> subprocess.CompletedProcess:
        args = ["hook", event, *(["--agent", agent] if agent else [])]
        return self.rgraph(*args, stdin=json.dumps(payload), thread=thread, env=env)

    # --- the session log and pointers, as files ---------------------------------

    def log_file(self, k: str) -> Path:
        return Path(self.graph).parent / ".graph" / "sessions" / f"{file_name(k)}.jsonl"

    def log(self, k: str) -> list[dict]:
        p = self.log_file(k)
        return [json.loads(x) for x in p.read_text().splitlines()] if p.exists() else []

    def log_append(self, k: str, kind: str, minutes_ago: float = 0, **fields) -> None:
        p = self.log_file(k)
        p.parent.mkdir(parents=True, exist_ok=True)
        with open(p, "a", encoding="utf-8") as fh:
            fh.write(json.dumps({"t": now(minutes_ago), "e": kind, **fields}, ensure_ascii=False) + "\n")

    def turn_on(self, native: str, question: str | None = None,
                agent: str = "claude", thread: str | None = None, minutes_ago: float = 0) -> str:
        """What `rgraph on` leaves behind. Returns the key."""
        k = key(native, agent, thread)
        self.log_append(k, "on", minutes_ago, question=question, graph=self.graph, agent=agent, native=native)
        (self.home / "sessions").mkdir(parents=True, exist_ok=True)
        (self.home / "sessions" / native).write_text(f"{self.graph}\n{k}\n")
        if thread:
            (self.home / "threads").mkdir(parents=True, exist_ok=True)
            (self.home / "threads" / file_name(k)).write_text(f"{self.graph}\n{k}\n")
        return k

    def mode(self, k: str) -> str:
        """on, off or ended: the last of on/joined, off and ended in the conversation's log."""
        e = next((e["e"] for e in reversed(self.log(k)) if e["e"] in ("on", "joined", "off", "ended")), "off")
        return "on" if e == "joined" else e

    def pointer(self, native: str) -> list[str] | None:
        p = self.home / "sessions" / native
        return p.read_text().splitlines() if p.exists() else None
