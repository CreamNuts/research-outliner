"""`rgraph where [--json]`: deterministic session compass (focus, siblings, browsed, overlap, wrap)."""

import json
import unittest

from util import ProjectCase, key, short

A = "aaaaaaaa-0000-4000-8000-000000000001"
B = "bbbbbbbb-0000-4000-8000-000000000002"


class WhereTest(ProjectCase):
    def test_where_json_separates_focus_from_browsed_and_detects_overlap_and_wrap(self):
        ka = self.turn_on(A, "data-q")
        kb = self.turn_on(B, "data-q")
        # A reads model-q (should stay in `browsed`, NOT pollute `focus`), and writes a running work under data-q
        self.rgraph("scope", "model-q", session=A)
        self.rgraph("add", "work", "winter-check", "--text", "겨울철 누락 구간을 점검한다.",
                    "--under", "data-q", "--status", "running", "--need", "누락 구간 확인", session=A)

        r = self.rgraph("where", "--json", session=A)
        self.assertEqual(r.returncode, 0, r.stderr)
        data = json.loads(r.stdout)

        self.assertEqual(data["session"]["mode"], "on")
        self.assertEqual(data["session"]["question"], "data-q")
        self.assertEqual([f["question"] for f in data["focus"]], ["data-q"])
        self.assertEqual([q["id"] for q in data["focus"][0]["path"]], ["root-q", "data-q"])
        self.assertEqual([q["id"] for q in data["focus"][0]["siblings"]], ["model-q"])
        self.assertEqual([b["id"] for b in data["browsed"]], ["model-q"])
        self.assertEqual([w["id"] for w in data["session_writes"]], ["winter-check"])
        self.assertIn("winter-check", data["session_written_ids"])
        self.assertEqual(len(data["other_sessions"]), 1)
        self.assertEqual((data["other_sessions"][0]["short"], data["other_sessions"][0]["overlap"]), (short(kb), True))
        self.assertTrue(any("winter-check" in w for w in data["wrap"]), data["wrap"])

        # Text view also renders cleanly
        txt = self.rgraph("where", session=A).stdout
        self.assertIn("`root-q` › `data-q`", txt)
        self.assertIn("형제 갈래: `model-q` [parked]", txt)
        self.assertIn("훑어본 곳(read): `model-q`", txt)
        self.assertIn("마무리 확인(wrap):", txt)

    def test_where_works_when_research_mode_is_off(self):
        # Set titles on key records to verify title propagation in where --json and text output
        self.rgraph("set", "data-q", "--title", "관측 소스 선정")
        self.rgraph("set", "compare-sources", "--title", "Gate 1: 소스 비교")
        self.rgraph("set", "stations-beat-satellite", "--title", "관측소 우위")

        r = self.rgraph("where", "--json")
        self.assertEqual(r.returncode, 0, r.stderr)
        data = json.loads(r.stdout)
        self.assertIsNone(data["session"])
        self.assertEqual(data["focus"], [])
        self.assertEqual([q["id"] for q in data["roots"]], ["root-q"])
        self.assertEqual(data["roots"][0]["children"][0]["title"], "관측 소스 선정")
        # no focus: milestones come from open branches only (try-gbm sits under the parked model-q)
        self.assertEqual(data["milestones_scope"], "project")
        self.assertEqual(
            [(m["id"], m["status"]) for m in data["milestones"]],
            [("compare-sources", "done"), ("fetch-more-stations", "running")],
        )
        first = data["milestones"][0]
        self.assertEqual((first["title"], first["under_title"]), ("Gate 1: 소스 비교", "관측 소스 선정"))
        self.assertNotIn("outcomes", first)  # stepper nodes stay lean; outcomes live in focus[] only
        self.assertTrue(first["summary"])
        # key_claims: live, non-replaced claims in open branches, with support counts
        self.assertEqual(
            [(c["id"], c["title"], c["supports"], c["weakens"]) for c in data["key_claims"]],
            [("stations-beat-satellite", "관측소 우위", 1, 0)],
        )
        self.assertNotIn("project_running", data)
        self.assertEqual([d["id"] for d in data["project_pending"]], ["buy-satellite-license"])

        txt = self.rgraph("where").stdout
        self.assertIn("연구 모드 꺼짐", txt)
        self.assertIn("루트 `root-q`", txt)
        self.assertIn("관측 소스 선정 (`data-q`) [open]", txt)


    def test_milestones_follow_the_focus_and_stay_small_on_a_big_graph(self):
        lines = [json.loads(x) for x in self.graph_path().read_text().splitlines()]
        head, recs = lines[0], lines[1:]
        # 12 open branches with 6 works each, plus a closed branch full of running work
        for b in range(12):
            q = f"branch-{b}-q"
            recs.append({"id": q, "kind": "Question", "text": f"Branch {b} question?", "status": "open",
                         "at": "2026-11-02", "under": "root-q"})
            for w in range(6):
                status = ("done", "running", "planned")[w % 3]
                rec = {"id": f"b{b}-w{w}", "kind": "Work", "text": f"Work {w} of branch {b}.", "status": status,
                       "at": f"2026-11-{10 + w:02d}", "under": q, "need": "x" * 80}
                if status == "done":
                    rec["outcomes"] = [{"at": f"2026-11-{11 + w:02d}", "text": f"Result {i} of {w}: 1.{i} degrees."}
                                       for i in range(5)]
                recs.append(rec)
        recs.append({"id": "closed-q", "kind": "Question", "text": "A dropped line?", "status": "dropped",
                     "at": "2026-11-02", "under": "root-q"})
        recs += [{"id": f"closed-w{i}", "kind": "Work", "text": "Stale run.", "status": "running", "at": "2026-11-29",
                  "under": "closed-q"} for i in range(10)]
        self.graph_path().write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in [head, *recs]) + "\n")

        off = json.loads(self.rgraph("where", "--json").stdout)
        self.assertEqual(off["milestones_scope"], "project")
        self.assertFalse([m for m in off["milestones"] if m["under"] == "closed-q"])
        self.assertLessEqual(len(off["milestones"]), 12)

        self.turn_on(A, "branch-3-q")
        on = self.rgraph("where", "--json", session=A)
        data = json.loads(on.stdout)
        self.assertEqual(data["milestones_scope"], "focus")
        self.assertEqual({m["under"] for m in data["milestones"]}, {"branch-3-q"})
        self.assertLessEqual(len(on.stdout.encode()), 22_000, "where --json grew past what a skill prompt should carry")
        for w in data["focus"][0]["recent_done"]:
            self.assertLessEqual(len(w["outcomes"]), 3)
            self.assertNotIn("latest_outcome", w)

        # Long-running session writing across 9 branches stays compact, caps focus[] to <=2,
        # keeps ALL written IDs in session_written_ids, and still flags overlap on branch #5.
        for b in range(9):
            r = self.rgraph("set", f"b{b}-w0", "--need", f"updated need {b}", session=A)
            self.assertEqual(r.returncode, 0, r.stderr)
        self.turn_on(B, "branch-4-q")
        big_on = self.rgraph("where", "--json", session=A)
        self.assertEqual(big_on.returncode, 0, big_on.stderr)
        self.assertLessEqual(len(big_on.stdout.encode()), 22_000, f"multi-branch where --json too big: {len(big_on.stdout.encode())}B")
        bd = json.loads(big_on.stdout)
        self.assertLessEqual(len(bd["focus"]), 2)
        self.assertEqual(bd["focus"][0]["question"], "branch-8-q")  # newest write wins
        self.assertEqual({m["under"] for m in bd["milestones"]}, {"branch-8-q"})
        self.assertEqual(len(bd["session_written_ids"]), 9)
        self.assertLessEqual(len(bd["session_writes"]), 8)
        self.assertTrue(any(t["id"] == "branch-4-q" for t in bd["touched_questions"]))
        self.assertTrue(bd["other_sessions"][0]["overlap"])

    def test_where_json_stays_pure_json_on_agent_takeover_without_swallowing_rules(self):
        # Claude turns on and ends in T3 thread; Codex takes over and calls `where --json` FIRST.
        thread = "thread_takeover_where"
        k = self.turn_on(A, "data-q", agent="claude", thread=thread)
        self.log_append(k, "ended")
        r = self.rgraph("where", "--json", session=B, agent="codex", thread=thread)
        self.assertEqual(r.returncode, 0, r.stderr)
        data = json.loads(r.stdout)  # MUST be pure JSON (no rules banner on stdout)
        self.assertEqual(data["session"]["mode"], "on")
        self.assertEqual(data["focus"][0]["question"], "data-q")
        # Next normal command from Codex STILL receives newcomer research rules!
        next_cmd = self.rgraph("scope", "data-q", session=B, agent="codex", thread=thread)
        self.assertEqual(next_cmd.returncode, 0, next_cmd.stderr)
        self.assertTrue(next_cmd.stdout.startswith("연구 모드가 켜졌습니다"), next_cmd.stdout[:80])

    def test_stale_abandoned_other_sessions_older_than_48h_are_hidden(self):
        self.turn_on(A, "data-q")
        # Abandoned session last touched 72 hours ago (never ran `off`) should NOT appear as overlap
        self.turn_on("stale-session-id", "data-q", minutes_ago=72 * 60)
        # Active session touched 10 minutes ago SHOULD appear with overlap=True
        kb = self.turn_on(B, "data-q", minutes_ago=10)
        data = json.loads(self.rgraph("where", "--json", session=A).stdout)
        self.assertEqual([o["short"] for o in data["other_sessions"]], [short(kb)])
        self.assertTrue(data["other_sessions"][0]["overlap"])

    def test_focus_timeline_handles_on_after_write_and_ancestor_position_rollups(self):
        # Create a deep branch under data-q
        self.rgraph("add", "question", "deep-q", "--title", "세부 질문", "--text", "세부 질문?", "--under", "data-q")
        self.rgraph("add", "work", "deep-w", "--title", "세부 실험", "--text", "세부 실험을 돌린다.",
                    "--under", "deep-q", "--status", "running")
        # 1. Start on data-q, write deep-w, then wrap up by rolling up positions to deep-q, data-q, root-q.
        self.turn_on(A, "data-q")
        self.rgraph("outcome", "deep-w", "세부 실험 결과 1.2도.", "--done", session=A)
        self.rgraph("position", "deep-q", "세부 결론.", session=A)
        self.rgraph("position", "data-q", "상위 결론.", session=A)
        self.rgraph("position", "root-q", "루트 종합 결론.", session=A)
        d = json.loads(self.rgraph("where", "--json", session=A).stdout)
        # root-q was ONLY touched as a self-Question rollup -> deep-q stays primary focus!
        self.assertEqual(d["focus"][0]["question"], "deep-q")
        self.assertEqual({m["under"] for m in d["milestones"]}, {"deep-q"})

        # 2. Explicit `rgraph on model-q` after writing deep-q moves primary focus to model-q immediately.
        self.rgraph("on", "model-q", session=A)
        d2 = json.loads(self.rgraph("where", "--json", session=A).stdout)
        self.assertEqual(d2["focus"][0]["question"], "model-q")

        # 3. Direct non-Question work under root-q IS real root work (not a rollup) -> root-q becomes primary focus.
        self.rgraph("add", "work", "root-audit", "--title", "루트 감사", "--text", "전체 방향을 감사한다.",
                    "--under", "root-q", "--status", "running", session=A)
        d3 = json.loads(self.rgraph("where", "--json", session=A).stdout)
        self.assertEqual(d3["focus"][0]["question"], "root-q")

    def test_where_compact_in_session_and_hard_byte_caps_with_newest_recent_done(self):
        # Build a heavy Korean + multi-root graph that forces Pass 2..6 budget trimming.
        lines = [{"schema": "research-graph/v3", "project": "heavy"}]
        for r_idx in range(30):
            rid = f"root-{r_idx}"
            lines.append({
                "id": rid, "kind": "Question", "title": f"긴 한국어 최상위 질문 제목 {r_idx}번 분기",
                "text": f"한국어 루트 질문 {r_idx}은 아주 길고 복잡한 실험 설계를 다룹니다 " * 2,
                "status": "open", "at": f"2026-11-{(r_idx % 20) + 1:02d}",
                "positions": [{"at": "2026-11-25", "text": f"루트 {r_idx} 현재 결론 문장이 꽤 길게 들어가 있습니다."}],
            })
        # Under root-0, create 20 sibling sub-questions and 6 done works with distinct dates
        for s_idx in range(20):
            lines.append({
                "id": f"sub-{s_idx}", "kind": "Question", "title": f"형제 갈래 제목 {s_idx}",
                "text": f"형제 질문 {s_idx}의 핵심 물음은 무엇인가?", "status": "open",
                "at": f"2026-11-{(s_idx % 20) + 1:02d}", "under": "root-0",
                "positions": [{"at": "2026-11-26", "text": f"형제 {s_idx} 입장 요약 문장."}],
            })
        for w_idx in range(6):
            lines.append({
                "id": f"done-w{w_idx}", "kind": "Work", "title": f"완료 실험 단계 {w_idx}",
                "text": f"실험 {w_idx} 설명 문장 " * 3, "status": "done",
                "at": f"2026-11-{10 + w_idx:02d}", "under": "sub-0",
                "outcomes": [
                    {"at": f"2026-11-{10 + w_idx:02d}", "text": f"단계 {w_idx} 결과 {j}: 평균 오차 {w_idx}.{j}mm 달성 " * 2}
                    for j in range(3)
                ],
            })
        for c_idx in range(12):
            lines.append({
                "id": f"claim-{c_idx}", "kind": "Claim", "title": f"핵심 주장 {c_idx}",
                "text": f"주장 {c_idx}의 긴 설명 문장입니다 " * 3, "status": "supported",
                "at": "2026-11-20", "under": "sub-0",
            })
        self.graph_path().write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in lines) + "\n")

        self.turn_on(A, "sub-0")
        self.rgraph("set", "done-w5", "--need", "최신 검증", session=A)

        full_r = self.rgraph("where", "--json", session=A)
        self.assertEqual(full_r.returncode, 0, full_r.stderr)
        self.assertLessEqual(len(full_r.stdout.encode("utf-8")), 20_000, f"full exceeded 20KB: {len(full_r.stdout.encode())}B")
        full = json.loads(full_r.stdout)
        # Pass 2 keeps the 2 NEWEST done works (done-w4, done-w5), never the oldest 2 (done-w0, done-w1)!
        rd_ids = [w["id"] for w in full["focus"][0]["recent_done"]]
        self.assertIn("done-w5", rd_ids)
        self.assertNotIn("done-w0", rd_ids)
        self.assertEqual(rd_ids, sorted(rd_ids))  # chronological oldest -> newest
        w5 = next(w for w in full["focus"][0]["recent_done"] if w["id"] == "done-w5")
        self.assertTrue(w5.get("in_session"))

        comp_r = self.rgraph("where", "--json", "--compact", session=A)
        self.assertEqual(comp_r.returncode, 0, comp_r.stderr)
        self.assertLessEqual(len(comp_r.stdout.encode("utf-8")), 11_000, f"compact exceeded 11KB: {len(comp_r.stdout.encode())}B")
        comp = json.loads(comp_r.stdout)
        self.assertNotIn("session_written_ids", comp)
        self.assertNotIn("claims", comp["focus"][0])
        self.assertLessEqual(len(comp["session_writes"]), 4)
        self.assertTrue(any(m["id"] == "done-w5" and m.get("in_session") for m in comp["milestones"]))

    def graph_path(self):
        from pathlib import Path
        return Path(self.graph)


if __name__ == "__main__":
    unittest.main()
