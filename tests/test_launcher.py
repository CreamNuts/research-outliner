"""`bin/rgraph`, the launcher on PATH: it runs this machine's binary, and on a machine with none
it says so in one line, and a hook still exits 0."""

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from util import LAUNCHER, clean_env


class LauncherTest(unittest.TestCase):
    def run_on(self, system: str, machine: str, *args: str) -> subprocess.CompletedProcess:
        """The launcher on a machine whose `uname` says `system` and `machine`."""
        stub = Path(tempfile.mkdtemp(prefix="rgraph uname "))
        self.addCleanup(shutil.rmtree, stub, True)
        (stub / "uname").write_text(f'#!/bin/sh\ncase "$1" in -s) echo {system} ;; -m) echo {machine} ;; esac\n')
        (stub / "uname").chmod(0o755)
        env = {**clean_env(), "PATH": f"{stub}{os.pathsep}/usr/bin{os.pathsep}/bin"}
        return subprocess.run([str(LAUNCHER), *args], capture_output=True, text=True, env=env, timeout=60)

    def test_a_machine_with_no_binary(self):
        r = self.run_on("Linux", "aarch64", "hook", "prompt")  # a hook cannot know the mode, so it stays silent
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        r = self.run_on("Linux", "aarch64", "hook", "prompt", "--agent", "antigravity")  # silent, as Antigravity reads it
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "{}\n", ""))
        r = self.run_on("Darwin", "x86_64", "on")
        self.assertEqual((r.returncode, r.stdout, len(r.stderr.splitlines())), (1, "", 1))
        self.assertIn("Darwin x86_64", r.stderr)

    def test_each_platform_runs_its_binary(self):
        for system, machine, folder in (("Darwin", "arm64", "darwin-arm64"), ("Linux", "x86_64", "linux-x86_64")):
            binary = LAUNCHER.parent / folder / "rgraph"
            self.assertTrue(os.access(binary, os.X_OK), binary)
            if (os.uname().sysname, os.uname().machine) == (system, machine):
                r = self.run_on(system, machine, "--help")
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertTrue(r.stdout.startswith("usage: rgraph"))

    def test_a_symlink_to_the_launcher_finds_the_binaries(self):
        link = Path(tempfile.mkdtemp(prefix="rgraph link ")) / "rgraph"
        self.addCleanup(shutil.rmtree, link.parent, True)
        link.symlink_to(LAUNCHER)
        r = subprocess.run([str(link), "--help"], capture_output=True, text=True, env=clean_env(), timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)


if __name__ == "__main__":
    unittest.main()
