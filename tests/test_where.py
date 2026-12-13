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
        rd_ids = [w["id"] for w in full["focus"][0]["recent_done"]]
        self.assertIn("done-w5", rd_ids)
        self.assertNotIn("done-w0", rd_ids)
        self.assertEqual(rd_ids, sorted(rd_ids))
        w5 = next(w for w in full["focus"][0]["recent_done"] if w["id"] == "done-w5")
        self.assertTrue(w5.get("in_session"))

        comp_r = self.rgraph("where", "--json", "--compact", session=A)
        self.assertEqual(comp_r.returncode, 0, comp_r.stderr)
        self.assertLessEqual(len(comp_r.stdout.encode("utf-8")), 9_000, f"compact exceeded 9KB: {len(comp_r.stdout.encode())}B")
        comp = json.loads(comp_r.stdout)
        self.assertNotIn("session_written_ids", comp)
        self.assertNotIn("claims", comp["focus"][0])
        self.assertLessEqual(len(comp["session_writes"]), 4)
        self.assertTrue(any(m["id"] == "done-w5" and m.get("in_session") for m in comp["milestones"]))
        self.assertEqual(
            comp["focus"][0].get("siblings_omitted", 0),
            19 - len(comp["focus"][0]["siblings"]),
        )

    def test_compact_preserves_balanced_milestones_newest_running_refs_and_epistemic_fields(self):
        self.rgraph("add", "claim", "dead-end", "--title", "기각 가설", "--text", "단일 센서만으로 충분하다.",
                    "--under", "data-q", "--status", "refuted")
        self.turn_on(A, "data-q")
        light = json.loads(self.rgraph("where", "--json", "--compact", session=A).stdout)
        self.assertEqual([c["id"] for c in light["key_claims"]], ["stations-beat-satellite"])
        self.assertEqual([c["id"] for c in light.get("refuted_claims", [])], ["dead-end"])
        self.assertTrue(any(d["id"] == "use-stations" and d.get("why") for d in light.get("recent_decisions", [])))

        lines = [{"schema": "research-graph/v3", "project": "heavy-mixed"}]
        for r_idx in range(25):
            lines.append({
                "id": f"root-{r_idx}", "kind": "Question", "title": f"긴 한국어 최상위 루트 질문 제목 {r_idx}",
                "text": f"한국어 루트 질문 {r_idx}은 대규모 연구 분기와 비교 조건을 상세하게 다룹니다 " * 2,
                "status": "open", "at": f"2026-11-{(r_idx % 20) + 1:02d}",
                "positions": [{"at": "2026-11-25", "text": f"루트 {r_idx} 현재 결론 문장이 길게 들어가 있습니다."}],
            })
        lines.append({
            "id": "focus-q", "kind": "Question", "title": "핵심 초점 질문",
            "text": "현재 진행 중인 핵심 실험 분기의 병목과 다음 검증 게이트는 무엇인가?", "status": "open",
            "at": "2026-11-05", "under": "root-15",
            "positions": [{"at": "2026-11-26", "text": "핵심 초점 질문의 최신 입장 요약 문장이 상세하게 기록되어 있습니다."}],
        })
        lines.append({
            "id": "child-open-q", "kind": "Question", "title": "하위 세부 질문",
            "text": "하위 세부 실험이 개선되는가?", "status": "open",
            "at": "2026-11-06", "under": "focus-q",
        })
        for s_idx in range(10):
            lines.append({
                "id": f"sib-{s_idx}", "kind": "Question", "title": f"긴 한국어 형제 갈래 제목 {s_idx}",
                "text": f"형제 갈래 {s_idx} 질문 문장입니다 " * 2, "status": "open",
                "at": f"2026-11-{10 + s_idx:02d}", "under": "root-15",
                "positions": [{"at": "2026-11-25", "text": f"형제 {s_idx} 결론 요약 문장이 길게 기록되어 있습니다 " * 2}],
            })
        for i in range(5):
            lines.append({
                "id": f"done-w{i}", "kind": "Work", "title": f"완료 실험 단계 {i}",
                "text": f"완료 작업 {i} 설명 문장입니다 " * 3, "status": "done",
                "at": f"2026-11-{10 + i:02d}", "under": "focus-q",
                "ref": [f"logs/done-{i}.md"],
                "outcomes": [
                    {"at": f"2026-11-{10 + i:02d}", "text": f"완료 {i} 결과 {j}: 평균 오차 1.{i}{j} 달성 " * 2}
                    for j in range(3)
                ],
            })
        lines.append({
            "id": "run-w0", "kind": "Work", "title": "세션 수정 오래된 진행 작업",
            "text": "초기에 시작했지만 이 세션에서 갱신한 진행 작업입니다 " * 2, "status": "running",
            "at": "2026-11-01", "under": "focus-q",
            "need": "세션 수정 작업 검증 필요 " * 2, "expect": "기준 통과 확인 " * 2,
            "ref": ["logs/run-0.md"],
        })
        lines.append({
            "id": "run-w1", "kind": "Work", "title": "최신 결과 붙은 초기 진행 작업",
            "text": "11월 초에 시작했지만 가장 최근 결과가 기록된 진행 작업입니다 " * 2, "status": "running",
            "at": "2026-11-02", "under": "focus-q",
            "need": "최신 결과 기반 확인 " * 2, "expect": "성능 개선 유지 " * 2,
            "outcomes": [{"at": "2026-11-29", "text": "11월 29일 최신 중간 결과 오차 0.8 달성 " * 2}],
            "ref": ["logs/run-1.md"],
        })
        for i in range(2, 6):
            lines.append({
                "id": f"run-w{i}", "kind": "Work", "title": f"중간 생성 진행 작업 {i}",
                "text": f"중간에 생성된 진행 실험 {i} " * 3, "status": "running",
                "at": f"2026-11-{10 + i:02d}", "under": "focus-q",
                "need": f"진행 {i} 검증 필요 " * 2, "expect": f"기준 {i} 통과 " * 2,
                "ref": [f"logs/run-{i}.md"],
            })
        for i in range(5):
            lines.append({
                "id": f"plan-w{i}", "kind": "Work", "title": f"예정 게이트 {i}",
                "text": f"다음 예정 작업 {i} 상세 설명 " * 3, "status": "planned",
                "at": f"2026-11-{20 + i:02d}", "under": "focus-q",
                "need": f"예정 {i} 확인 조건 " * 2, "expect": f"목표 {i} 달성 기준 " * 2,
            })
        for i in range(6):
            lines.append({
                "id": f"claim-k{i}", "kind": "Claim", "title": f"핵심 주장 {i}",
                "text": f"핵심 주장 {i}의 상세 한국어 설명 문장입니다 " * 3, "status": "supported",
                "at": f"2026-11-{15 + i:02d}", "under": "focus-q",
            })
        for i in range(5):
            lines.append({
                "id": f"pend-k{i}", "kind": "Decision", "title": f"대기 결정 {i}",
                "text": f"초점 분기 대기 결정 {i} 상세 설명입니다 " * 3, "status": "pending",
                "at": f"2026-11-{20 + i:02d}", "under": "focus-q",
            })
        lines.append({
            "id": "desc-run", "kind": "Work", "title": "하위 진행 실험",
            "text": "하위 질문에서 돌고 있는 작업.", "status": "running",
            "at": "2026-11-28", "under": "child-open-q",
        })
        self.graph_path().write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in lines) + "\n")

        self.turn_on(A, "focus-q")
        set_r = self.rgraph("set", "run-w0", "--need", "이 세션에서 갱신한 검증", session=A)
        self.assertEqual(set_r.returncode, 0, set_r.stderr)
        comp_r = self.rgraph("where", "--json", "--compact", session=A)
        self.assertEqual(comp_r.returncode, 0, comp_r.stderr)
        self.assertLessEqual(len(comp_r.stdout.encode("utf-8")), 9_000, f"mixed compact exceeded 9KB: {len(comp_r.stdout.encode())}B")
        comp = json.loads(comp_r.stdout)
        self.assertIn("omitted", comp)
        self.assertEqual(comp["roots"][0]["id"], "root-15")
        m_statuses = {m["status"] for m in comp["milestones"]}
        self.assertEqual(m_statuses, {"done", "running", "planned"}, comp["milestones"])
        m_ids = [m["id"] for m in comp["milestones"]]
        self.assertIn("done-w4", m_ids)
        self.assertIn("run-w0", m_ids)
        self.assertIn("run-w1", m_ids)
        self.assertIn("plan-w4", m_ids)
        f0_run_ids = [w["id"] for w in comp["focus"][0]["running"]]
        self.assertIn("run-w0", f0_run_ids)
        self.assertIn("run-w1", f0_run_ids)
        self.assertEqual([w["id"] for w in comp["focus"][0]["planned"]][-1], "plan-w4")
        self.assertEqual(comp["focus"][0]["recent_done"][-1]["ref"], ["logs/done-4.md"])
        self.assertEqual(comp["focus"][0].get("siblings_omitted", 0), 10 - len(comp["focus"][0]["siblings"]))
        self.assertNotIn("pend-k0", [d["id"] for d in comp["project_pending"]])

        full_r = self.rgraph("where", "--json", session=A)
        self.assertEqual(full_r.returncode, 0, full_r.stderr)
        self.assertLessEqual(len(full_r.stdout.encode("utf-8")), 20_000)
        full = json.loads(full_r.stdout)
        for m in full["milestones"]:
            self.assertIn("summary", m)

    def test_deep_korean_path_and_many_pending_trigger_trim_and_preserve_overlap(self):
        lines = [{"schema": "research-graph/v3", "project": "deep-chain"}]
        for depth in range(20):
            rec = {
                "id": f"q-{depth}", "kind": "Question", "title": f"깊은 한국어 계층 질문 단계 {depth}",
                "text": f"한국어 깊은 계층 질문 {depth}은 긴 설명과 비교 항목을 담고 있습니다 " * 3,
                "status": "open", "at": f"2026-11-{depth + 1:02d}",
                "positions": [{"at": "2026-11-25", "text": f"단계 {depth}의 현재 결론은 매우 길고 상세한 한국어 문장입니다 " * 3}],
            }
            if depth > 0:
                rec["under"] = f"q-{depth - 1}"
            lines.append(rec)
        for i in range(8):
            lines.append({
                "id": f"pend-{i}", "kind": "Decision", "title": f"대기 결정 {i}",
                "text": f"대기 중인 분기 선택 {i}은 여러 조건과 비용을 비교합니다 " * 3,
                "status": "pending", "at": f"2026-11-{10 + i:02d}", "under": "q-19",
            })
        for i in range(4):
            lines.append({
                "id": f"deep-run-{i}", "kind": "Work", "title": f"말단 진행 실험 {i}",
                "text": f"말단 질문에서 수행 중인 실험 {i} 상세 설명입니다 " * 3, "status": "running",
                "at": f"2026-11-{15 + i:02d}", "under": "q-19",
                "need": f"말단 검증 {i} 필요 조건 " * 2, "expect": f"목표 기준 {i} 충족 " * 2,
            })
        for i in range(4):
            lines.append({
                "id": f"deep-done-{i}", "kind": "Work", "title": f"말단 완료 실험 {i}",
                "text": f"말단 완료 실험 {i} 상세 설명입니다 " * 3, "status": "done",
                "at": f"2026-11-{10 + i:02d}", "under": "q-19",
                "outcomes": [{"at": f"2026-11-{10 + i:02d}", "text": f"말단 결과 {i}: 평균 오차 0.{i} 달성 " * 3}],
            })
        for i in range(6):
            lines.append({
                "id": f"deep-sib-{i}", "kind": "Question", "title": f"말단 형제 갈래 {i}",
                "text": f"말단 형제 질문 {i} 설명 문장 " * 2, "status": "open",
                "at": f"2026-11-{10 + i:02d}", "under": "q-18",
                "positions": [{"at": "2026-11-25", "text": f"말단 형제 {i} 현재 입장 문장입니다 " * 2}],
            })
        self.graph_path().write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in lines) + "\n")

        self.turn_on(A, "q-19")
        kb = self.turn_on(B, "q-19", minutes_ago=5)
        for i in range(7):
            self.turn_on(f"cccccccc-0000-4000-8000-00000000000{i}", "q-0", minutes_ago=10 + i)

        for flags, limit in [(("where", "--json"), 20_000), (("where", "--json", "--compact"), 9_000)]:
            r = self.rgraph(*flags, session=A)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertLessEqual(len(r.stdout.encode("utf-8")), limit, f"{flags} exceeded {limit}B: {len(r.stdout.encode())}B")
            data = json.loads(r.stdout)
            self.assertIn("omitted", data)
            f0 = data["focus"][0]
            self.assertEqual(f0["path"][-1]["id"], "q-19")
            self.assertGreater(f0.get("path_omitted", 0), 0)
            self.assertEqual(f0["path_omitted"], 20 - len(f0["path"]))
            self.assertEqual(f0.get("pending_omitted", 0), 8 - len(f0["pending_decisions"]))
            self.assertTrue(data["other_sessions"])
            self.assertEqual(data["other_sessions"][0]["short"], short(kb))
            self.assertTrue(data["other_sessions"][0]["overlap"])

    def test_oversized_id_and_project_label_respect_caps_and_preserve_shape(self):
        big_proj = "p" * 21_000
        self.graph_path().write_text(
            "\n".join([
                json.dumps({"schema": "research-graph/v3", "project": big_proj}),
                json.dumps({"id": "root-q", "kind": "Question", "title": "루트", "text": "루트 질문?", "status": "open", "at": "2026-11-01"}),
            ]) + "\n"
        )
        self.turn_on(A, "root-q")
        for flags, limit in [(("where", "--json"), 20_000), (("where", "--json", "--compact"), 9_000)]:
            r = self.rgraph(*flags, session=A)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertLessEqual(len(r.stdout.encode("utf-8")), limit)
            d = json.loads(r.stdout)
            self.assertEqual(d["roots"][0]["id"], "root-q")
            self.assertEqual(d["focus"][0]["question"], "root-q")

        huge_id = "q-" + ("a" * 10_000)
        self.graph_path().write_text(
            "\n".join([
                json.dumps({"schema": "research-graph/v3", "project": "huge-id"}),
                json.dumps({"id": huge_id, "kind": "Question", "title": "거대 식별자", "text": "질문?", "status": "open", "at": "2026-11-01"}),
            ]) + "\n"
        )
        self.turn_on(A, huge_id)
        for flags, limit in [(("where", "--json"), 20_000), (("where", "--json", "--compact"), 9_000)]:
            r = self.rgraph(*flags, session=A)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertLessEqual(len(r.stdout.encode("utf-8")), limit)
            d = json.loads(r.stdout)
            for key_name in ("graph", "session", "focus", "roots", "milestones", "wrap"):
                self.assertIn(key_name, d)

    def test_where_text_mode_never_hides_running_works_behind_newer_planned_works(self):
        self.rgraph("add", "work", "old-run-1", "--title", "오래된 진행 1", "--text", "진행 1.",
                    "--under", "data-q", "--status", "running", "--at", "2026-11-01")
        for i in range(5):
            self.rgraph("add", "work", f"new-plan-{i}", "--title", f"새 예정 {i}", "--text", f"예정 {i}.",
                        "--under", "data-q", "--status", "planned", "--at", f"2026-11-{20 + i:02d}")
        self.turn_on(A, "data-q")
        txt = self.rgraph("where", session=A).stdout
        self.assertIn("(`old-run-1`) [running]", txt)
        self.assertIn("`fetch-more-stations` [running]", txt)
        self.assertIn("(`new-plan-4`) [planned]", txt)

    def test_focus_scope_blocks_open_grandchild_under_parked_intermediate(self):
        self.rgraph("add", "question", "mid-parked", "--title", "보류 중간 질문", "--text", "보류된 중간 경로인가?",
                    "--under", "root-q", "--status", "parked")
        self.rgraph("add", "question", "grandchild-open", "--title", "열린 손자 질문", "--text", "보류 아래 열린 질문인가?",
                    "--under", "mid-parked", "--status", "open")
        self.rgraph("add", "work", "leaked-w", "--title", "새면 안 되는 작업", "--text", "보류 아래 작업.",
                    "--under", "grandchild-open", "--status", "running")
        self.rgraph("add", "claim", "leaked-c", "--title", "새면 안 되는 주장", "--text", "보류 아래 주장.",
                    "--under", "grandchild-open", "--status", "supported")
        self.rgraph("add", "claim", "leaked-rc", "--title", "새면 안 되는 기각", "--text", "보류 아래 기각.",
                    "--under", "grandchild-open", "--status", "refuted")
        self.rgraph("add", "decision", "leaked-d", "--title", "새면 안 되는 결정", "--text", "보류 아래 결정.",
                    "--under", "grandchild-open", "--status", "made", "--why", "보류 분기 근거")

        self.turn_on(A, "root-q")
        d = json.loads(self.rgraph("where", "--json", "--compact", session=A).stdout)
        self.assertNotIn("leaked-w", [m["id"] for m in d["milestones"]])
        self.assertNotIn("leaked-c", [c["id"] for c in d["key_claims"]])
        self.assertNotIn("leaked-rc", [c["id"] for c in d.get("refuted_claims", [])])
        self.assertNotIn("leaked-d", [x["id"] for x in d.get("recent_decisions", [])])
        self.assertIn("fetch-more-stations", [m["id"] for m in d["milestones"]])

        self.rgraph("on", "mid-parked", session=A)
        d_parked = json.loads(self.rgraph("where", "--json", "--compact", session=A).stdout)
        self.assertEqual(d_parked["focus"][0]["question"], "mid-parked")
        self.assertIn("leaked-w", [m["id"] for m in d_parked["milestones"]])

    def test_was_alias_in_focus_newest_pending_omitted_and_sessionless_frontier(self):
        # 1. Sessionless `where --json` keeps `focus: []` and surfaces active open frontier in `frontier`
        d_off = json.loads(self.rgraph("where", "--json", "--compact").stdout)
        self.assertIsNone(d_off["session"])
        self.assertEqual(d_off["focus"], [])
        self.assertTrue(d_off.get("frontier"), d_off)
        self.assertEqual(d_off["frontier"][0]["question"], "data-q")
        txt_off = self.rgraph("where").stdout
        self.assertIn("활성 최전선(프로젝트 기준):", txt_off)

        # 2. `was` alias sub-records remain visible in focused `where` milestones & key_claims
        self.rgraph("set", "data-q", "--was", "legacy-data-q")
        self.rgraph("add", "work", "w-alias", "--title", "별칭 실험", "--text", "별칭 아래 작업.",
                    "--under", "legacy-data-q", "--status", "running", "--at", "2026-12-10")
        self.rgraph("add", "claim", "c-alias", "--title", "별칭 주장", "--text", "별칭 아래 주장.",
                    "--under", "legacy-data-q", "--status", "supported", "--at", "2026-12-10")
        self.turn_on(A, "data-q")
        d_on = json.loads(self.rgraph("where", "--json", "--compact", session=A).stdout)
        self.assertIn("w-alias", [m["id"] for m in d_on["milestones"]])
        self.assertIn("c-alias", [c["id"] for c in d_on["key_claims"]])

        # 3. Nine pending Decisions in oldest-first order -> compact keeps newest #9 and sets `project_pending_omitted`
        for i in range(1, 10):
            self.rgraph("add", "decision", f"pend-{i:02d}", "--title", f"대기 {i}",
                        "--text", f"대기 결정 #{i}.", "--under", "root-q", "--status", "pending",
                        "--by", "user", "--at", f"2026-12-{i:02d}")
        d_pend = json.loads(self.rgraph("where", "--json", "--compact").stdout)
        pend_ids = [d["id"] for d in d_pend["project_pending"]]
        self.assertIn("pend-09", pend_ids)
        self.assertGreaterEqual(d_pend.get("project_pending_omitted", 0), 2)

    def graph_path(self):
        from pathlib import Path
        return Path(self.graph)


if __name__ == "__main__":
    unittest.main()
