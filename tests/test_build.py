"""The binaries the plugin ships are built from the Rust sources as they are now."""

import subprocess
import unittest

from util import ROOT


class BinariesTest(unittest.TestCase):
    def test_committed_binaries_match_the_sources(self):
        r = subprocess.run([str(ROOT.parent / "scripts" / "fingerprint")], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, (ROOT / "bin" / "FINGERPRINT").read_text(),
                         "plugin/bin/ is older than rgraph/ (or was built another way): run scripts/build")


if __name__ == "__main__":
    unittest.main()
