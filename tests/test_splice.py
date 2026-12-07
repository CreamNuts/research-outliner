import json
import unittest

from util import ProjectCase

DRAFT_RECS = [
    {"schema": "research-graph/v3", "project": "splice-demo"},
    {"id": "root", "kind": "Question", "text": "What works?", "status": "open", "at": "2026-01-01"},
    {"id": "old-run", "kind": "Work", "text": "An old run.", "status": "done", "at": "2026-01-02",
     "under": "root", "outcomes": [{"at": "2026-01-02", "text": "Baseline 3.1 degrees."}], "was": ["prior-need"]},
    {"id": "other-run", "kind": "Work", "text": "Another run.", "status": "running", "at": "2026-01-03", "under": "root"},
    {"id": "side", "kind": "Question", "text": "A side question?", "status": "parked", "at": "2026-01-04", "under": "root"},
]

FRAG_RECS = [
    {"id": "other-run", "kind": "Work", "text": "Another run, measured on twelve rooms.", "status": "done",
     "at": "2026-01-03", "under": "root",
     "outcomes": [{"at": "2026-01-05", "text": "Error fell from 3.1 to 1.2 degrees."}],
     "was": ["old-run"]},
    {"id": "new-claim", "kind": "Claim", "text": "The run helps.", "status": "supported",
     "at": "2026-01-05", "under": "root"},
]


def to_jsonl(rows: list[dict]) -> str:
    return "\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + "\n"


class SpliceTest(ProjectCase):
    def test_records_are_replaced_added_and_absorbed_by_id(self):
        draft, frag = self.tmp / "graph.draft.jsonl", self.tmp / "root.jsonl"
        draft.write_text(to_jsonl(DRAFT_RECS), encoding="utf-8")
        frag.write_text(to_jsonl(FRAG_RECS), encoding="utf-8")
        r = self.rgraph("splice", "--graph", str(draft), str(frag))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("바꿈 1 · 새로 1 · 흡수되어 지움 1", r.stdout)

        rows = [json.loads(x) for x in draft.read_text(encoding="utf-8").splitlines()]
        self.assertEqual(rows[0]["schema"], "research-graph/v3")
        self.assertEqual([x["id"] for x in rows[1:]], ["root", "other-run", "side", "new-claim"])
        other = next(x for x in rows[1:] if x["id"] == "other-run")
        self.assertEqual(other["status"], "done")
        self.assertEqual(other["was"], ["old-run", "prior-need"])  # absorbed record's `was` comes along

        shown = self.rgraph("--graph", str(draft), "show", "other-run", "prior-need").stdout
        self.assertIn("`prior-need`는 `other-run`에 합쳐졌습니다", shown)

    def test_a_broken_fragment_changes_nothing(self):
        draft, frag = self.tmp / "graph.draft.jsonl", self.tmp / "bad.jsonl"
        before = to_jsonl(DRAFT_RECS)
        draft.write_text(before, encoding="utf-8")
        frag.write_text(to_jsonl(FRAG_RECS) + to_jsonl(FRAG_RECS), encoding="utf-8")
        r = self.rgraph("splice", "--graph", str(draft), str(frag))
        self.assertEqual(r.returncode, 1)
        self.assertEqual(draft.read_text(encoding="utf-8"), before)


if __name__ == "__main__":
    unittest.main()
