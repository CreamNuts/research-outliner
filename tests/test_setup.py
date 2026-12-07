"""`rgraph setup` on a machine made of temp folders: HOME, CODEX_HOME and GEMINI_HOME point into the
test's own folder, and PATH holds no agent, so nothing outside it is read or written."""

import filecmp
import json
import os
import shutil
import tempfile
import unittest
from pathlib import Path

from util import ROOT, clean_env, run

PROFILE = "ac0a3dfd6dddb20962cecff6ee5fe65e"


class SetupTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="rgraph setup "))
        self.user = self.tmp / "user"
        self.market = self.tmp / "marketplace"  # the checkout Claude Code keeps of this marketplace
        self.market.mkdir()
        (self.market / "plugin").symlink_to(ROOT)
        plugins = self.user / ".claude" / "plugins"
        plugins.mkdir(parents=True)
        (plugins / "known_marketplaces.json").write_text(json.dumps({"rgraph": {"installLocation": str(self.market)}}))
        (plugins / "installed_plugins.json").write_text(json.dumps({"version": 2, "plugins": {"research@rgraph": [{"scope": "user"}]}}))
        (self.user / ".codex").mkdir()
        (self.user / ".codex" / "config.toml").write_text('[marketplaces.rgraph]\nsource = "x"\n')
        self.gemini = self.user / ".gemini"
        self.gemini.mkdir()
        self.profile = self.user / ".t3" / "userdata" / "providers" / "antigravity" / PROFILE
        (self.profile / "config").mkdir(parents=True)
        self.env = {**clean_env(), "HOME": str(self.user), "CODEX_HOME": str(self.user / ".codex"),
                    "GEMINI_HOME": str(self.gemini), "PATH": f"/usr/bin{os.pathsep}/bin"}

    def tearDown(self) -> None:
        shutil.rmtree(self.tmp, ignore_errors=True)

    def setup_(self, *args: str) -> list[str]:
        r = run("setup", *args, env=self.env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def line(self, lines: list[str], start: str) -> str:
        return next(x for x in lines if x.startswith(start))

    def profile_(self, name: str) -> Path:
        """Another T3 Code Antigravity profile; returns where the plugin goes in it."""
        p = self.profile.parent / name
        (p / "config" / "plugins").mkdir(parents=True)
        return p / "config" / "plugins" / "research"

    def assertSameTree(self, a: Path, b: Path) -> None:
        files = lambda root: sorted(str(p.relative_to(root)) for p in root.rglob("*") if p.is_file())
        self.assertEqual(files(a), files(b))
        for rel in files(a):
            self.assertTrue(filecmp.cmp(a / rel, b / rel, shallow=False), rel)
            self.assertEqual(os.access(a / rel, os.X_OK), os.access(b / rel, os.X_OK), rel)

    def version(self, plugin: Path) -> str:
        return json.loads((plugin / ".antigravity-plugin" / "plugin.json").read_text())["version"]

    def set_version(self, plugin: Path, version: str) -> None:
        manifest = plugin / ".antigravity-plugin" / "plugin.json"
        manifest.write_text(json.dumps({**json.loads(manifest.read_text()), "version": version}))

    def test_report_then_install_with_antigravity_only(self):
        lines = self.setup_()
        self.assertEqual(self.line(lines, "Claude Code"), "Claude Code: 설치됨 (research@rgraph)")
        self.assertIn("설치 안 됨 — codex plugin add research@rgraph", self.line(lines, "Codex"))  # marketplace already added
        self.assertIn("설치 안 됨 — ln -s", self.line(lines, f"Antigravity ({self.gemini})"))
        self.assertIn("설치 안 됨 — rgraph setup --apply가", self.line(lines, f"Antigravity (T3 프로필 {PROFILE[:8]})"))
        self.assertIn("Antigravity /research-start", self.line(lines, "켜는 법"))
        self.assertFalse((self.gemini / "config").exists())  # a report writes nothing
        self.assertFalse((self.profile / "config" / "plugins").exists())

        self.setup_("--apply")
        link = self.gemini / "config" / "plugins" / "research"
        self.assertEqual(Path(os.readlink(link)), ROOT.resolve())  # Antigravity's own home follows the checkout
        copy = self.profile / "config" / "plugins" / "research"
        self.assertFalse(copy.is_symlink())  # T3's sandbox cannot follow a link into ~/.claude
        self.assertSameTree(copy, ROOT)
        self.assertEqual((self.user / ".codex" / "config.toml").read_text(), '[marketplaces.rgraph]\nsource = "x"\n')
        again = self.setup_("--apply")
        self.assertIn("설치됨", self.line(again, f"Antigravity ({self.gemini})"))
        self.assertIn("설치됨 (복사본", self.line(again, f"Antigravity (T3 프로필 {PROFILE[:8]})"))

    def test_a_t3_profile_gets_its_link_or_older_copy_replaced_and_nothing_else(self):
        source = self.version(ROOT)
        link = self.profile / "config" / "plugins" / "research"  # legacy symlink install
        link.parent.mkdir(parents=True)
        link.symlink_to(ROOT)
        older = self.profile_("b" * 32)
        shutil.copytree(ROOT, older)
        self.set_version(older, "0.0.0")
        (older / "skills" / "research-start" / "SKILL.md").write_text("old\n")
        newer = self.profile_("c" * 32)
        shutil.copytree(ROOT, newer)
        self.set_version(newer, "9.0.0")
        foreign = self.profile_("d" * 32)
        foreign.mkdir()
        (foreign / "README.md").write_text("someone else's\n")

        lines = self.setup_()
        self.assertIn("링크라서", self.line(lines, f"Antigravity (T3 프로필 {PROFILE[:8]})"))
        self.assertIn(f"복사본(0.0.0)이 원본({source})보다 오래됨 — rgraph setup --apply가 새로 복사합니다",
                      self.line(lines, "Antigravity (T3 프로필 bbbbbbbb)"))
        self.assertIn("새 버전이라 그대로 둡니다", self.line(lines, "Antigravity (T3 프로필 cccccccc)"))
        self.assertIn("이 플러그인이 아닌 것이 있어 그대로 둡니다", self.line(lines, "Antigravity (T3 프로필 dddddddd)"))
        self.assertIn("rgraph setup --apply로 새로 고칩니다", lines[-1])

        lines = self.setup_("--apply")
        for copy in (link, older):
            self.assertFalse(copy.is_symlink())
            self.assertSameTree(copy, ROOT)
        self.assertEqual(self.version(newer), "9.0.0")
        self.assertEqual(sorted(p.name for p in foreign.iterdir()), ["README.md"])
        self.assertEqual(sorted(p.name for p in older.parent.iterdir()), ["research"])  # no temporary left behind

    def test_a_plugins_json_registration_counts(self):
        (self.gemini / "config").mkdir()
        (self.gemini / "config" / "plugins.json").write_text(json.dumps({"entries": [{"path": str(self.market), "include_only": ["plugin"]}]}))
        lines = self.setup_("--apply")
        self.assertIn("설치됨", self.line(lines, f"Antigravity ({self.gemini})"))
        self.assertFalse((self.gemini / "config" / "plugins").exists())

    def test_apply_needs_the_plugin_folder(self):
        r = run("setup", "--apply", str(self.tmp), env=self.env)
        self.assertEqual(r.returncode, 1)
        self.assertFalse((self.gemini / "config").exists())


if __name__ == "__main__":
    unittest.main()
