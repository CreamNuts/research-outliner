"""Record `title` support and forward-compatible preservation of unknown fields."""

import json
import unittest
from pathlib import Path

from util import ProjectCase


def rows(path: str | Path) -> list[dict]:
    return [json.loads(x) for x in Path(path).read_text(encoding="utf-8").splitlines()]


class TitleTest(ProjectCase):
    def test_a_write_keeps_fields_this_version_does_not_know(self):
        # a newer rgraph may add fields; an older one rewriting the file must not drop them
        lines = rows(self.graph)
        for r in lines[1:]:
            if r["id"] == "data-q":
                r["future_field"] = {"kept": True}
        Path(self.graph).write_text("\n".join(json.dumps(r, ensure_ascii=False) for r in lines) + "\n")
        r = self.rgraph("set", "fetch-more-stations", "--status", "parked")
        self.assertEqual(r.returncode, 0, r.stderr)
        data_q = next(x for x in rows(self.graph)[1:] if x["id"] == "data-q")
        self.assertEqual(data_q["future_field"], {"kept": True})

    def test_splice_keeps_a_title_the_fragment_leaves_out(self):
        self.rgraph("set", "fetch-more-stations", "--title", "북부 관측소 수집")
        frag = self.tmp / "frag.jsonl"
        frag.write_text(json.dumps({"id": "fetch-more-stations", "kind": "Work", "text": "Collect northern archives.",
                                    "status": "done", "at": "2026-11-25", "under": "data-q",
                                    "outcomes": [{"at": "2026-11-27", "text": "Northern error fell to 1.3 degrees."}]},
                                   ensure_ascii=False) + "\n")
        r = self.rgraph("splice", "--graph", self.graph, str(frag))
        self.assertEqual(r.returncode, 0, r.stderr)
        work = next(x for x in rows(self.graph)[1:] if x["id"] == "fetch-more-stations")
        self.assertEqual((work["status"], work["title"]), ("done", "북부 관측소 수집"))

    def test_a_title_with_a_line_break_stays_on_one_outline_line(self):
        self.rgraph("set", "data-q", "--title", "관측\n소스 선정")
        out = self.rgraph("outline").stdout
        line = next(x for x in out.splitlines() if "`data-q`" in x)
        self.assertIn("관측 소스 선정 (`data-q`)", line)

    def test_adding_without_a_title_is_flagged_and_check_counts_the_untitled(self):
        r = self.rgraph("add", "claim", "winter-bias", "--text", "위성 오차는 겨울에 커진다.", "--under", "data-q")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("title이 없습니다", r.stdout)
        self.assertRegex(self.rgraph("check").stdout, r"title 없는 기록 \d+개")


if __name__ == "__main__":
    unittest.main()
