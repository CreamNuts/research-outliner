import json
import re
import unittest
from pathlib import Path

from util import FIXTURES, ProjectCase, run

LINE = re.compile(r"^(\d+): `([^`]+)` (\S+)")


def check(path, *args: str):
    """(exit code, last line, (line, id, first word) per violation)."""
    r = run("--graph", path, "check", *args)
    found = [m.groups() for m in map(LINE.match, r.stdout.splitlines()) if m]
    return r.returncode, r.stdout.strip().splitlines()[-1], found


class CheckTest(ProjectCase):
    def test_clean_graph_has_no_violations(self):
        code, last, found = check(FIXTURES / "v3.jsonl")
        self.assertEqual((code, last, found), (0, "위반 없음", []))

    def test_each_rule_names_its_record(self):
        code, _, raw = check(FIXTURES / "broken.jsonl")
        self.assertEqual(code, 1)
        found = {(rid, word) for _, rid, word in raw}
        expected = {
            "old-kind": "알",
            "bad-status": "Claim의",
            "no-at": "at",
            "no-under": "under",
            "under-claim": "under",
            "dangling": "replaces의",
            "replaces-non-claim": "replaces의",
            "bad-outcome": "outcome의",
            "bears-work": "bears의",
            "done-no-outcome": "done인데",
            "made-no-why": "made인데",
            "dangling-on": "on의",
            "dangling-uses": "uses의",
            "dup": "같은",
        }
        for rid, word in expected.items():
            self.assertIn((rid, word), found, rid)

    def test_ids_limits_the_check(self):
        code, _, found = check(FIXTURES / "broken.jsonl", "--ids", "no-at,dangling")
        self.assertEqual(code, 1)
        self.assertEqual({rid for _, rid, _ in found}, {"no-at", "dangling"})

    def test_root_question_needs_no_under(self):
        self.assertEqual(check(FIXTURES / "v3.jsonl", "--ids", "root-q"), (0, "위반 없음", []))

    def test_advisory_warnings_cover_all_quality_rules(self):
        # Build a graph that is valid (exit 0) but triggers every advisory warning
        p = Path(self.tmp) / "warn.jsonl"
        long_text = "a" * 165
        long_title = "가" * 45
        ok_title = "가" * 35
        lines = [
            {"schema": "research-graph/v3", "project": "warn"},
            {"id": "root-q", "kind": "Question", "title": long_title, "text": "Root question?", "status": "open", "at": "2026-01-01"},
            {"id": "child-q", "kind": "Question", "title": ok_title, "text": long_text, "status": "open", "at": "2026-01-01",
             "under": "root-q", "positions": [{"at": "2026-01-02", "text": "Old position."}]},
            {"id": "unsupported-claim", "kind": "Claim", "text": "Marked supported without bears.", "status": "supported",
             "at": "2026-01-02", "under": "child-q"},
            {"id": "stale-work", "kind": "Work", "text": "Running since 2020.", "status": "running",
             "at": "2020-01-01", "under": "child-q"},
            {"id": "noisy-work", "kind": "Work", "text": "Too many outcomes.", "status": "done",
             "at": "2026-01-05", "under": "child-q",
             "outcomes": [{"at": f"2026-01-{10 + i:02d}", "text": f"Outcome {i}."} for i in range(6)]},
        ]
        p.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in lines) + "\n")
        r = run("--graph", p, "check")
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertIn("권고: 2: `root-q` title이 45자입니다 (40자 이하 권장)", r.stdout)
        self.assertNotIn("`child-q` title이", r.stdout)  # 35 chars is within the 40-char allowance
        self.assertIn("권고: 2: `root-q` 하위 작업이 있는 open 질문인데 position 없음", r.stdout)
        self.assertIn("권고: 3: `child-q` text가 165자입니다 (160자 이하 권장)", r.stdout)
        self.assertIn("권고: 3: `child-q` 하위 최신 결과(2026-01-15)가 현재 입장(2026-01-02)보다 새로워 position 갱신 필요", r.stdout)
        self.assertIn("권고: 4: `unsupported-claim` supported인데 supports bears가 없음", r.stdout)
        self.assertIn("권고: 5: `stale-work`", r.stdout)
        self.assertIn("이상 running 상태입니다", r.stdout)
        self.assertIn("권고: 6: `noisy-work` outcome이 6개입니다", r.stdout)

    def test_long_position_and_outcome_warn_once_at_write_and_latest_in_check(self):
        long_msg = "가" * 170
        # 1. Writing a long position warns immediately with anti-duplicate guidance, exit 0
        rp = self.rgraph("position", "data-q", long_msg)
        self.assertEqual(rp.returncode, 0, rp.stderr)
        self.assertIn("권고: `data-q` position이 170자입니다", rp.stdout)
        self.assertIn("중복 추가 대신", rp.stdout)
        # 2. Writing a long outcome warns immediately with anti-duplicate guidance, exit 0
        ro = self.rgraph("outcome", "fetch-more-stations", long_msg)
        self.assertEqual(ro.returncode, 0, ro.stderr)
        self.assertIn("권고: `fetch-more-stations` outcome이 170자입니다", ro.stdout)
        self.assertIn("중복 추가하지 말고", ro.stdout)
        # 3. Updating an unrelated field (`set --title`) does NOT repeat old position/outcome length warnings
        rs = self.rgraph("set", "fetch-more-stations", "--title", "북부 관측소 수집")
        self.assertEqual(rs.returncode, 0, rs.stderr)
        self.assertNotIn("outcome이 170자", rs.stdout)
        # 4. Full check flags latest position & latest outcome once each, and clears once a concise newer one is added
        chk = self.rgraph("check").stdout
        self.assertIn("최신 position이 170자입니다", chk)
        self.assertIn("최근 outcome이 170자입니다", chk)
        self.rgraph("position", "data-q", "짧은 최신 결론.")
        self.rgraph("outcome", "fetch-more-stations", "짧은 최신 결과.")
        chk2 = self.rgraph("check").stdout
        self.assertNotIn("최신 position이 170자입니다", chk2)
        self.assertNotIn("최근 outcome이 170자입니다", chk2)

    def test_check_folds_ancestor_stale_chains_and_groups_repetitive_warnings_unless_all(self):
        p = Path(self.tmp) / "noisy.jsonl"
        lines = [
            {"schema": "research-graph/v3", "project": "noisy"},
            {"id": "root-q", "kind": "Question", "title": "루트", "text": "루트?", "status": "open", "at": "2026-01-01",
             "positions": [{"at": "2026-01-02", "text": "옛 루트 입장."}]},
            {"id": "mid-q", "kind": "Question", "title": "중간", "text": "중간?", "status": "open", "at": "2026-01-01",
             "under": "root-q", "positions": [{"at": "2026-01-03", "text": "옛 중간 입장."}]},
            {"id": "leaf-q", "kind": "Question", "title": "말단", "text": "말단?", "status": "open", "at": "2026-01-01",
             "under": "mid-q", "positions": [{"at": "2026-01-04", "text": "옛 말단 입장."}]},
            {"id": "leaf-w", "kind": "Work", "title": "최신 실험", "text": "실험.", "status": "done", "at": "2026-01-10",
             "under": "leaf-q", "outcomes": [{"at": "2026-01-20", "text": "새 결과 1.0."}]},
            {"id": "old-run", "kind": "Work", "title": "방치 작업", "text": "방치.", "status": "running", "at": "2020-01-01",
             "under": "leaf-q"},
        ]
        # Add 7 unsupported claims (>= 5 triggers category grouping)
        for i in range(7):
            lines.append({
                "id": f"cl-{i}", "kind": "Claim", "title": f"주장 {i}", "text": f"주장 {i}.",
                "status": "supported", "at": "2026-01-05", "under": "leaf-q",
            })
        p.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in lines) + "\n")

        compact = run("--graph", p, "check")
        self.assertEqual(compact.returncode, 0, compact.stdout)
        # Ancestor stale chain folded onto deepest open question `leaf-q`
        self.assertIn("`leaf-q` 하위 최신 결과(2026-01-20)가 현재 입장(2026-01-04)보다 새로워 position 갱신 필요", compact.stdout)
        self.assertIn("상위 2개도 같은 결과로 낡음", compact.stdout)
        self.assertNotIn("권고: 2: `root-q` 하위 최신 결과", compact.stdout)
        self.assertNotIn("권고: 3: `mid-q` 하위 최신 결과", compact.stdout)
        # 7 unsupported claims grouped into 1 summary line
        self.assertIn("supported인데 supports bears가 없음 7건:", compact.stdout)
        self.assertIn("--all로 전체 보기", compact.stdout)
        # Stale running work is NEVER grouped/hidden
        self.assertIn("`old-run`", compact.stdout)
        self.assertIn("이상 running 상태입니다", compact.stdout)

        # --all expands every ancestor stale warning and all 7 claims individually
        expanded = run("--graph", p, "check", "--all")
        self.assertEqual(expanded.returncode, 0, expanded.stdout)
        self.assertIn("권고: 2: `root-q` 하위 최신 결과(2026-01-20)", expanded.stdout)
        self.assertIn("권고: 3: `mid-q` 하위 최신 결과(2026-01-20)", expanded.stdout)
        for i in range(7):
            self.assertIn(f"`cl-{i}` supported인데 supports bears가 없음", expanded.stdout)

    def test_ancestor_stale_grace_and_comma_joined_ref_warning(self):
        p = Path(self.tmp) / "grace_and_ref.jsonl"
        lines = [
            {"schema": "research-graph/v3", "project": "grace"},
            # Ancestor `root-q` is 8 days behind (>= 7 -> stale), `mid-q` is 1 day behind (< 7 -> NOT stale)
            {"id": "root-q", "kind": "Question", "title": "루트", "text": "루트?", "status": "open", "at": "2026-01-01",
             "positions": [{"at": "2026-01-12", "text": "오래된 루트 입장."}]},
            {"id": "mid-q", "kind": "Question", "title": "중간", "text": "중간?", "status": "open", "at": "2026-01-01",
             "under": "root-q", "positions": [{"at": "2026-01-19", "text": "어제 중간 입장."}]},
            {"id": "leaf-q", "kind": "Question", "title": "말단", "text": "말단?", "status": "open", "at": "2026-01-01",
             "under": "mid-q", "positions": [{"at": "2026-01-20", "text": "오늘 말단 입장."}]},
            {"id": "leaf-w", "kind": "Work", "title": "오늘 실험", "text": "실험.", "status": "done", "at": "2026-01-20",
             "under": "leaf-q", "ref": ["runs/a/audit.json,runs/a/sync.json"],
             "outcomes": [{"at": "2026-01-20", "text": "새 결과 1.0."}]},
        ]
        p.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in lines) + "\n")

        chk = run("--graph", p, "check", "--all")
        self.assertEqual(chk.returncode, 0, chk.stdout)
        self.assertIn("`root-q` 하위 최신 결과(2026-01-20)", chk.stdout)
        self.assertNotIn("`mid-q` 하위 최신 결과", chk.stdout)
        self.assertNotIn("`leaf-q` 하위 최신 결과", chk.stdout)
        self.assertIn("`leaf-w` ref에 쉼표로 묶인 경로가 있음", chk.stdout)

        ol = run("--graph", p, "outline").stdout
        self.assertIn("루트 (`root-q`) [open] 2026-01-12 입장 [낡음]", ol)
        self.assertNotIn("중간 (`mid-q`) [open] 2026-01-19 입장 [낡음]", ol)

    def test_open_claim_with_bears_advisory_warning_and_grouping(self):
        p = Path(self.tmp) / "open_bears.jsonl"
        lines = [
            {"schema": "research-graph/v3", "project": "open-bears"},
            {"id": "root-q", "kind": "Question", "title": "루트", "text": "루트?", "status": "open", "at": "2026-01-01",
             "positions": [{"at": "2026-01-10", "text": "최신 입장."}]},
            {"id": "w1", "kind": "Work", "title": "실험 1", "text": "실험.", "status": "done", "at": "2026-01-10",
             "under": "root-q", "outcomes": [{
                 "at": "2026-01-10", "text": "결과.",
                 "bears": [{"dir": "supports", "claim": f"oc-{i}"} for i in range(6)],
             }]},
        ]
        for i in range(6):
            lines.append({
                "id": f"oc-{i}", "kind": "Claim", "title": f"열린 주장 {i}", "text": f"주장 {i}.",
                "status": "open", "at": "2026-01-10", "under": "root-q",
            })
        p.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in lines) + "\n")

        compact = run("--graph", p, "check")
        self.assertEqual(compact.returncode, 0, compact.stdout)
        self.assertIn("open Claim에 bears 근거 있음 (상태 갱신 검토) 6건:", compact.stdout)
        expanded = run("--graph", p, "check", "--all")
        self.assertEqual(expanded.returncode, 0, expanded.stdout)
        for i in range(6):
            self.assertIn(f"`oc-{i}` open인데 supports 근거 있음", expanded.stdout)

        scoped = run("--graph", p, "check", "--ids", "oc-0", "--all")
        self.assertEqual(scoped.returncode, 0, scoped.stdout)
        self.assertIn("`oc-0` open인데 supports 근거 있음", scoped.stdout)
        self.assertNotIn("`oc-1`", scoped.stdout)


if __name__ == "__main__":
    unittest.main()
