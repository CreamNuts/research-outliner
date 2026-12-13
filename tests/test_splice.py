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

    def test_expect_hash_rejects_empty_and_short_prefix_and_switch_is_lock_verified(self):
        draft, frag = self.tmp / "graph.draft.jsonl", self.tmp / "root.jsonl"
        draft.write_text(to_jsonl(DRAFT_RECS), encoding="utf-8")
        frag.write_text(to_jsonl(FRAG_RECS), encoding="utf-8")

        # Empty string and 1-char prefix must be rejected by splice
        r_empty = self.rgraph("splice", "--graph", str(draft), "--expect-hash", "", str(frag))
        self.assertEqual(r_empty.returncode, 1)
        self.assertIn("12자리", r_empty.stderr)

        r_short = self.rgraph("splice", "--graph", str(draft), "--expect-hash", "a", str(frag))
        self.assertEqual(r_short.returncode, 1)
        self.assertIn("12자리", r_short.stderr)

        # Survey prints exact 12-hex fingerprint
        import hashlib
        fp = hashlib.sha1(draft.read_bytes()).hexdigest()[:12]
        r_ok = self.rgraph("splice", "--graph", str(draft), "--expect-hash", fp, str(frag))
        self.assertEqual(r_ok.returncode, 0, r_ok.stderr)

        # `rgraph switch`: Path A (`--expect-hash none`) promotes cleanly into a new target
        target = self.tmp / "fresh" / "graph.jsonl"
        r_sw1 = self.rgraph("switch", "--graph", str(target), "--expect-hash", "none", "--keep-draft", str(draft))
        self.assertEqual(r_sw1.returncode, 0, r_sw1.stderr)
        self.assertTrue(target.is_file())
        self.assertTrue(draft.is_file())

        # Re-running `--expect-hash none` when target now exists is refused
        r_sw_race = self.rgraph("switch", "--graph", str(target), "--expect-hash", "none", str(draft))
        self.assertEqual(r_sw_race.returncode, 1)
        self.assertIn("새로 생겼습니다", r_sw_race.stderr)

        # Path B without `--expect-hash` on an existing target is refused
        r_no_h = self.rgraph("switch", "--graph", str(target), str(draft))
        self.assertEqual(r_no_h.returncode, 1)
        self.assertIn("--expect-hash", r_no_h.stderr)

        # Path B with wrong hash is refused
        r_bad_h = self.rgraph("switch", "--graph", str(target), "--expect-hash", "000000000000", str(draft))
        self.assertEqual(r_bad_h.returncode, 1)
        self.assertIn("바뀌었습니다", r_bad_h.stderr)

        # Path B with exact 12-hex hash + backup succeeds and deletes draft
        cur_fp = hashlib.sha1(target.read_bytes()).hexdigest()[:12]
        backup = self.tmp / "fresh" / "graph.prev.jsonl"
        r_sw2 = self.rgraph("switch", "--graph", str(target), "--expect-hash", cur_fp, "--backup", str(backup), str(draft))
        self.assertEqual(r_sw2.returncode, 0, r_sw2.stderr)
        self.assertTrue(backup.is_file())
        self.assertFalse(draft.exists())

        # Switch refuses a draft with hard violations
        bad_draft = self.tmp / "broken.draft.jsonl"
        bad_draft.write_text(to_jsonl([
            {"schema": "research-graph/v3", "project": "bad"},
            {"id": "q1", "kind": "Question", "text": "Q?", "status": "open", "at": "2026-01-01"},
            {"id": "w1", "kind": "Work", "text": "Done without outcome.", "status": "done", "at": "2026-01-01", "under": "q1"},
        ]), encoding="utf-8")
        cur_fp2 = hashlib.sha1(target.read_bytes()).hexdigest()[:12]
        r_bad_d = self.rgraph("switch", "--graph", str(target), "--expect-hash", cur_fp2, str(bad_draft))
        self.assertEqual(r_bad_d.returncode, 1)
        self.assertIn("구조 위반", r_bad_d.stderr)


if __name__ == "__main__":
    unittest.main()
