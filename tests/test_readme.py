"""Check that the public example is usable as a complete project graph."""

from pathlib import Path

from util import ProjectCase, ROOT


class ReadmeTest(ProjectCase):
    def test_example_graph(self):
        readme = (ROOT.parent / "README.md").read_text(encoding="utf-8")
        examples = readme.split("```jsonl\n")[1:]
        self.assertTrue(examples, "Missing README graph example")
        for block in examples:
            Path(self.graph).write_text(block.split("```", 1)[0], encoding="utf-8")
            result = self.rgraph("check", "--all")
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertNotIn("권고", result.stdout)
