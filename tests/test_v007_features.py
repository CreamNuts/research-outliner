"""Tests for v0.0.7 features & fixes:
- `covers` writer compaction (earlier positions keep only what they newly reviewed) and `show`'s
  per-position `#N [hash]` lines with newest-first review notes
- `position --amend <N|latest>` (CLI, `apply`, MCP `position_amend`)
- `find --offset` paging, `graph_hash`, strict `--limit`/`--status` validation
- `set --rm-ref` (and apply `remove_ref`)
- `shows` paths normalized to the project root on every write path
- CLI hints for common wrong spellings, and Claim advisories that name the command to run
"""

import hashlib
import json
import re
import shutil
from pathlib import Path

from util import ProjectCase, size

SID = "dddddddd-0000-4000-8000-000000000007"


def dated_hash(at: str, text: str) -> str:
    return hashlib.sha1(f"{at}|{text}".encode()).hexdigest()[:8]


def jsonl(*records: dict) -> str:
    return "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in records)


HEADER = {"schema": "research-graph/v3", "project": "toy-weather"}


class Base(ProjectCase):
    def records(self, path: str | None = None) -> dict:
        lines = Path(path or self.graph).read_text(encoding="utf-8").splitlines()[1:]
        return {r["id"]: r for r in (json.loads(x) for x in lines if x.strip())}

    def write_graph(self, *records: dict) -> None:
        Path(self.graph).write_text(jsonl(HEADER, *records), encoding="utf-8")

    def raw(self, path: str | None = None) -> str:
        return Path(path or self.graph).read_text(encoding="utf-8")

    def ok(self, *args: str, **kw):
        r = self.rgraph(*args, **kw)
        self.assertEqual(r.returncode, 0, (args, r.stdout, r.stderr))
        return r

    def fails_without_writing(self, *args: str, code: int = 1, **kw):
        before = self.raw()
        r = self.rgraph(*args, **kw)
        self.assertEqual(r.returncode, code, (args, r.stdout, r.stderr))
        self.assertEqual(self.raw(), before, args)
        return r

    def mcp(self, *calls: dict) -> dict:
        reqs = [{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}}]
        for n, (name, args) in enumerate(calls, start=10):
            reqs.append({"jsonrpc": "2.0", "id": n, "method": "tools/call", "params": {"name": name, "arguments": args}})
        r = self.rgraph("mcp", stdin="\n".join(json.dumps(x, ensure_ascii=False) for x in reqs) + "\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        return {o["id"]: o for o in (json.loads(l) for l in r.stdout.splitlines() if l.strip())}

    def pending(self, qid: str) -> list[str]:
        """The `brief` lines that name unreviewed outcomes (empty when none)."""
        out = self.ok("brief", qid).stdout
        if "검토 대기 결과" not in out:
            return []
        return sorted(set(re.findall(r"`([a-z0-9-]+#o?\d+)`", out.split("검토 대기 결과", 1)[1].split("\n\n", 1)[0])))


# --- covers compaction ------------------------------------------------------------------------

def legacy_5x10() -> tuple[list[dict], list[dict]]:
    """A Question with 5 positions, each holding the full snapshot of the 10 outcomes so far (2 new
    per position), the way v0.0.6 wrote them."""
    outcomes = []
    for i in range(1, 11):
        outcomes.append({"id": f"o{i}", "at": f"2026-11-{i + 1:02d}", "text": f"Sensor drift reading {i}."})
    positions = []
    for p in range(1, 6):
        at = f"2026-11-{2 * p + 1:02d}"
        covers = [f"sensor-run#{o['id']}@{dated_hash(o['at'], o['text'])}" for o in outcomes[: 2 * p]]
        positions.append({"at": at, "ts": f"{at}T12:00:00.000000+00:00", "text": f"Stance {p}: drift stays small.",
                          "covers": covers})
    return outcomes, positions


class CoversCompactionTest(Base):
    def legacy(self) -> None:
        outcomes, positions = legacy_5x10()
        self.write_graph(
            {"id": "temp-q", "kind": "Question", "text": "Do the sensors drift?", "status": "open", "at": "2026-11-01",
             "positions": positions},
            {"id": "sensor-run", "kind": "Work", "text": "Log the sensor drift.", "status": "done", "at": "2026-11-01",
             "under": "temp-q", "outcomes": outcomes},
        )

    def covers(self) -> list[list[str]]:
        return [p.get("covers", []) for p in self.records()["temp-q"]["positions"]]

    def test_legacy_snapshots_shrink_and_the_unreviewed_set_never_moves(self):
        self.legacy()
        before_covers = self.covers()
        self.assertEqual(sum(map(len, before_covers)), 2 + 4 + 6 + 8 + 10)
        # An outcome newer than the latest position, and a covered one rewritten after review.
        self.ok("outcome", "sensor-run", "Sensor drift reading 11.", "--at", "2026-11-20")
        pending_before = self.pending("temp-q")
        self.assertEqual(pending_before, ["sensor-run#o11"])

        # Any position write compacts: amending an earlier position's wording is the gentlest one.
        self.ok("position", "temp-q", "--amend", "1", "Stance 1: drift stays small at first.")
        after = self.covers()
        # The last position keeps its full snapshot; the others keep only what they newly reviewed.
        self.assertEqual(after[-1], before_covers[-1])
        self.assertEqual(after[:-1], [c[-2:] for c in before_covers[:-1]])
        # Literal "≤ outcomes" is impossible while the latest keeps a full snapshot: earlier positions
        # hold at most one entry per outcome, and the grand total at most two.
        self.assertLessEqual(sum(map(len, after[:-1])), 10)
        self.assertLessEqual(sum(map(len, after)), 2 * 10)
        self.assertEqual(self.pending("temp-q"), pending_before)

        # Idempotent: another write leaves the compacted lists as they are.
        self.ok("position", "temp-q", "--amend", "2", "Stance 2: drift stays small, again.")
        self.assertEqual(self.covers(), after)

        # Rewriting a covered outcome flags it again; `--hold` reviews it, and only the latest moves.
        self.ok("outcome", "sensor-run", "--amend", "o3", "Sensor drift reading 3, recalibrated.")
        self.assertEqual(self.pending("temp-q"), ["sensor-run#o11", "sensor-run#o3"])
        self.ok("position", "temp-q", "--hold", "--at", "2026-11-21")
        self.assertEqual(self.pending("temp-q"), [])
        held = self.covers()
        self.assertEqual(held[:-1], after[:-1])
        records = self.records()
        o3 = next(o for o in records["sensor-run"]["outcomes"] if o["id"] == "o3")
        self.assertIn(f"sensor-run#o3@{dated_hash(o3['at'], o3['text'])}", held[-1])
        self.assertEqual(len(held[-1]), 11)
        self.assertEqual(self.ok("check").returncode, 0)

    def test_new_positions_keep_deltas_and_full_latest_snapshot(self):
        self.turn_on(SID, "data-q")
        self.ok("outcome", "fetch-more-stations", "North batch one.", "--at", "2026-12-01", session=SID)
        self.ok("position", "data-q", "Stations still lead.", "--at", "2026-12-02", session=SID)
        self.ok("outcome", "fetch-more-stations", "North batch two.", "--at", "2026-12-03", session=SID)
        self.ok("position", "data-q", "Stations lead after batch two.", "--at", "2026-12-04", session=SID)
        self.ok("position", "data-q", "Stations lead, restated.", "--at", "2026-12-05", session=SID)
        pos = self.records()["data-q"]["positions"]
        self.assertEqual(len(pos), 5)
        full = [c for c in pos[-1]["covers"]]
        self.assertEqual(len(full), 3)  # compare-sources#1 + two north batches
        self.assertEqual(len(pos[2]["covers"]), 2)  # compare-sources#1 + batch one, all new then
        self.assertEqual([c.split("@")[0] for c in pos[3]["covers"]], ["fetch-more-stations#o2"])
        self.assertNotIn("covers", pos[0])  # nothing reviewed, nothing written
        self.assertEqual(self.pending("data-q"), [])

    def test_apply_position_compacts_the_same_way(self):
        self.ok("outcome", "fetch-more-stations", "North batch one.", "--at", "2026-12-01")
        ops = {"ops": [{"op": "position", "question": "data-q", "text": f"Reviewed stance {n}.", "at": f"2026-12-0{n + 1}"}
                       for n in (1, 2, 3)]}
        r = self.rgraph("apply", stdin=json.dumps(ops))
        self.assertEqual(r.returncode, 0, r.stderr)
        pos = self.records()["data-q"]["positions"]
        self.assertEqual(len(pos), 5)
        self.assertEqual(len(pos[-1]["covers"]), 2)
        self.assertEqual(pos[2]["covers"], pos[-1]["covers"])  # the first review: everything is new
        self.assertNotIn("covers", pos[3])  # same snapshot again: no delta at all

    def test_show_numbers_positions_absolutely_with_newest_first_review_notes(self):
        outcomes = [{"id": f"o{i}", "at": f"2026-11-{i + 2:02d}", "text": f"Gust sample {i}."} for i in range(1, 7)]
        outcomes += [{"id": "o7", "at": "2026-11-15", "text": "Gust sample 7."},
                     {"id": "o8", "at": "2026-11-16", "text": "Gust sample 8."}]
        ref = lambda o: f"gust-run#{o['id']}@{dated_hash(o['at'], o['text'])}"  # noqa: E731
        first_six = [ref(o) for o in outcomes[:6]]
        positions = [
            {"at": "2026-11-01", "text": "Stance one."},
            {"at": "2026-11-02", "text": "Stance two."},
            {"at": "2026-11-10", "text": "Stance three.", "covers": first_six},
            {"at": "2026-11-11", "text": "Stance four.", "covers": first_six},
            {"at": "2026-11-12", "text": "Stance five.", "covers": first_six},
            {"at": "2026-11-13", "text": "Stance six.", "covers": first_six},
            {"at": "2026-11-14", "text": "Stance seven.", "covers": first_six},
            {"at": "2026-11-20", "text": "Stance eight.",
             "covers": [*first_six, ref(outcomes[6]), ref(outcomes[7]), "gone-run#o1@abcd1234"]},
        ]
        self.write_graph(
            {"id": "wind-q", "kind": "Question", "text": "Are gusts predictable?", "status": "open", "at": "2026-11-01",
             "positions": positions},
            {"id": "gust-run", "kind": "Work", "text": "Sample gusts.", "status": "done", "at": "2026-11-01",
             "under": "wind-q", "outcomes": outcomes},
        )
        out = self.ok("show", "wind-q").stdout
        self.assertIn("이전 position 2건 생략", out)
        lines = [l for l in out.splitlines() if l.startswith("  - position #")]
        self.assertEqual([re.match(r"  - position #(\d+)", l).group(1) for l in lines], ["3", "4", "5", "6", "7", "8"])
        third = lines[0]
        self.assertIn(f"position #3 [{dated_hash('2026-11-10', 'Stance three.')}]: 2026-11-10 | Stance three.", third)
        self.assertTrue(third.endswith("[검토: gust-run#o6, gust-run#o5, gust-run#o4, gust-run#o3 외 2건]"), third)
        for l in lines[1:5]:
            self.assertNotIn("[검토", l)
        self.assertTrue(lines[5].endswith("[검토: gust-run#o8, gust-run#o7, gone-run#o1]"), lines[5])
        self.assertNotIn("@", "\n".join(lines))

        full = self.ok("show", "wind-q", "--full").stdout
        flines = [l for l in full.splitlines() if l.startswith("  - position #")]
        self.assertEqual(len(flines), 8)
        self.assertIn(f"position #1 [{dated_hash('2026-11-01', 'Stance one.')}]", flines[0])
        self.assertNotIn(" 외 ", flines[2])
        self.assertIn(ref(outcomes[5]) + ", " + ref(outcomes[4]), flines[2])
        self.assertIn(", gone-run#o1@abcd1234]", flines[7])


# --- position --amend ------------------------------------------------------------------------

OLD2 = "Station data beats the satellite feed by 2 °C, so the model reads stations."


class PositionAmendTest(Base):
    def test_amend_changes_only_text_archives_the_original_and_is_not_a_review(self):
        self.turn_on(SID, "data-q")
        self.ok("outcome", "fetch-more-stations", "North archive adds 40 stations.", "--at", "2026-12-01", session=SID)
        self.assertEqual(self.pending("data-q"), ["fetch-more-stations#o1"])
        before = self.records()["data-q"]["positions"]
        new = "Stations beat the satellite feed by 2 °C; train on stations."
        r = self.ok("position", "data-q", "--amend", "2", new, session=SID)
        self.assertIn(f"position #2 수정함: `data-q` (2026-11-20, [{dated_hash('2026-11-20', new)}])", r.stdout)
        self.assertIn(f"  이전: {OLD2}", r.stdout)
        rec = self.records()["data-q"]
        self.assertEqual(len(rec["positions"]), 2)
        self.assertEqual(rec["positions"][1], {**before[1], "text": new})
        self.assertEqual(rec["positions"][0], before[0])
        self.assertIn(f"[2026-11-20 position #2 원문] {OLD2}", rec["detail"])
        self.assertEqual(self.pending("data-q"), ["fetch-more-stations#o1"])

        # Same sentence: nothing written.
        same = self.raw()
        r_same = self.ok("position", "data-q", "--amend", "2", new, session=SID)
        self.assertIn("변경 없음", r_same.stdout)
        self.assertEqual(self.raw(), same)

        # `--no-keep-detail` leaves the detail alone.
        self.ok("position", "data-q", "--amend", "#1", "Stations lead in early tests.", "--no-keep-detail", session=SID)
        rec = self.records()["data-q"]
        self.assertEqual(rec["positions"][0]["text"], "Stations lead in early tests.")
        self.assertNotIn("position #1 원문", rec["detail"])

    def test_bad_amend_calls_change_nothing(self):
        cases = [
            (("position", "data-q", "--amend", "새 문장만"), "--amend 값"),
            (("position", "data-q", "--amend", "0", "x"), "--amend 값"),
            (("position", "data-q", "--amend", "3", "x"), "유효 범위: 1~2"),
            (("position", "data-q", "--amend", "1", "x", "--hold"), "--hold"),
            (("position", "data-q", "--amend", "1", "x", "--covers", "compare-sources#1"), "--covers"),
            (("position", "data-q", "--amend", "1", "x", "--at", "2026-12-01"), "--at"),
            (("position", "data-q", "--amend", "1"), "새 position 문장"),
            (("position", "data-q", "--amend", "latest", "x"), "position이 2건"),
            (("position", "data-q", "--amend", "latest", "x", "--expect-hash", "0000"), "바뀌었습니다"),
            (("position", "data-q", "--amend", "2", "x", "--expect-hash", dated_hash("2026-11-20", OLD2)[:3]), "바뀌었습니다"),
            (("position", "data-q", "x", "--expect-hash", "abcd"), "--amend와 함께"),
            (("position", "data-q", "x", "--no-keep-detail"), "--amend와 함께"),
            (("position", "use-stations", "--amend", "1", "x"), "Question이 아닙니다"),
        ]
        for args, msg in cases:
            r = self.fails_without_writing(*args)
            self.assertIn(msg, r.stderr, args)

    def test_latest_needs_a_hash_only_when_ambiguous(self):
        h = dated_hash("2026-11-20", OLD2)
        self.ok("position", "data-q", "--amend", "latest", "Latest stance, tightened.", "--expect-hash", h[:6])
        self.assertEqual(self.records()["data-q"]["positions"][1]["text"], "Latest stance, tightened.")
        self.ok("add", "question", "wind-q", "--text", "Are gusts predictable?", "--under", "root-q")
        self.ok("position", "wind-q", "Gusts look seasonal.")
        self.ok("position", "wind-q", "--amend", "latest", "Gusts look seasonal in winter.")
        self.assertEqual(self.records()["wind-q"]["positions"][0]["text"], "Gusts look seasonal in winter.")

    def test_long_amend_gets_the_length_advisory(self):
        r = self.ok("position", "data-q", "--amend", "2", "가" * 170)
        self.assertIn("권고: `data-q` position이 170자입니다", r.stdout)
        self.assertIn("--amend 2", r.stdout)

    def test_apply_and_mcp_position_amend_match_the_cli(self):
        new = "Stations beat the satellite feed; the model reads stations."
        apply_graph = str(Path(self.graph).parent / "apply.jsonl")
        mcp_graph = str(Path(self.graph).parent / "mcp.jsonl")
        shutil.copy(self.graph, apply_graph)
        shutil.copy(self.graph, mcp_graph)
        self.ok("position", "data-q", "--amend", "2", new)

        op = {"op": "position_amend", "question": "data-q", "target": 2, "text": new}
        before = self.raw(apply_graph)
        dry = self.rgraph("apply", "--graph", apply_graph, "--dry-run", stdin=json.dumps({"ops": [op]}))
        self.assertEqual(dry.returncode, 0, dry.stderr)
        self.assertEqual(self.raw(apply_graph), before)
        r = self.rgraph("apply", "--graph", apply_graph, stdin=json.dumps({"ops": [op]}))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"position #2 수정함: `data-q` (2026-11-20, [{dated_hash('2026-11-20', new)}])", r.stdout)
        self.assertEqual(self.records(apply_graph)["data-q"], self.records()["data-q"])

        resp = self.mcp(("rgraph_apply", {"graph": mcp_graph, "ops": [{**op, "target": "#2"}]}))
        self.assertFalse(resp[10]["result"]["isError"], resp[10])
        self.assertEqual(self.records(mcp_graph)["data-q"], self.records()["data-q"])
        same = self.raw(apply_graph)
        r_same = self.rgraph("apply", "--graph", apply_graph, stdin=json.dumps({"ops": [op]}))
        self.assertEqual(r_same.returncode, 0, r_same.stderr)
        self.assertIn("position #2 변경 없음: `data-q`", r_same.stdout)
        self.assertEqual(self.raw(apply_graph), same)

        for bad, msg in [({**op, "target": 0}, "target"), ({**op, "target": "3"}, "유효 범위"),
                         ({**op, "hold": True}, "문장만 고칩니다"), ({**op, "target": "latest"}, "position이 2건"),
                         ({**op, "expect_hash": "ffff"}, "바뀌었습니다")]:
            before = self.raw(apply_graph)
            rb = self.rgraph("apply", "--graph", apply_graph, stdin=json.dumps({"ops": [bad]}))
            self.assertEqual(rb.returncode, 1, bad)
            self.assertIn(msg, rb.stderr, bad)
            self.assertEqual(self.raw(apply_graph), before)
        schema = self.ok("apply", "--schema").stdout
        self.assertIn("position_amend", schema)
        self.assertIn("remove_ref", schema)


# --- find --offset ----------------------------------------------------------------------------

class FindPagingTest(Base):
    def big_graph(self, n: int = 250) -> None:
        recs = [{"id": "root-q", "kind": "Question", "text": "Which stations are reliable?", "status": "open",
                 "at": "2026-11-01"}]
        for i in range(n):
            recs.append({"id": f"station-{i:03d}", "kind": "Work", "status": "done", "at": f"2026-11-{1 + i % 28:02d}",
                         "under": "root-q",
                         "text": f"Calibrate weather station {i:03d} against the reference thermometer and log drift "
                                 f"over the winter season for later comparison."})
        self.write_graph(*recs)

    def test_following_next_offset_returns_every_record_once(self):
        self.big_graph()
        seen, offset, pages = [], 0, 0
        while offset is not None:
            r = self.ok("find", "--kind", "work", "--json", "--limit", "60", "--offset", str(offset))
            d = json.loads(r.stdout)
            self.assertEqual(list(d)[:8], ["total", "offset", "limit", "shown", "omitted", "next_offset", "graph_hash", "results"])
            self.assertEqual(d["total"], 250)
            self.assertEqual(d["offset"], offset)
            self.assertEqual(d["limit"], 60)
            self.assertEqual(d["shown"], len(d["results"]))
            self.assertEqual(d["omitted"], max(0, 250 - (offset + d["shown"])))
            seen += [x["id"] for x in d["results"]]
            offset = d["next_offset"]
            pages += 1
        self.assertEqual(pages, 5)
        self.assertEqual(len(seen), 250)
        self.assertEqual(len(set(seen)), 250)

    def test_offset_zero_is_the_old_output_and_past_the_end_is_empty(self):
        self.big_graph(30)
        plain = json.loads(self.ok("find", "--json", "--limit", "10").stdout)
        zero = json.loads(self.ok("find", "--json", "--limit", "10", "--offset", "0").stdout)
        self.assertEqual(plain, zero)
        self.assertEqual(plain["omitted"], plain["total"] - plain["shown"])
        self.assertEqual(self.ok("find", "--limit", "10").stdout, self.ok("find", "--limit", "10", "--offset", "0").stdout)
        past = json.loads(self.ok("find", "--json", "--offset", "999").stdout)
        self.assertEqual((past["shown"], past["omitted"], past["next_offset"], past["results"]), (0, 0, None, []))
        text = self.ok("find", "--offset", "999").stdout
        self.assertIn("결과 끝을 넘어", text)
        self.assertIn("`--offset 0`", text)

    def test_text_footer_pages_without_gaps_under_the_budget(self):
        self.big_graph()
        seen, offset, pages = [], 0, 0
        while True:
            out = self.ok("find", "--kind", "work", "--limit", "200", "--offset", str(offset)).stdout
            self.assertLessEqual(size(out), 9000)
            ids = re.findall(r"^- \[Work done\] `([^`]+)`", out, re.M)
            self.assertTrue(ids, out[:300])
            if offset:
                self.assertIn(f"({offset + 1}번째부터, kind=work):", out.splitlines()[0])
            seen += ids
            pages += 1
            m = re.search(r"다음 페이지는 `--offset (\d+)`", out)
            if not m:
                break
            self.assertEqual(int(m.group(1)), offset + len(ids))
            offset = int(m.group(1))
        self.assertGreater(pages, 1)  # the byte budget, not the limit, ends each page
        self.assertEqual(sorted(seen), [f"station-{i:03d}" for i in range(250)])

    def test_bad_offset_limit_and_status_are_errors(self):
        for args in (("--offset", "-1"), ("--offset", "abc"), ("--offset", "1.5"), ("--limit", "201"), ("--limit", "0")):
            r = self.rgraph("find", *args)
            self.assertEqual(r.returncode, 1, (args, r.stdout, r.stderr))
        self.assertIn("--offset", self.rgraph("find", "--limit", "201").stderr)
        self.ok("find", "--limit", "200")
        bad = self.rgraph("find", "--kind", "work", "--status", "open")
        self.assertEqual(bad.returncode, 1)
        self.assertIn("planned|running|done|parked|dropped", bad.stderr)
        self.assertEqual(self.rgraph("find", "--status", "bogus").returncode, 1)
        self.assertEqual(json.loads(self.ok("find", "--status", "DONE", "--json").stdout)["total"], 1)
        self.ok("find", "--kind", "claim", "--status", "Supported")

    def test_graph_hash_is_the_file_fingerprint_and_moves_on_write(self):
        d = json.loads(self.ok("find", "--json").stdout)
        self.assertEqual(d["graph_hash"], hashlib.sha1(Path(self.graph).read_bytes()).hexdigest()[:12])
        self.ok("set", "fetch-more-stations", "--title", "North stations")
        d2 = json.loads(self.ok("find", "--json").stdout)
        self.assertNotEqual(d2["graph_hash"], d["graph_hash"])
        self.assertEqual(d2["graph_hash"], hashlib.sha1(Path(self.graph).read_bytes()).hexdigest()[:12])

    def test_mcp_find_offset_is_a_strict_integer(self):
        self.big_graph(30)
        base = {"graph": self.graph, "json": True, "limit": 10}
        resp = self.mcp(("rgraph_find", {**base, "offset": 10}), ("rgraph_find", {**base, "offset": None}),
                        ("rgraph_find", {**base, "offset": -1}), ("rgraph_find", {**base, "offset": 1.5}),
                        ("rgraph_find", {**base, "offset": "3"}))
        self.assertFalse(resp[10]["result"]["isError"], resp[10])
        page = json.loads(resp[10]["result"]["content"][0]["text"])
        self.assertEqual((page["offset"], page["shown"], page["next_offset"]), (10, 10, 20))
        for rid in (11, 12, 13, 14):
            self.assertTrue(resp[rid]["result"]["isError"], resp[rid])
            self.assertIn("offset", resp[rid]["result"]["content"][0]["text"])


# --- set --rm-ref -----------------------------------------------------------------------------

class RmRefTest(Base):
    def join_refs(self) -> None:
        recs = self.records()
        recs["compare-sources"]["ref"] = ["logs/compare.md", "runs/north.csv,runs/south.csv"]
        self.write_graph(*recs.values())

    def test_split_joined_ref_with_the_suggested_command(self):
        self.join_refs()
        out = self.ok("check").stdout
        hint = 'rgraph set compare-sources --rm-ref "runs/north.csv,runs/south.csv" --ref "runs/north.csv,runs/south.csv"'
        self.assertIn(f"`{hint}`로 나누세요", out)
        r = self.ok("set", "compare-sources", "--rm-ref", "runs/north.csv,runs/south.csv",
                    "--ref", "runs/north.csv,runs/south.csv")
        self.assertIn("ref에서 삭제함: `runs/north.csv,runs/south.csv`", r.stdout)
        self.assertEqual(self.records()["compare-sources"]["ref"], ["logs/compare.md", "runs/north.csv", "runs/south.csv"])
        self.assertNotIn("쉼표로 묶인", self.ok("check").stdout)

    def test_missing_values_fail_and_the_last_ref_drops_the_key(self):
        r = self.fails_without_writing("set", "compare-sources", "--rm-ref", "logs/missing.md")
        self.assertIn("현재 ref: `logs/compare.md`", r.stderr)
        # Exact match only: no comma split, no partial match.
        self.fails_without_writing("set", "compare-sources", "--rm-ref", "logs/compare.md,logs/missing.md")
        self.fails_without_writing("set", "compare-sources", "--rm-ref", "logs/compare")
        self.fails_without_writing("set", "compare-sources", "--rm-ref", "logs/compare.md", "--rm-ref", "nope")
        self.fails_without_writing("set", "compare-sources", "--rm-ref", "")
        self.ok("set", "compare-sources", "--rm-ref", "logs/compare.md")
        self.assertNotIn("ref", self.records()["compare-sources"])

    def test_more_than_eight_refs_are_listed_with_a_count(self):
        self.ok("set", "compare-sources", *[x for i in range(10) for x in ("--ref", f"logs/day{i}.md")])
        r = self.fails_without_writing("set", "compare-sources", "--rm-ref", "logs/none.md")
        self.assertIn("외 3건", r.stderr)

    def test_apply_remove_ref_is_a_nonempty_array(self):
        self.join_refs()
        op = {"op": "set", "id": "compare-sources"}
        for bad in ("logs/compare.md", [], [""], [1]):
            before = self.raw()
            r = self.rgraph("apply", stdin=json.dumps({"ops": [{**op, "remove_ref": bad}]}))
            self.assertEqual(r.returncode, 1, (bad, r.stdout))
            self.assertEqual(self.raw(), before)
        r = self.rgraph("apply", stdin=json.dumps({"ops": [{**op, "remove_ref": ["runs/north.csv,runs/south.csv"],
                                                            "ref": ["runs/north.csv", "runs/south.csv"]}]}))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.records()["compare-sources"]["ref"], ["logs/compare.md", "runs/north.csv", "runs/south.csv"])

    def test_add_rejects_rm_ref_and_help_explains_set(self):
        r = self.fails_without_writing("add", "claim", "x-claim", "--text", "X.", "--rm-ref", "a.md", code=2)
        self.assertIn("--rm-ref", r.stderr)
        help_text = self.ok("set", "--help").stdout
        self.assertIn("`set`은 상태를 자동으로 바꾸지 않음", help_text)
        self.assertIn("--rm-ref", help_text)


# --- shows paths -----------------------------------------------------------------------------

class ShowsPathTest(Base):
    def setUp(self) -> None:
        super().setUp()
        for f in ("research/figs/err.png", "runs/root.png", "both/c.png", "research/both/c.png"):
            p = self.project / f
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(b"png")
        (self.tmp / "escape.png").write_bytes(b"png")

    def shows(self, wid: str = "fetch-more-stations") -> list[str]:
        return [s["path"] for o in self.records()[wid].get("outcomes", []) for s in o.get("shows", [])]

    def test_graph_folder_paths_move_to_the_root_and_others_stay(self):
        absolute = str(self.project / "research" / "figs" / "err.png")
        r = self.ok("outcome", "fetch-more-stations", "North archive checked.",
                    "--shows", "context|figs/err.png|Error map.", "--shows", "context|runs/root.png|Root fig.",
                    "--shows", "context|figs/missing.png|Missing.", "--shows", f"context|{absolute}|Absolute.",
                    "--shows", "context|both/c.png|Both.", "--shows", "context|../../escape.png|Escape.")
        self.assertIn("참고: shows 경로를 프로젝트 루트 기준으로 정규화: `figs/err.png` → `research/figs/err.png`", r.stdout)
        self.assertEqual(r.stdout.count("참고: shows 경로"), 1)
        self.assertEqual(self.shows(), ["research/figs/err.png", "runs/root.png", "figs/missing.png", absolute,
                                        "both/c.png", "../../escape.png"])
        self.assertNotIn("shows", self.ok("check", "--all").stdout)

    def test_amend_and_apply_paths_normalize_too(self):
        self.ok("outcome", "fetch-more-stations", "North archive checked.")
        r = self.ok("outcome", "fetch-more-stations", "--amend", "o1", "North archive checked twice.",
                    "--shows", "context|figs/err.png|Error map.")
        self.assertIn("`figs/err.png` → `research/figs/err.png`", r.stdout)
        # The legacy spelling of a file already listed lands once.
        self.ok("outcome", "fetch-more-stations", "--amend", "o1", "North archive checked twice.",
                "--shows", "context|../research/figs/err.png|Error map.")
        self.assertEqual(self.shows(), ["research/figs/err.png"])

        ops = {"ops": [
            {"op": "outcome", "work": "try-gbm", "text": "Baseline trained.",
             "shows": [{"dir": "context", "path": "figs/err.png", "caption": "Error map."}]},
            {"op": "outcome_amend", "work": "compare-sources", "target": 1,
             "text": "Stations missed by 1.1 °C and the satellite by 3.1 °C; winter error doubled.",
             "shows": ["supports|./figs/err.png|Error again."]},
        ]}
        ra = self.rgraph("apply", stdin=json.dumps(ops))
        self.assertEqual(ra.returncode, 0, ra.stderr)
        self.assertIn("`figs/err.png` → `research/figs/err.png`", ra.stdout)
        self.assertEqual(self.shows("try-gbm"), ["research/figs/err.png"])
        self.assertEqual(self.shows("compare-sources"), ["figs/error.png", "research/figs/err.png"])


# --- hints and Claim advisories ----------------------------------------------------------------

class HintsTest(Base):
    def test_wrong_spellings_name_the_right_command(self):
        for cmd, want in (("question", "rgraph add question"), ("claim", "rgraph add claim"),
                          ("work", "rgraph add work"), ("decision", "rgraph add decision"),
                          ("decide", "rgraph add decision")):
            r = self.rgraph(cmd, "x")
            self.assertNotEqual(r.returncode, 0)
            self.assertIn(want, r.stderr, cmd)
        for args, want in ((("find", "--type", "work"), "--kind"), (("find", "--record-type", "work"), "--kind"),
                           (("find", "--page", "2"), "--offset"), (("find", "--skip", "20"), "--offset"),
                           (("find", "--status", "planned", "--full"), "--json"),
                           (("add", "work", "extra-pos", "위치 인자 제목", "--under", "data-q", "--text", "본문."), "--title"),
                           (("add", "work", "flag-q", "--q", "data-q", "--text", "본문."), "--under"),
                           (("add", "work", "flag-hyp", "--under", "data-q", "--hypothesis", "가설."), "--text"),
                           (("add", "work", "flag-refs", "--under", "data-q", "--text", "본문.", "--refs", "a.md"), "--ref"),
                           (("set", "compare-sources", "--remove-ref", "a"), "--rm-ref"),
                           (("set", "compare-sources", "--replace-ref", "a"), "--rm-ref"),
                           (("set", "compare-sources", "--clear-ref"), "--rm-ref")):
            r = self.fails_without_writing(*args, code=2)
            self.assertIn(want, r.stderr, args)

    def test_evidence_never_promotes_a_claim_and_check_names_the_command(self):
        self.ok("add", "claim", "north-helps", "--text", "Northern stations cut the error.", "--under", "data-q")
        r = self.ok("set", "north-helps", "--supported-by", "compare-sources#1")
        self.assertIn("수정함: Claim `north-helps` [open]", r.stdout)
        self.ok("outcome", "fetch-more-stations", "North archive agrees.", "--supports", "north-helps")
        self.assertEqual(self.records()["north-helps"]["status"], "open")
        out = self.ok("check").stdout
        self.assertIn("open인데 supports 근거 있음 — 확정 시 `rgraph set north-helps --status supported`", out)

        recs = self.records()
        for i in range(5):
            cid = f"gust-claim-{i}"
            recs[cid] = {"id": cid, "kind": "Claim", "text": f"Gust claim {i}.", "status": "open", "at": "2026-11-21",
                         "under": "data-q"}
            recs["compare-sources"]["outcomes"][0]["bears"].append({"dir": "weakens", "claim": cid})
        self.write_graph(*recs.values())
        folded = self.ok("check").stdout
        self.assertRegex(folded, r"open Claim에 bears 근거 있음 \(상태 갱신 검토\) 6건: .* \(--all로 전체 보기\) — "
                                 r"`rgraph set <id> --status <supported\|weakened\|refuted>`")
        expanded = self.ok("check", "--all").stdout
        self.assertIn("open인데 weakens 근거 있음 — 하향 시 `rgraph set gust-claim-0 --status weakened` (또는 `refuted`)", expanded)
