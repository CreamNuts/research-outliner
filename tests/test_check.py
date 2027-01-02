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
        self.assertIn("중복 추가하지 말고 `rgraph position data-q --amend 3 \"…\"`로 다듬으세요", rp.stdout)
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

    def test_unicode_separators_malformed_nested_cycles_and_direct_stale_not_folded(self):
        # 1. Raw Unicode line separators (U+2028, U+2029, U+0085) inside valid JSONL pass check and round-trip
        p_uni = Path(self.tmp) / "unicode.jsonl"
        p_uni.write_text(
            '{"schema":"research-graph/v3","project":"uni"}\n'
            '{"id":"q1","kind":"Question","text":"Line\u2028sep\u2029next\u0085ok","status":"open","at":"2026-01-01"}\n',
            encoding="utf-8",
        )
        r_uni = run("--graph", p_uni, "check")
        self.assertEqual(r_uni.returncode, 0, r_uni.stdout)
        r_add = run("--graph", p_uni, "add", "claim", "c1", "--text", "Round-trip ok.", "--under", "q1")
        self.assertEqual(r_add.returncode, 0, r_add.stderr)
        self.assertEqual(run("--graph", p_uni, "check").returncode, 0)

        # 2. Malformed nested fields (`outcomes: ["lost"]`) fail check and block unrelated writes
        p_bad = Path(self.tmp) / "malformed_nested.jsonl"
        p_bad.write_text(
            '{"schema":"research-graph/v3","project":"bad"}\n'
            '{"id":"q1","kind":"Question","text":"Root?","status":"open","at":"2026-01-01"}\n'
            '{"id":"w1","kind":"Work","text":"Planned.","status":"planned","at":"2026-01-01","under":"q1","outcomes":["lost"]}\n',
            encoding="utf-8",
        )
        r_bad = run("--graph", p_bad, "check")
        self.assertEqual(r_bad.returncode, 1, r_bad.stdout)
        self.assertIn("outcomes[0]", r_bad.stdout)
        r_mut = run("--graph", p_bad, "add", "claim", "c1", "--text", "Blocked.", "--under", "q1")
        self.assertEqual(r_mut.returncode, 1)
        self.assertIn("손상되어 쓰기를 중단", r_mut.stderr)

        # 3. Multi-hop Question `under` cycle fails check, blocks `set`, and flags outline
        p_cyc = Path(self.tmp) / "cycle.jsonl"
        p_cyc.write_text(
            '{"schema":"research-graph/v3","project":"cyc"}\n'
            '{"id":"qa","kind":"Question","text":"A?","status":"open","at":"2026-01-01","under":"qb"}\n'
            '{"id":"qb","kind":"Question","text":"B?","status":"open","at":"2026-01-01","under":"qa"}\n',
            encoding="utf-8",
        )
        r_cyc = run("--graph", p_cyc, "check")
        self.assertEqual(r_cyc.returncode, 1, r_cyc.stdout)
        self.assertIn("순환", r_cyc.stdout)
        r_ol = run("--graph", p_cyc, "outline")
        self.assertEqual(r_ol.returncode, 1)
        self.assertIn("질문 순환", r_ol.stderr)
        r_br = run("--graph", p_cyc, "brief")
        self.assertEqual(r_br.returncode, 1)
        self.assertIn("질문 순환", r_br.stdout)

        # `set` refuses creating a 2-hop cycle on a valid tree
        r_set_cyc = self.rgraph("set", "root-q", "--under", "data-q")
        self.assertEqual(r_set_cyc.returncode, 1)
        self.assertIn("순환", r_set_cyc.stderr)

        # 4. Direct-outcome stale parent (day 2) is NOT folded onto child stale (day 3)
        p_dir = Path(self.tmp) / "direct_stale.jsonl"
        rows = [
            {"schema": "research-graph/v3", "project": "direct-stale"},
            {"id": "parent-q", "kind": "Question", "title": "부모", "text": "P?", "status": "open", "at": "2026-01-01",
             "positions": [{"at": "2026-01-01", "text": "P1."}]},
            {"id": "child-q", "kind": "Question", "title": "자식", "text": "C?", "status": "open", "at": "2026-01-01",
             "under": "parent-q", "positions": [{"at": "2026-01-01", "text": "C1."}]},
            {"id": "wp", "kind": "Work", "text": "Direct work.", "status": "done", "at": "2026-01-02", "under": "parent-q",
             "outcomes": [{"at": "2026-01-02", "text": "Day 2."}]},
            {"id": "wc", "kind": "Work", "text": "Child work.", "status": "done", "at": "2026-01-03", "under": "child-q",
             "outcomes": [{"at": "2026-01-03", "text": "Day 3."}]},
        ]
        p_dir.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in rows) + "\n", encoding="utf-8")
        r_dir = run("--graph", p_dir, "check")
        self.assertEqual(r_dir.returncode, 0)
        self.assertIn("`parent-q` 하위 최신 결과(2026-01-02)가 현재 입장(2026-01-01)", r_dir.stdout)
        self.assertIn("`child-q` 하위 최신 결과(2026-01-03)가 현재 입장(2026-01-01)", r_dir.stdout)
        self.assertNotIn("같은 결과로 낡음", r_dir.stdout)


SID = "abababab-0000-4000-8000-000000000001"
CONTRARY = "`stations-beat-satellite` supported인데 새 반박 근거가 붙음"


class ContraryEvidenceTest(ProjectCase):
    def write(self, *args, stdin=""):
        r = self.rgraph(*args, stdin=stdin)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def weaken(self, text="A later season favoured the satellite."):
        return self.write("outcome", "fetch-more-stations", text, "--weakens", "stations-beat-satellite")

    def test_every_new_contrary_link_is_reported_by_the_write_that_adds_it(self):
        out = self.weaken()
        self.assertEqual(out.count(CONTRARY), 1)
        self.assertIn("지지 1 · 약화 1", out)
        self.assertIn("지지 1 · 약화 2", self.weaken("Another season agreed with the satellite."))

        self.write("outcome", "fetch-more-stations", "Coastal check.")
        self.assertIn(CONTRARY, self.write("outcome", "fetch-more-stations", "--amend", "o3",
                                           "--weakens", "stations-beat-satellite"))
        self.write("outcome", "fetch-more-stations", "Inland check.")
        self.assertIn(CONTRARY, self.write("set", "stations-beat-satellite", "--weakened-by", "fetch-more-stations#o4"))

    def test_writes_that_add_no_contrary_link_stay_quiet(self):
        self.weaken()
        for args in (("outcome", "fetch-more-stations", "Stations won again.", "--supports", "stations-beat-satellite"),
                     ("outcome", "fetch-more-stations", "--amend", "o1", "--weakens", "stations-beat-satellite"),
                     ("outcome", "fetch-more-stations", "--amend", "o1", "Reworded contrary result."),
                     ("set", "stations-beat-satellite", "--title", "Stations win")):
            self.assertNotIn("새 반박 근거", self.write(*args), args)
        self.assertNotIn("새 반박 근거", self.write("check", "--all"))

    def test_a_judged_claim_is_not_reported(self):
        command = re.search(r"`rgraph (set stations-beat-satellite --status \w+)`", self.weaken()).group(1)
        self.write(*command.split())
        self.assertNotIn("새 반박 근거", self.weaken("A third season agreed."))
        self.assertNotIn("새 반박 근거", self.write("set", "stations-beat-satellite", "--status", "supported",
                                               "--weakened-by", "compare-sources"))

    def test_apply_reports_the_state_after_the_whole_batch(self):
        outcome = {"op": "outcome", "work": "fetch-more-stations", "text": "The satellite won.",
                   "weakens": ["stations-beat-satellite"]}
        judge = {"op": "set", "id": "stations-beat-satellite", "status": "weakened"}
        self.assertNotIn("새 반박 근거", self.write("apply", "--dry-run", stdin=json.dumps({"ops": [outcome, judge]})))
        self.assertEqual(self.write("apply", stdin=json.dumps({"ops": [outcome]})).count(CONTRARY), 1)
        link = {"op": "set", "id": "stations-beat-satellite", "weakened_by": ["compare-sources"]}
        self.assertIn(CONTRARY, self.write("apply", stdin=json.dumps({"ops": [link]})))


class CheckThisTurnTest(ProjectCase):
    EARLIER, CURRENT = "이전 기록의 권고:", "이번 요청에서 쓴 기록의 권고:"

    def setUp(self):
        super().setUp()
        for i in range(6):
            self.rgraph("add", "claim", f"old-claim-{i}", "--title", f"Old {i}", "--text", "Old.", "--under", "data-q",
                        "--status", "supported")

    def check(self, *args, **who):
        r = self.rgraph("check", *args, **(who or {"session": SID}))
        self.assertEqual(r.returncode, 0, r.stdout)
        return r.stdout

    def test_advisories_on_this_turns_writes_come_last_and_unfolded(self):
        k = self.turn_on(SID, "data-q")
        self.rgraph("add", "claim", "new-claim", "--title", "New", "--text", "New.", "--under", "data-q",
                    "--status", "supported", session=SID)
        out = self.check()
        earlier, current = out.split(self.CURRENT)
        self.assertIn(self.EARLIER, earlier)
        self.assertIn("supported인데 supports bears가 없음 6건", earlier)
        self.assertNotIn("new-claim", earlier)
        self.assertIn("`new-claim` supported인데 supports bears가 없음", current)
        self.assertNotIn("old-claim", current)
        self.assertEqual(out.splitlines()[-1], "위반 없음")

        self.log_append(k, "seen", input="x")
        self.assertEqual(self.check(), self.check(session=None))

    def test_an_outcome_brings_its_claim_and_questions_along(self):
        self.turn_on(SID, "data-q")
        self.rgraph("add", "claim", "open-claim", "--title", "Open", "--text", "Open.", "--under", "data-q")
        self.rgraph("outcome", "fetch-more-stations", "Forty stations.", "--supports", "open-claim", session=SID)
        current = self.check().split(self.CURRENT)[1]
        self.assertIn("`open-claim` open인데 supports 근거 있음", current)
        self.assertIn("`data-q`", current)

    def test_a_clean_write_says_so(self):
        self.turn_on(SID, "model-q")
        self.rgraph("set", "try-gbm", "--title", "Baseline", session=SID)
        out = self.check()
        self.assertIn(self.EARLIER, out)
        self.assertIn("이번 요청에서 쓴 기록: 권고 없음\n위반 없음", out)


if __name__ == "__main__":
    unittest.main()
