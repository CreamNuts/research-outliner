import re
import shutil
import unittest

from util import FIXTURES, ProjectCase


class SurveyTest(ProjectCase):
    def test_it_lists_graphs_sources_and_past_conversations(self):
        logs = self.project / "research" / "logs"
        logs.mkdir()
        (logs / "run-1.md").write_text("# run 1\n")
        config = self.tmp / "config"
        convs = config / "projects" / re.sub(r"[^A-Za-z0-9]", "-", str(self.project.resolve()))
        convs.mkdir(parents=True)
        (convs / "a.jsonl").write_text("{}\n")
        self.env["CLAUDE_CONFIG_DIR"] = str(config)
        r = self.rgraph("survey")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(r.stdout, r"research/graph\.jsonl — v3 · Question 3.*권고 1건")
        self.assertNotIn("위반 ", r.stdout)
        self.assertIn("research/logs · 1 · run-1.md", r.stdout)
        self.assertIn("지난 대화: " + str(convs) + " · 1개", r.stdout)

    def test_survey_reports_violations_on_messy_v3(self):
        shutil.copy(FIXTURES / "broken.jsonl", self.project / "research" / "graph.jsonl")
        r = self.rgraph("survey")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(r.stdout, r"위반 \d+건")
        self.assertNotIn("위반 0건", r.stdout)

    def test_no_graph_is_said_plainly(self):
        (self.project / "research" / "graph.jsonl").unlink()
        self.env["CLAUDE_CONFIG_DIR"] = str(self.tmp / "none")
        r = self.rgraph("survey")
        self.assertIn("그래프: 없음", r.stdout)
        self.assertIn("지난 대화: 없음", r.stdout)


if __name__ == "__main__":
    unittest.main()
