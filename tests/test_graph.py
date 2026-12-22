"""graph.jsonl v3 as the CLI reads and indexes it: record order, structured links, staleness."""

import json
import unittest
from pathlib import Path

from util import ProjectCase, run


class ParseTest(ProjectCase):
    def test_where_json_exposes_project_counts_and_tree(self):
        r = self.rgraph("where", "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        data = json.loads(r.stdout)
        self.assertEqual(data["graph"]["project"], "toy-weather")
        self.assertEqual(data["graph"]["counts"], {"Question": 3, "Claim": 2, "Work": 3, "Decision": 2})
        self.assertEqual([n["id"] for n in data["roots"]], ["root-q"])
        self.assertEqual([c["id"] for c in data["roots"][0]["children"]], ["data-q", "model-q"])
        data_q = data["roots"][0]["children"][0]
        self.assertEqual(data_q["position"]["at"], "2026-11-20")

    def test_replaces_reason_text_never_hides_mentioned_ids(self):
        # `stations-beat-satellite` replaces `stations-are-enough` and mentions `compare-sources` in its `why`.
        # Only `stations-are-enough` is replaced; `compare-sources` stays intact and visible in scope.
        out = self.rgraph("scope", "data-q").stdout
        self.assertIn("`stations-beat-satellite` [supported]", out)
        self.assertIn("(지지 1)", out)
        self.assertNotIn("`stations-are-enough` [", out)
        self.assertIn("- 2026-11-15 `compare-sources`:", out)

    def test_per_outcome_bears_shows_and_decision_on_and_uses(self):
        out = self.rgraph("scope", "data-q").stdout
        self.assertIn("→ supports `stations-beat-satellite` [근거 1]", out)
        self.assertIn("on: `compare-sources`", out)
        shown_dec = self.rgraph("show", "use-stations").stdout
        self.assertIn("- `try-gbm` [Work planned]", shown_dec)
        shown_work = self.rgraph("show", "try-gbm").stdout
        self.assertIn("- uses: `use-stations`", shown_work)

    def test_descendant_outcome_marks_parent_question_stale(self):
        # Add a newer outcome under data-q (2026-11-28 > data-q's 2026-11-20 position)
        r = self.rgraph("outcome", "fetch-more-stations", "북부 45개 관측소 아카이브 확보 완료.", "--at", "2026-11-28", "--done")
        self.assertEqual(r.returncode, 0, r.stderr)
        out = self.rgraph("outline").stdout
        self.assertIn("`data-q` [open] 2026-11-20 입장 [낡음]:", out)
        scope = self.rgraph("scope", "data-q").stdout
        self.assertIn("검토 대기 결과 1개: `fetch-more-stations#o1`", scope)

    def test_bad_jsonl_and_duplicates_are_reported_by_check(self):
        odd = self.tmp / "odd.jsonl"
        odd.write_text(
            '{"schema":"research-graph/v3","project":"odd"}\n'
            '{"id":"q","kind":"Question","text":"Root?","status":"open","at":"2026-11-01"}\n'
            '{not json\n'
            '{"id":"q","kind":"Question","text":"Dup?","status":"open","at":"2026-11-02"}\n'
        )
        lines = run("--graph", odd, "check").stdout.splitlines()
        self.assertIn("3: 읽을 수 없는 JSONL 줄: {not json", lines)
        self.assertIn("4: `q` 같은 id가 2행에 이미 있음", lines)


class SchemaTest(ProjectCase):
    def test_unknown_schema_is_refused(self):
        other = self.tmp / "other.jsonl"
        other.write_text('{"schema":"something-else/v9","project":"x"}\n')
        r = run("--graph", other, "outline")
        self.assertEqual(r.returncode, 1)
        self.assertIn("something-else/v9", r.stderr)

    def test_missing_meta_header_is_refused(self):
        other = self.tmp / "nometa.jsonl"
        other.write_text('{"id":"q","kind":"Question","text":"Root?","status":"open","at":"2026-11-01"}\n')
        r = run("--graph", other, "outline")
        self.assertEqual(r.returncode, 1)
        self.assertIn("research-graph/v3", r.stderr)


if __name__ == "__main__":
    unittest.main()
