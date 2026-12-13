"""The plugin folder as each agent loads it: Claude Code and Codex read `.claude-plugin/` and
`hooks/hooks.json`; Antigravity reads `.antigravity-plugin/plugin.json` and `hooks.json` at the root
and runs each hook command with `sh -c` in the plugin folder."""

import json
import re
import subprocess
import unittest

from util import ROOT, clean_env, run

ENV = {**clean_env(), "RGRAPH_HOME": "/nonexistent/rgraph-home"}  # no conversation anywhere


class ManifestTest(unittest.TestCase):
    def test_one_name_and_version_for_every_agent(self):
        claude = json.loads((ROOT / ".claude-plugin" / "plugin.json").read_text())
        agy = json.loads((ROOT / ".antigravity-plugin" / "plugin.json").read_text())
        self.assertEqual((claude["name"], claude["version"]), (agy["name"], agy["version"]))
        self.assertEqual(claude["name"], "research")
        cargo = (ROOT.parent / "rgraph" / "Cargo.toml").read_text()
        m = re.search(r'^version\s*=\s*"([^"]+)"', cargo, re.M)
        self.assertIsNotNone(m)
        self.assertEqual(m.group(1), claude["version"])
        ver = run("--version")
        self.assertEqual((ver.returncode, ver.stdout.strip()), (0, f"rgraph {claude['version']}"))


class ClaudeCodexHooksTest(unittest.TestCase):
    hooks = json.loads((ROOT / "hooks" / "hooks.json").read_text())["hooks"]

    def test_every_event_runs_a_hook_the_cli_knows(self):
        for event, groups in self.hooks.items():
            for g in groups:
                for h in g["hooks"]:
                    cmd = h["command"].replace("${CLAUDE_PLUGIN_ROOT}", str(ROOT))
                    r = subprocess.run(["sh", "-c", cmd], input="{}", capture_output=True, text=True, env=ENV, timeout=30)
                    self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""), cmd)

    def test_only_lifecycle_hooks_are_registered(self):
        self.assertEqual(set(self.hooks), {"SessionStart", "UserPromptSubmit", "SessionEnd"})
        self.assertNotIn("matcher", self.hooks["SessionStart"][0])
        self.assertLessEqual(self.hooks["SessionEnd"][0]["hooks"][0]["timeout"], 3)  # Codex caps it at 3 s


class AntigravityHooksTest(unittest.TestCase):
    hooks = json.loads((ROOT / "hooks.json").read_text())

    def test_each_command_answers_with_json_from_the_plugin_folder(self):
        (name, spec), = self.hooks.items()
        self.assertEqual(name, "research")
        self.assertEqual(set(spec), {"SessionStart", "PreInvocation"})
        for event, entries in spec.items():
            handlers = [h for e in entries for h in (e["hooks"] if "matcher" in e else [e])]
            for h in handlers:
                self.assertIn("--agent antigravity", h["command"])
                r = subprocess.run(["sh", "-c", h["command"]], input="{}", capture_output=True, text=True, cwd=ROOT,
                                   env=ENV, timeout=30)
                self.assertEqual((r.returncode, json.loads(r.stdout), r.stderr), (0, {}, ""), (event, h["command"]))


class AntigravityRulesTest(unittest.TestCase):
    """Antigravity loads a plugin's `rules/AGENTS.md` into every conversation (Claude Code and Codex
    read no plugin's `rules/`). It catches what T3 Code's skill picker inserts, which Antigravity
    passes on as plain text."""

    text = (ROOT / "rules" / "AGENTS.md").read_text()

    def test_it_names_the_eight_picker_triggers_and_where_their_skills_are(self):
        triggers = set(re.findall(r"`(\$[a-z][a-z:-]*)`", self.text))  # not `$HOME` in the path
        self.assertEqual(triggers, {
            "$research-start", "$research-where", "$research-explain", "$research-import",
            "$research:research-start", "$research:research-where", "$research:research-explain", "$research:research-import",
        })
        self.assertIn("`${GEMINI_HOME:-$HOME/.gemini}/config/plugins/research/skills/<name>/SKILL.md`", self.text)
        self.assertIn("`research-start`, `research-where`, `research-explain` or `research-import`", self.text)
        self.assertIn("standalone token", self.text)
        self.assertIn("start or end", self.text)
        self.assertIn("file-reading tool", self.text)
        self.assertNotIn("with your shell", self.text)
        for t in triggers:
            self.assertTrue((ROOT / "skills" / t.removeprefix("$").removeprefix("research:") / "SKILL.md").is_file(), t)


class SkillTest(unittest.TestCase):
    def test_skills_run_only_when_invoked_by_name_in_every_agent(self):
        for skill in ("research-start", "research-where", "research-explain", "research-import"):
            d = ROOT / "skills" / skill
            text = (d / "SKILL.md").read_text()
            self.assertIn("disable-model-invocation: true", text)  # Claude Code, Antigravity
            self.assertEqual((d / "agents" / "openai.yaml").read_text(), "policy:\n  allow_implicit_invocation: false\n")  # Codex
            # Claude Code runs every !`…` and fills every $ARGUMENTS; the fallback for the others repeats neither
            self.assertEqual(len(re.findall(r"!`", text)), 1, skill)
            self.assertEqual(text.count("$ARGUMENTS"), 1, skill)
            self.assertIn("two levels above this file", text)
        where = (ROOT / "skills" / "research-where" / "SKILL.md").read_text()
        self.assertIn("rgraph where --json --compact", where)
        self.assertIn("milestones_scope", where)
        self.assertIn("key_claims", where)
        self.assertIn("session_written_ids", where)
        self.assertIn("in_session", where)
        self.assertIn("touched_questions", where)
        self.assertIn("Never invent or derive a number", where)
        self.assertIn("집계 방식 미확인", where)
        self.assertIn("where.json", where)
        self.assertIn("file-reading tool", where)
        self.assertIn("750px", where)
        self.assertIn("html_render", where)
        explain = (ROOT / "skills" / "research-explain" / "SKILL.md").read_text()
        self.assertIn("rgraph where --json --compact", explain)
        for marker in ("STEP 1", "STEP 2", "STEP 3", "STEP 4", "--success", "--info", "--destructive",
                       "--accent", "--warning", "html_preview", "width=390", "html_render",
                       "Rule 2 ALWAYS overrides Rule 4", "No Naked Metaphors", "무엇을:", "누가 정함:",
                       "file-reading tool", "var(--success,", "미측정", "집계 방식 미확인", "where.json"):
            self.assertIn(marker, explain)
        imp = (ROOT / "skills" / "research-import" / "SKILL.md").read_text()
        self.assertNotIn("v1", imp)
        self.assertNotIn("migrate", imp)


if __name__ == "__main__":
    unittest.main()
