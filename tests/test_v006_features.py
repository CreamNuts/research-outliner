"""Tests for v0.0.6 features & fixes:
- `rgraph find` deterministic search & filtering
- Decision-oriented `rgraph brief` (evidence citations, unreviewed outcomes, accurate branch follow-ups, 9 KB hard cap)
- `rgraph apply` atomic batch transactions (rollback, request_id idempotency, expect_hash, dry-run)
- `rgraph mcp` stdio JSON-RPC server (tools/list, brief/find/apply, strict graph & session isolation)
- Provenance upgrades (stable outcome IDs `o1`, `position --hold`, immutable post-outcome `expect`)
- Cross-branch focus preservation, empty evidence flag rejection, CLI amnesia hints, and `outcome --done` hint
"""

import hashlib
import json
import subprocess
import unittest
from pathlib import Path

from util import ProjectCase, key, run, size

SID = "cccccccc-0000-4000-8000-000000000003"


class V006FeaturesTest(ProjectCase):
    def test_find_filters_subtree_was_alias_ref_dates_and_json(self):
        self.rgraph("set", "data-q", "--was", "old-data-branch")
        self.rgraph("add", "question", "sub-q", "--title", "겨울 하위 질문", "--text", "겨울 산간 오차가 크나?",
                    "--under", "old-data-branch", "--at", "2026-12-02")
        self.rgraph("add", "work", "winter-run", "--title", "겨울 산간 실험", "--text", "겨울철 검증 실행.",
                    "--under", "sub-q", "--status", "running", "--ref", "runs/winter/metrics.json", "--at", "2026-12-03")
        self.rgraph("outcome", "winter-run", "겨울 오차 0.85도 달성.", "--at", "2026-12-04", "--done")
        self.rgraph("add", "claim", "sat-dead-end", "--title", "위성 단독 기각", "--text", "위성 단독은 실패.",
                    "--under", "sub-q", "--status", "refuted", "--at", "2026-12-05")

        # Multi-token keyword search finds outcome text
        r1 = self.rgraph("find", "겨울", "0.85도")
        self.assertEqual(r1.returncode, 0, r1.stderr)
        self.assertIn("`winter-run`", r1.stdout)
        self.assertIn("winter-run#o1", r1.stdout)
        self.assertLessEqual(size(r1.stdout), 9000)

        # `--under` includes subtree AND resolves `was` alias
        r2 = self.rgraph("find", "--under", "old-data-branch", "--status", "refuted", "--json")
        self.assertEqual(r2.returncode, 0, r2.stderr)
        data = json.loads(r2.stdout)
        self.assertEqual(data["total"], 1)
        self.assertEqual(data["results"][0]["id"], "sat-dead-end")

        # `--ref` substring filter + date window
        r3 = self.rgraph("find", "--ref", "winter/metrics", "--since", "2026-12-01", "--until", "2026-12-05")
        self.assertEqual(r3.returncode, 0, r3.stderr)
        self.assertIn("`winter-run`", r3.stdout)
        self.assertIn("ref: `runs/winter/metrics.json`", r3.stdout)

        # Invalid `--limit 0` rejected cleanly
        r_bad = self.rgraph("find", "--limit", "0")
        self.assertEqual(r_bad.returncode, 1)

    def test_provenance_outcome_ids_position_hold_and_immutable_expect(self):
        self.turn_on(SID, "data-q")
        # 1. New outcome assigns stable ID `o1` and `--done` emits parent review hint
        r1 = self.rgraph("outcome", "fetch-more-stations", "북부 52개 관측소 확보, 오차 0.9도.",
                         "--at", "2026-12-01", "--done", session=SID)
        self.assertEqual(r1.returncode, 0, r1.stderr)
        self.assertIn("`o1`", r1.stdout)
        self.assertIn("`rgraph position data-q --hold --covers fetch-more-stations#o1@", r1.stdout)

        # 2. `--amend o1` targets by stable outcome ID
        r_am = self.rgraph("outcome", "fetch-more-stations", "--amend", "o1",
                           "북부 52개 관측소 확보, 겨울 오차 0.88도.", session=SID)
        self.assertEqual(r_am.returncode, 0, r_am.stderr)

        # 3. `--supported-by work#o1` attaches to exact outcome `o1`
        r_c = self.rgraph("add", "claim", "north-coverage-helps", "--title", "북부 관측소 효과",
                          "--text", "북부 관측소 추가가 오차를 줄인다.", "--under", "data-q",
                          "--supported-by", "fetch-more-stations#o1", session=SID)
        self.assertEqual(r_c.returncode, 0, r_c.stderr)
        self.assertIn("outcome #1(o1)", r_c.stdout)

        # 4. Post-outcome `set --expect` is refused to protect pre-registration integrity
        r_exp = self.rgraph("set", "fetch-more-stations", "--expect", "사후 변경된 기준", session=SID)
        self.assertEqual(r_exp.returncode, 1)
        self.assertIn("사전 기준(expect)을 사후 수정할 수 없습니다", r_exp.stderr)

        # 5. `position --hold` clears staleness WITHOUT duplicating position history
        before_pos_count = len(next(
            json.loads(l)["positions"] for l in Path(self.graph).read_text().splitlines()[1:]
            if json.loads(l)["id"] == "data-q"
        ))
        self.assertIn("[낡음]", self.rgraph("outline").stdout)
        r_hold = self.rgraph("position", "data-q", "--hold", "--at", "2026-12-01", session=SID)
        self.assertEqual(r_hold.returncode, 0, r_hold.stderr)
        self.assertIn("position 유지 확인함", r_hold.stdout)
        after_q = next(
            json.loads(l) for l in Path(self.graph).read_text().splitlines()[1:]
            if json.loads(l)["id"] == "data-q"
        )
        self.assertEqual(len(after_q["positions"]), before_pos_count)
        self.assertEqual(after_q["positions"][-1]["reviewed_at"], "2026-12-01")
        self.assertTrue(
            any(c.startswith("fetch-more-stations#o1@") for c in after_q["positions"][-1]["covers"]),
            after_q["positions"][-1]["covers"],
        )
        self.assertNotIn("[낡음]", self.rgraph("outline").stdout)

        # 5b. Bare Work ID in `--covers` is rejected; amending a covered outcome re-flags it for review!
        r_bare_cov = self.rgraph("position", "data-q", "--hold", "--covers", "fetch-more-stations", session=SID)
        self.assertEqual(r_bare_cov.returncode, 1)
        self.assertIn("정확한 outcome 참조", r_bare_cov.stderr)

        r_flip = self.rgraph("outcome", "fetch-more-stations", "--amend", "o1",
                             "재계산 결과 겨울 오차가 오히려 2.4도로 악화됐다.", session=SID)
        self.assertEqual(r_flip.returncode, 0, r_flip.stderr)
        br_after_flip = self.rgraph("brief", "data-q").stdout
        self.assertIn("검토 대기 결과", br_after_flip)
        self.assertIn("`fetch-more-stations#o1`", br_after_flip)

        # 6. `position --help` explicitly documents local today default
        self.assertIn("생략 시 로컬 오늘 날짜", self.rgraph("position", "--help").stdout)

    def test_cross_branch_evidence_does_not_hijack_focus_and_empty_flags_fail(self):
        self.turn_on(SID, "data-q")
        # Give `try-gbm` (under model-q) an outcome so it can be cited as evidence
        self.rgraph("outcome", "try-gbm", "GBM은 관측소 입력에서 1.0도 달성.", "--done")
        # Add a Claim under `data-q` supported by `try-gbm` (which lives under `model-q`)
        r = self.rgraph("add", "claim", "cross-branch-c", "--title", "교차 분기 주장",
                        "--text", "관측소 데이터는 GBM에서도 유효하다.", "--under", "data-q",
                        "--supported-by", "try-gbm", session=SID)
        self.assertEqual(r.returncode, 0, r.stderr)
        # Focus MUST remain `data-q`, NOT jump to `model-q`!
        w = json.loads(self.rgraph("where", "--json", session=SID).stdout)
        self.assertEqual(w["session"]["primary_focus"], "data-q")
        self.assertEqual([f["question"] for f in w["focus"]], ["data-q"])

        # Empty evidence flags (`""` or `",,"`) must exit 1 without mutating the graph
        before = Path(self.graph).read_text(encoding="utf-8")
        for args in (
            ("add", "claim", "c-empty-1", "--text", "Test.", "--under", "data-q", "--supported-by", ""),
            ("add", "claim", "c-empty-2", "--text", "Test.", "--under", "data-q", "--supported-by", "try-gbm", "--weakened-by", ",,"),
            ("outcome", "fetch-more-stations", "Test.", "--supports", ""),
            ("outcome", "fetch-more-stations", "Test.", "--weakens", " , "),
        ):
            r_bad = self.rgraph(*args, session=SID)
            self.assertEqual(r_bad.returncode, 1, args)
            self.assertIn("비어 있습니다", r_bad.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)

    def test_branch_brief_citations_followups_and_9kb_cap(self):
        self.rgraph("outcome", "fetch-more-stations", "관측소 추가 검증 완료.", "--weakens", "stations-beat-satellite",
                    "--at", "2026-12-10")
        br_q = self.rgraph("brief", "data-q")
        self.assertEqual(br_q.returncode, 0, br_q.stderr)
        self.assertEqual(br_q.stdout, self.rgraph("scope", "data-q").stdout)
        self.assertIn("`stations-beat-satellite` [supported]", br_q.stdout)
        self.assertIn("(지지 1 · 약화 1) · 엇갈림", br_q.stdout)
        self.assertIn("반박 `fetch-more-stations#o1`", br_q.stdout)
        self.assertIn("expect: At least 40 stations", br_q.stdout)

        # 2. Omitted refs in branch B do NOT point to frontier A
        self.rgraph("add", "question", "branch-a", "--title", "최전선 A", "--text", "A 질문?",
                    "--under", "root-q", "--at", "2026-12-20")
        self.rgraph("add", "work", "w-a", "--title", "A 최신", "--text", "A 실행.", "--under", "branch-a",
                    "--status", "running", "--at", "2026-12-20")
        self.rgraph("add", "question", "branch-b", "--title", "분기 B", "--text", "B 질문?",
                    "--under", "root-q", "--at", "2026-12-01")
        self.rgraph("add", "work", "w-b", "--title", "B 참조 다수", "--text", "B 실행.", "--under", "branch-b",
                    "--status", "done", "--at", "2026-12-01")
        self.rgraph("outcome", "w-b", "B 완료.", "--at", "2026-12-01", "--done",
                    "--ref", "b/r1.md", "--ref", "b/r2.md", "--ref", "b/r3.md",
                    "--ref", "b/r4.md", "--ref", "b/r5.md", "--ref", "b/r6.md")
        br_all = self.rgraph("brief").stdout
        self.assertIn("활성 최전선: 최전선 A (`branch-a`)", br_all)
        self.assertNotIn("개 더 — rgraph scope branch-a", br_all)

        # 3. 3,000-char Korean missing query & 10,000-char ASCII question & `on --no-rules` all stay <= 9,000 B total
        huge_kr = "가" * 3000
        r_kr = self.rgraph("brief", huge_kr)
        self.assertEqual(r_kr.returncode, 0, r_kr.stderr)
        self.assertLessEqual(len(r_kr.stdout.encode("utf-8")), 9000)

        self.rgraph("add", "question", "huge-q", "--title", "초장문 질문", "--text", "x" * 10000, "--under", "root-q")
        r_huge = self.rgraph("brief", "huge-q")
        self.assertEqual(r_huge.returncode, 0, r_huge.stderr)
        self.assertLessEqual(len(r_huge.stdout.encode("utf-8")), 9000)

        r_on_nr = self.rgraph("on", "--no-rules", "huge-q", session=SID)
        self.assertEqual(r_on_nr.returncode, 0, r_on_nr.stderr)
        self.assertLessEqual(len(r_on_nr.stdout.encode("utf-8")), 9000)

    def test_cli_amnesia_hints_point_to_exact_commands(self):
        cases = [
            (("edit", "data-q"), "rgraph set"),
            (("link", "c1", "w1"), "--supported-by"),
            (("search", "winter"), "rgraph find"),
            (("outcome", "fetch-more-stations", "done", "--status", "done"), "--done"),
            (("outcome", "fetch-more-stations", "--text", "hello"), "위치 인자"),
            (("add", "work", "--id", "w-x", "--text", "x"), "위치 인자"),
            (("add", "work", "w-x", "--parent", "data-q", "--text", "x"), "--under"),
            (("position", "data-q", "--text", "new stance"), "--hold"),
        ]
        for args, expected in cases:
            r = self.rgraph(*args)
            self.assertEqual(r.returncode, 2, args)
            self.assertIn(expected, r.stderr, (args, r.stderr))

    def test_apply_atomic_batch_rollback_idempotency_and_expect_hash(self):
        self.turn_on(SID, "data-q")
        # 1. `--schema` prints JSON schema and example
        sc = self.rgraph("apply", "--schema")
        self.assertEqual(sc.returncode, 0, sc.stderr)
        self.assertIn("outcome_amend", sc.stdout)
        self.assertIn("request_id", sc.stdout)

        # 2. Rollback: valid op[0] + failing op[1] leaves graph 100% unchanged
        before = Path(self.graph).read_text(encoding="utf-8")
        bad_payload = {
            "ops": [
                {"op": "add", "kind": "claim", "id": "atomic-c", "title": "원자 주장", "text": "원자 테스트.", "under": "data-q"},
                {"op": "outcome", "work": "nonexistent-work", "text": "실패 유발."},
            ]
        }
        r_fail = self.rgraph("apply", stdin=json.dumps(bad_payload), session=SID)
        self.assertEqual(r_fail.returncode, 1)
        self.assertIn("ops[1].work", r_fail.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)

        # 3. `--dry-run` validates without modifying disk
        fp = hashlib.sha1(Path(self.graph).read_bytes()).hexdigest()[:12]
        good_payload = {
            "request_id": "wave-42-finish",
            "expect_hash": fp,
            "ops": [
                {"op": "add", "kind": "claim", "id": "batch-c", "title": "일괄 주장", "text": "북부 관측소가 효과적이다.", "under": "data-q"},
                {"op": "outcome", "work": "fetch-more-stations", "text": "북부 50개 추가 후 오차 0.8도.", "done": True, "supports": ["batch-c"]},
                {"op": "set", "id": "batch-c", "status": "supported"},
                {"op": "position", "question": "data-q", "hold": True},
            ],
        }
        r_dry = self.rgraph("apply", "--dry-run", stdin=json.dumps(good_payload), session=SID)
        self.assertEqual(r_dry.returncode, 0, r_dry.stderr)
        self.assertNotIn("[saved]", r_dry.stdout)
        self.assertIn("dry-run 통과", r_dry.stdout)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)

        # 4. Real apply commits all 4 ops atomically
        r_ok = self.rgraph("apply", stdin=json.dumps(good_payload), session=SID)
        self.assertEqual(r_ok.returncode, 0, r_ok.stderr)
        self.assertIn("[saved]", r_ok.stdout)
        self.assertIn("추가함: Claim `batch-c`", r_ok.stdout)
        self.assertIn("outcome 추가함: `fetch-more-stations` [done]", r_ok.stdout)
        self.assertIn("position 유지 확인함: `data-q`", r_ok.stdout)
        after = Path(self.graph).read_text(encoding="utf-8")
        self.assertNotEqual(after, before)

        # 5. Re-running with same `request_id` is idempotent (0 mutations)
        r_dup = self.rgraph("apply", stdin=json.dumps(good_payload), session=SID)
        self.assertEqual(r_dup.returncode, 0, r_dup.stderr)
        self.assertNotIn("[saved]", r_dup.stdout)
        self.assertIn("중복 실행 생략", r_dup.stdout)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), after)

        # 6. Stale `expect_hash` with a fresh `request_id` is rejected
        stale_payload = {**good_payload, "request_id": "wave-43", "expect_hash": fp}
        r_stale = self.rgraph("apply", stdin=json.dumps(stale_payload), session=SID)
        self.assertEqual(r_stale.returncode, 1)
        self.assertIn("바뀌었습니다", r_stale.stderr)

    def test_mcp_stdio_server_tools_and_isolation(self):
        # Send JSON-RPC 2.0 sequence over stdin to `rgraph mcp`
        requests = [
            {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2024-11-05"}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 2, "method": "ping"},
            {"jsonrpc": "2.0", "id": 3, "method": "tools/list"},
            # Missing `graph`/`project_dir` MUST be refused (no startup-CWD guessing!)
            {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "rgraph_brief", "arguments": {}}},
            # Valid `rgraph_brief` with explicit `graph`
            {"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {
                "name": "rgraph_brief", "arguments": {"graph": self.graph, "question": "data-q"},
            }},
            # Valid `rgraph_find` with `project_dir`
            {"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {
                "name": "rgraph_find", "arguments": {"project_dir": str(self.project), "query": "stations", "json": True},
            }},
            # Valid `rgraph_apply` with explicit `graph` + `request_id`
            {"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {
                "name": "rgraph_apply",
                "arguments": {
                    "graph": self.graph,
                    "request_id": "mcp-req-1",
                    "ops": [
                        {"op": "outcome", "work": "fetch-more-stations", "text": "MCP를 통해 원자 기록 검증.", "done": True},
                    ],
                },
            }},
        ]
        stdin_blob = "\n".join(json.dumps(req, ensure_ascii=False) for req in requests) + "\n"
        r = self.rgraph("mcp", stdin=stdin_blob)
        self.assertEqual(r.returncode, 0, r.stderr)
        resps = {obj["id"]: obj for obj in (json.loads(line) for line in r.stdout.splitlines() if line.strip())}
        self.assertEqual(set(resps), {1, 2, 3, 4, 5, 6, 7})  # notification emitted no response
        self.assertEqual(resps[1]["result"]["serverInfo"]["name"], "rgraph")
        tool_names = [t["name"] for t in resps[3]["result"]["tools"]]
        self.assertEqual(tool_names, ["rgraph_brief", "rgraph_find", "rgraph_apply"])
        self.assertTrue(resps[4]["result"]["isError"])
        self.assertIn("명시해야 합니다", resps[4]["result"]["content"][0]["text"])
        self.assertFalse(resps[5]["result"]["isError"])
        self.assertIn("## 질문 `data-q`", resps[5]["result"]["content"][0]["text"])
        self.assertFalse(resps[6]["result"]["isError"])
        found_json = json.loads(resps[6]["result"]["content"][0]["text"])
        self.assertGreaterEqual(found_json["total"], 1)
        self.assertFalse(resps[7]["result"]["isError"])
        self.assertIn("outcome 추가함: `fetch-more-stations` [done]", resps[7]["result"]["content"][0]["text"])

    def test_astra_r1_verification_regressions(self):
        # 1. MCP strict types (`dry_run` non-bool), relative paths, mutually exclusive graph+project_dir, jsonrpc != "2.0"
        before_mcp = Path(self.graph).read_text(encoding="utf-8")
        bad_reqs = [
            {"jsonrpc": "1.0", "id": 10, "method": "ping"},
            {"jsonrpc": "2.0", "id": 11, "method": "tools/call", "params": {
                "name": "rgraph_apply",
                "arguments": {"graph": self.graph, "dry_run": "true",
                              "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "must not write"}]},
            }},
            {"jsonrpc": "2.0", "id": 12, "method": "tools/call", "params": {
                "name": "rgraph_apply",
                "arguments": {"graph": self.graph, "dry_run": 1,
                              "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "must not write"}]},
            }},
            {"jsonrpc": "2.0", "id": 13, "method": "tools/call", "params": {
                "name": "rgraph_apply",
                "arguments": {"graph": self.graph, "dry_run": None,
                              "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "must not write"}]},
            }},
            {"jsonrpc": "2.0", "id": 14, "method": "tools/call", "params": {
                "name": "rgraph_apply",
                "arguments": {"project_dir": ".",
                              "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "must not write"}]},
            }},
            {"jsonrpc": "2.0", "id": 15, "method": "tools/call", "params": {
                "name": "rgraph_apply",
                "arguments": {"graph": "research/graph.jsonl",
                              "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "must not write"}]},
            }},
            {"jsonrpc": "2.0", "id": 16, "method": "tools/call", "params": {
                "name": "rgraph_brief",
                "arguments": {"graph": self.graph, "project_dir": str(self.project)},
            }},
        ]
        r_mcp = self.rgraph("mcp", stdin="\n".join(json.dumps(x) for x in bad_reqs) + "\n")
        self.assertEqual(r_mcp.returncode, 0, r_mcp.stderr)
        rm = {o["id"]: o for o in (json.loads(l) for l in r_mcp.stdout.splitlines() if l.strip())}
        self.assertEqual(rm[10]["error"]["code"], -32600)
        for rid in (11, 12, 13, 14, 15, 16):
            self.assertTrue(rm[rid]["result"]["isError"], (rid, rm[rid]))
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before_mcp)

        # 2. `request_id` scoped per canonical graph + rejects payload mismatch + fails closed if applied.jsonl unwritable
        draft_same_dir = Path(self.graph).parent / "graph.draft.jsonl"
        draft_same_dir.write_text(before_mcp, encoding="utf-8")
        op_a = {"request_id": "shared-req-1", "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "Draft outcome."}]}
        self.assertEqual(self.rgraph("apply", "--graph", str(draft_same_dir), stdin=json.dumps(op_a)).returncode, 0)
        # Same request_id on main graph in same dir MUST apply (not be blocked by draft's entry!)
        r_main = self.rgraph("apply", stdin=json.dumps(op_a))
        self.assertEqual(r_main.returncode, 0, r_main.stderr)
        self.assertIn("outcome 추가함", r_main.stdout)
        # Reusing same request_id on main graph with DIFFERENT payload MUST fail
        op_diff = {"request_id": "shared-req-1", "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "Different."}]}
        r_diff = self.rgraph("apply", stdin=json.dumps(op_diff))
        self.assertEqual(r_diff.returncode, 1)
        self.assertIn("다른 연산 본문", r_diff.stderr)

        # Unwritable applied.jsonl fails closed with 0 graph mutations
        applied_p = Path(self.graph).parent / ".graph" / "applied.jsonl"
        before_ro = Path(self.graph).read_text(encoding="utf-8")
        applied_p.chmod(0o444)
        try:
            r_ro = self.rgraph("apply", stdin=json.dumps({
                "request_id": "unwritable-req",
                "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "Must fail closed."}],
            }))
            self.assertEqual(r_ro.returncode, 1)
            self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before_ro)
        finally:
            applied_p.chmod(0o644)

        # 3. `apply` strict field validation + `--dry-run` does NOT consume T3 session handover
        for bad_op in (
            {"ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "x", "status": "done"}]},
            {"ops": [{"op": "set", "id": "data-q", "titel": "typo"}]},
            {"ops": [{"op": "position", "question": "data-q", "hold": True, "text": "conflict"}]},
            {"ops": [{"op": "set", "id": "data-q"}]},
        ):
            rb = self.rgraph("apply", stdin=json.dumps(bad_op))
            self.assertEqual(rb.returncode, 1, bad_op)

        thread = "thread_dryrun_peek"
        k_dr = self.turn_on("claude-dr", "data-q", agent="claude", thread=thread)
        before_log_len = len(self.log(k_dr))
        r_dr = self.rgraph("apply", "--dry-run", stdin=json.dumps({
            "ops": [{"op": "position", "question": "data-q", "hold": True}],
        }), session="codex-dr", agent="codex", thread=thread)
        self.assertEqual(r_dr.returncode, 0, r_dr.stderr)
        self.assertEqual(len(self.log(k_dr)), before_log_len)

        # 4. `switch` rejects backup collision with draft/target and refuses 0-record draft
        cur_fp = hashlib.sha1(Path(self.graph).read_bytes()).hexdigest()[:12]
        r_bak_d = self.rgraph("switch", "--graph", self.graph, "--expect-hash", cur_fp,
                              "--backup", str(draft_same_dir), str(draft_same_dir))
        self.assertEqual(r_bak_d.returncode, 1)
        self.assertTrue(draft_same_dir.is_file())
        r_bak_t = self.rgraph("switch", "--graph", self.graph, "--expect-hash", cur_fp,
                              "--backup", self.graph, str(draft_same_dir))
        self.assertEqual(r_bak_t.returncode, 1)
        empty_draft = Path(self.graph).parent / "empty.draft.jsonl"
        empty_draft.write_text('{"schema":"research-graph/v3","project":"empty"}\n', encoding="utf-8")
        r_empty = self.rgraph("switch", "--graph", self.graph, "--expect-hash", cur_fp, str(empty_draft))
        self.assertEqual(r_empty.returncode, 1)
        self.assertIn("0건", r_empty.stderr)

        # 5. Numeric-only outcome ID `"1"` and `"latest"` fail check; `--amend 1` always targets index 1
        p_num = self.tmp / "num_oid.jsonl"
        p_num.write_text(
            '{"schema":"research-graph/v3","project":"num"}\n'
            '{"id":"q1","kind":"Question","text":"Q?","status":"open","at":"2026-12-01","positions":[{"at":"2026-12-01","text":"Legacy pos."}]}\n'
            '{"id":"w1","kind":"Work","text":"W","status":"done","at":"2026-12-01","under":"q1","outcomes":['
            '{"id":"o1","at":"2026-12-01","text":"First."},{"id":"1","at":"2026-12-01","ts":"2026-12-01T10:00:00.000000+00:00","text":"Second."}]}\n',
            encoding="utf-8",
        )
        r_chk_num = run("--graph", p_num, "check")
        self.assertEqual(r_chk_num.returncode, 1)
        self.assertIn("숫자 전용", r_chk_num.stdout)
        # Same-day legacy position (no ts) + new outcome with ts shows ambiguity notice in `brief`
        r_br_amb = run("--graph", p_num, "brief", "q1")
        self.assertIn("같은 날 선후 미확정", r_br_amb.stdout)

        # 6. `find` JSON `under` on sub-Question is parent ID (not null), and text header matches rendered count
        f_sub = json.loads(self.rgraph("find", "data-q", "--kind", "question", "--json").stdout)
        dq = next(x for x in f_sub["results"] if x["id"] == "data-q")
        self.assertEqual(dq["under"], "root-q")

        for i in range(35):
            self.rgraph("add", "claim", f"find-crowd-{i:02d}", "--title", f"검색 밀집 주장 {i:02d}",
                        "--text", "긴 검색 본문 텍스트가 여러 줄을 차지하여 9KB 예산에서 일부 항목이 잘리도록 합니다. " * 2,
                        "--under", "data-q", "--status", "supported")
        r_f_txt = self.rgraph("find", "검색", "--limit", "40")
        self.assertEqual(r_f_txt.returncode, 0, r_f_txt.stderr)
        import re
        m_cnt = re.search(r"검색 결과 (\d+)건 중 (\d+)건 표시", r_f_txt.stdout)
        self.assertIsNotNone(m_cnt, r_f_txt.stdout)
        bullets = [l for l in r_f_txt.stdout.splitlines() if l.startswith("- [")]
        self.assertEqual(len(bullets), int(m_cnt.group(2)))

        # 7. `off --graph A` turns off A while leaving B active
        g_b = self.project / "other_proj" / "graph.jsonl"
        g_b.parent.mkdir(parents=True)
        g_b.write_text(
            '{"schema":"research-graph/v3","project":"b"}\n'
            '{"id":"bq","kind":"Question","text":"B?","status":"open","at":"2026-12-01"}\n',
            encoding="utf-8",
        )
        sid_ab = "dddddddd-0000-4000-8000-000000000004"
        self.assertEqual(self.rgraph("on", "--graph", self.graph, "data-q", session=sid_ab).returncode, 0)
        import time
        time.sleep(0.02)
        self.assertEqual(self.rgraph("on", "--graph", str(g_b), "bq", session=sid_ab).returncode, 0)
        self.assertEqual(self.rgraph("off", "--graph", self.graph, session=sid_ab).returncode, 0)
        self.assertEqual(self.mode(key(sid_ab)), "off")
        w_b = json.loads(self.rgraph("where", "--json", "--graph", str(g_b), session=sid_ab).stdout)
        self.assertEqual(w_b["session"]["mode"], "on")

        # 8. Cross-directory `switch` blocks while draft's `.graph/lock` is held exclusively
        import fcntl
        import threading
        xdir = self.tmp / "xdraft"
        xdir.mkdir()
        xdraft = xdir / "graph.draft.jsonl"
        xdraft.write_text(before_mcp, encoding="utf-8")
        xlock_path = xdir / ".graph" / "lock"
        xlock_path.parent.mkdir(parents=True, exist_ok=True)
        xtarget = self.tmp / "xtarget" / "graph.jsonl"
        lock_fh = open(xlock_path, "w")
        fcntl.flock(lock_fh.fileno(), fcntl.LOCK_EX)
        released_at = [0.0]
        finished_at = [0.0]
        res_box = [None]
        def _run_switch():
            res_box[0] = self.rgraph("switch", "--graph", str(xtarget), "--expect-hash", "none", str(xdraft))
            finished_at[0] = time.monotonic()
        t = threading.Thread(target=_run_switch)
        t.start()
        time.sleep(0.15)
        released_at[0] = time.monotonic()
        fcntl.flock(lock_fh.fileno(), fcntl.LOCK_UN)
        lock_fh.close()
        t.join(timeout=10)
        self.assertIsNotNone(res_box[0])
        self.assertEqual(res_box[0].returncode, 0, res_box[0].stderr)
        self.assertGreaterEqual(finished_at[0], released_at[0])

        # 9. Budget-trimmed multi-branch `brief` omitted refs point to `rgraph find --kind work`, never only `scope b`
        p_mb = self.tmp / "multi_branch_refs.jsonl"
        rows = [
            {"schema": "research-graph/v3", "project": "mb-refs"},
            {"id": "root", "kind": "Question", "title": "루트", "text": "루트?", "status": "open", "at": "2026-12-01"},
            {"id": "qa", "kind": "Question", "title": "분기 A", "text": "A?", "status": "open", "at": "2026-12-10", "under": "root"},
            {"id": "qb", "kind": "Question", "title": "분기 B", "text": "B?", "status": "open", "at": "2026-12-05", "under": "root"},
            {"id": "wa", "kind": "Work", "title": "작업 A", "text": "A 실행.", "status": "running", "at": "2026-12-10", "under": "qa",
             "ref": [f"runs/branch_a/very_long_artifact_report_path_number_{i}_with_padding_{'x'*40}.json" for i in range(5)]},
            {"id": "wb", "kind": "Work", "title": "작업 B", "text": "B 실행.", "status": "done", "at": "2026-12-05", "under": "qb",
             "outcomes": [{"at": "2026-12-05", "text": "B 완료."}], "ref": ["runs/branch_b/only_b.json"]},
        ]
        for i in range(15):
            rows.append({"id": f"pad-q-{i}", "kind": "Question", "title": f"긴 분기 {i}", "text": "여백 소비용 긴 질문 문장입니다 " * 3,
                         "status": "open", "at": "2026-12-02", "under": "root"})
        for i in range(6):
            rows.append({"id": f"pad-d-{i}", "kind": "Decision", "title": f"긴 대기 결정 {i}",
                         "text": "여백 소비용 긴 대기 결정 문장입니다 " * 3, "status": "pending",
                         "at": "2026-12-10", "under": "qa", "by": "user"})
            rows.append({"id": f"pad-w-{i}", "kind": "Work", "title": f"긴 진행 작업 {i}",
                         "text": "여백 소비용 긴 진행 작업 문장입니다 " * 3, "status": "running",
                         "at": "2026-12-10", "under": "qa", "need": "필요성 설명 " * 4, "expect": "기대치 설명 " * 4,
                         "outcomes": [{"at": "2026-12-10", "text": "여백 소비용 긴 결과 문장으로 예산을 충분히 채웁니다. " * 3}]})
            rows.append({"id": f"pad-m-{i}", "kind": "Decision", "title": f"긴 확정 결정 {i}",
                         "text": "여백 소비용 긴 확정 결정 문장입니다 " * 3, "status": "made",
                         "at": "2026-12-10", "under": "qa", "by": "user", "why": "긴 근거 설명 " * 5})
        p_mb.write_text("\n".join(json.dumps(x, ensure_ascii=False) for x in rows) + "\n", encoding="utf-8")
        r_mb = run("--graph", p_mb, "brief")
        self.assertEqual(r_mb.returncode, 0, r_mb.stderr)
        # Budget forces `fit()` to drop refs from BOTH `qa` and `qb` -> follow-up must widen to `rgraph find --kind work`!
        self.assertIn("rgraph find --kind work", r_mb.stdout)
        self.assertNotIn("개 더 — rgraph scope qb", r_mb.stdout)
        self.assertNotIn("핵심 참조 파일 (ref) 6개 — rgraph scope qb", r_mb.stdout)

    def test_astra_r2_verification_regressions(self):
        import os
        import shutil
        import subprocess
        import sys
        import time

        # 1. Corrupt or missing-payload_hash `applied.jsonl` fails closed (0 graph mutations)
        applied_log = Path(self.graph).parent / ".graph" / "applied.jsonl"
        applied_log.parent.mkdir(parents=True, exist_ok=True)
        before_corrupt = Path(self.graph).read_text(encoding="utf-8")
        applied_log.write_text("{not valid json\n", encoding="utf-8")
        r_bad_log = run(
            "--graph", self.graph, "apply",
            stdin=json.dumps({
                "request_id": "req-corrupt-1",
                "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "Should fail closed."}],
            }),
        )
        self.assertNotEqual(r_bad_log.returncode, 0)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before_corrupt)

        # Missing `payload_hash` must also fail closed (never silently skip a different payload!)
        real_graph = str(Path(self.graph).resolve())
        applied_log.write_text(
            json.dumps({"request_id": "req-missing-ph", "graph": real_graph, "summary": "old"}) + "\n",
            encoding="utf-8",
        )
        r_no_ph = run(
            "--graph", self.graph, "apply",
            stdin=json.dumps({
                "request_id": "req-missing-ph",
                "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "Different payload."}],
            }),
        )
        self.assertNotEqual(r_no_ph.returncode, 0)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before_corrupt)
        applied_log.unlink()

        # 2. Append-only `applied.jsonl` (UF_APPEND on macOS + missing trailing newline) preserves idempotency
        applied_log.write_text(
            json.dumps({
                "t": "2026-12-01T00:00:00Z",
                "graph": real_graph,
                "request_id": "req-preexisting",
                "payload_hash": "0123456789abcdef",
                "hash": "0123456789ab",
                "summary": "seed",
            }),  # intentionally NO trailing newline
            encoding="utf-8",
        )
        chflags_bin = shutil.which("chflags") if sys.platform == "darwin" else None
        uappend_set = False
        try:
            if chflags_bin:
                uappend_set = subprocess.run([chflags_bin, "uappend", str(applied_log)]).returncode == 0
            req_uappend = json.dumps({
                "request_id": "req-uappend-1",
                "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "Append-only safe outcome."}],
            })
            r_ua1 = run("--graph", self.graph, "apply", stdin=req_uappend)
            self.assertEqual(r_ua1.returncode, 0, r_ua1.stderr)
            r_ua2 = run("--graph", self.graph, "apply", stdin=req_uappend)
            self.assertEqual(r_ua2.returncode, 0, r_ua2.stderr)
            self.assertIn("이미 적용된 요청", r_ua2.stdout)
            recs_ua = {
                r["id"]: r
                for r in (json.loads(line) for line in Path(self.graph).read_text(encoding="utf-8").splitlines() if line.strip())
                if "id" in r
            }
            ua_matches = [o for o in recs_ua["fetch-more-stations"]["outcomes"] if o["text"] == "Append-only safe outcome."]
            self.assertEqual(len(ua_matches), 1)
        finally:
            if chflags_bin and uappend_set:
                subprocess.run([chflags_bin, "nouappend", str(applied_log)])

        # 3. `switch` hard-link collisions on `--backup` and `draft` are rejected without zeroing or clobbering
        hl_dir = self.tmp / "hardlink_switch"
        hl_dir.mkdir()
        hl_target = hl_dir / "graph.jsonl"
        hl_draft = hl_dir / "graph.draft.jsonl"
        hl_content = Path(self.graph).read_text(encoding="utf-8")
        hl_target.write_text(hl_content, encoding="utf-8")
        hl_draft.write_text(hl_content, encoding="utf-8")
        hl_hash = hashlib.sha1(hl_target.read_bytes()).hexdigest()[:12]
        hl_bak_target = hl_dir / "bak_target.jsonl"
        hl_bak_draft = hl_dir / "bak_draft.jsonl"
        os.link(hl_target, hl_bak_target)
        os.link(hl_draft, hl_bak_draft)
        r_hl1 = run("switch", "--graph", hl_target, "--expect-hash", hl_hash, "--backup", hl_bak_target, hl_draft)
        self.assertNotEqual(r_hl1.returncode, 0)
        self.assertEqual(hl_target.read_text(encoding="utf-8"), hl_content)
        self.assertEqual(hl_bak_target.read_text(encoding="utf-8"), hl_content)
        r_hl2 = run("switch", "--graph", hl_target, "--expect-hash", hl_hash, "--keep-draft", "--backup", hl_bak_draft, hl_draft)
        self.assertNotEqual(r_hl2.returncode, 0)
        self.assertEqual(hl_draft.read_text(encoding="utf-8"), hl_content)
        hl_same = hl_dir / "draft_hardlink_to_target.jsonl"
        os.link(hl_target, hl_same)
        r_hl3 = run("switch", "--graph", hl_target, "--expect-hash", hl_hash, hl_same)
        self.assertNotEqual(r_hl3.returncode, 0)

        # 4. `switch` with symlink-shared `.graph` (existing AND dangling) never self-deadlocks
        sym_a = self.tmp / "sym_a"
        sym_b = self.tmp / "sym_b"
        sym_a.mkdir()
        sym_b.mkdir()
        # Dangling symlink first (`sym_a/.graph` does not exist yet!)
        os.symlink(sym_a / ".graph", sym_b / ".graph")
        sym_target = sym_a / "graph.jsonl"
        sym_draft = sym_b / "graph.draft.jsonl"
        sym_draft.write_text(hl_content, encoding="utf-8")
        r_sym1 = run("switch", "--graph", sym_target, "--expect-hash", "none", sym_draft)
        self.assertEqual(r_sym1.returncode, 0, r_sym1.stderr)
        # Existing symlink case (second switch while both `.graph` point to same existing folder)
        sym_draft2 = sym_b / "graph.draft2.jsonl"
        sym_draft2.write_text(hl_content, encoding="utf-8")
        sym_hash = hashlib.sha1(sym_target.read_bytes()).hexdigest()[:12]
        r_sym2 = run("switch", "--graph", sym_target, "--expect-hash", sym_hash, str(sym_draft2))
        self.assertEqual(r_sym2.returncode, 0, r_sym2.stderr)

        # 5. Partial `--hold --covers w#o2` keeps uncovered `o3` in `검토 대기 결과` (and stale if newer day)
        p_cov = self.tmp / "partial_hold.jsonl"
        p_cov.write_text(
            '{"schema":"research-graph/v3","project":"partial"}\n'
            '{"id":"q1","kind":"Question","title":"질문","text":"질문?","status":"open","at":"2026-12-01"}\n'
            '{"id":"w1","kind":"Work","title":"실험","text":"실험.","status":"running","at":"2026-12-01","under":"q1"}\n',
            encoding="utf-8",
        )
        self.assertEqual(run("--graph", p_cov, "position", "q1", "초기 입장.", "--at", "2026-12-10").returncode, 0)
        time.sleep(0.02)
        self.assertEqual(run("--graph", p_cov, "outcome", "w1", "결과 A.", "--at", "2026-12-11").returncode, 0)
        time.sleep(0.02)
        self.assertEqual(run("--graph", p_cov, "outcome", "w1", "결과 B.", "--at", "2026-12-11").returncode, 0)
        # Hold covering ONLY w1#o1 -> w1#o2 must remain unreviewed AND stale!
        r_hold_part = run("--graph", p_cov, "position", "q1", "--hold", "--covers", "w1#o1", "--at", "2026-12-11")
        self.assertEqual(r_hold_part.returncode, 0, r_hold_part.stderr)
        br_part = run("--graph", p_cov, "brief", "q1")
        self.assertEqual(br_part.returncode, 0, br_part.stderr)
        self.assertIn("검토 대기 결과", br_part.stdout)
        self.assertIn("w1#o2", br_part.stdout)
        self.assertNotIn("w1#o1", br_part.stdout)
        chk_part = run("--graph", p_cov, "check")
        self.assertIn("최신 결과(2026-12-11)가 현재 입장(2026-12-10)보다 새로워 position 갱신 필요", chk_part.stdout)
        # Now cover w1#o2 as well -> both cleared!
        self.assertEqual(run("--graph", p_cov, "position", "q1", "--hold", "--covers", "w1#o2", "--at", "2026-12-11").returncode, 0)
        br_done = run("--graph", p_cov, "brief", "q1")
        self.assertNotIn("검토 대기 결과", br_done.stdout)
        self.assertNotIn("position 갱신 필요", run("--graph", p_cov, "check").stdout)

        # Same-day partial `--hold --covers`: two same-day outcomes after position; holding only o3 keeps o4 pending
        self.assertEqual(run("--graph", p_cov, "position", "q1", "동일 날짜 입장.", "--at", "2026-12-12").returncode, 0)
        time.sleep(0.02)
        self.assertEqual(run("--graph", p_cov, "outcome", "w1", "동일 날짜 결과 1.", "--at", "2026-12-12").returncode, 0)
        time.sleep(0.02)
        self.assertEqual(run("--graph", p_cov, "outcome", "w1", "동일 날짜 결과 2.", "--at", "2026-12-12").returncode, 0)
        self.assertEqual(run("--graph", p_cov, "position", "q1", "--hold", "--covers", "w1#o3", "--at", "2026-12-12").returncode, 0)
        br_same = run("--graph", p_cov, "brief", "q1")
        self.assertIn("검토 대기 결과", br_same.stdout)
        self.assertIn("w1#o4", br_same.stdout)
        self.assertNotIn("w1#o3", br_same.stdout)

        # 6. `off --graph <nonexistent-or-sibling-in-same-dir>` does NOT turn off active `graph.jsonl`
        sid_iso = "eeeeeeee-0000-4000-8000-000000000005"
        self.assertEqual(self.rgraph("on", "--graph", self.graph, "data-q", session=sid_iso).returncode, 0)
        nonexistent_sibling = Path(self.graph).parent / "does-not-exist.jsonl"
        r_off_ne = self.rgraph("off", "--graph", str(nonexistent_sibling), session=sid_iso)
        self.assertEqual(r_off_ne.returncode, 0)
        self.assertIn("연구 모드가 아닙니다", r_off_ne.stdout)
        self.assertEqual(self.mode(key(sid_iso)), "on")
        other_sibling = Path(self.graph).parent / "sibling.jsonl"
        other_sibling.write_text(
            '{"schema":"research-graph/v3","project":"sib"}\n'
            '{"id":"sq","kind":"Question","text":"Sib?","status":"open","at":"2026-12-01"}\n',
            encoding="utf-8",
        )
        r_off_sib = self.rgraph("off", "--graph", str(other_sibling), session=sid_iso)
        self.assertEqual(r_off_sib.returncode, 0)
        self.assertIn("연구 모드가 아닙니다", r_off_sib.stdout)
        self.assertEqual(self.mode(key(sid_iso)), "on")
        # Turning off the actual graph succeeds
        self.assertEqual(self.rgraph("off", "--graph", self.graph, session=sid_iso).returncode, 0)
        self.assertEqual(self.mode(key(sid_iso)), "off")

        # 7. MCP strict JSON-RPC `id` validation (`id: {}`, `id: []`, `id: null`) + `limit: null` rejection
        before_mcp_r2 = Path(self.graph).read_text(encoding="utf-8")
        mcp_r2_reqs = [
            {
                "jsonrpc": "2.0", "id": {}, "method": "tools/call",
                "params": {"name": "rgraph_apply", "arguments": {
                    "graph": self.graph,
                    "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "Must never write with object id."}],
                }},
            },
            {
                "jsonrpc": "2.0", "id": [], "method": "tools/call",
                "params": {"name": "rgraph_apply", "arguments": {
                    "graph": self.graph,
                    "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "Must never write with array id."}],
                }},
            },
            {
                "jsonrpc": "2.0", "id": None, "method": "tools/call",
                "params": {"name": "rgraph_apply", "arguments": {
                    "graph": self.graph,
                    "ops": [{"op": "outcome", "work": "fetch-more-stations", "text": "Must never write with null id."}],
                }},
            },
            {
                "jsonrpc": "2.0", "id": 91, "method": "tools/call",
                "params": {"name": "rgraph_find", "arguments": {"graph": self.graph, "limit": None}},
            },
        ]
        r_mcp_r2 = run("mcp", stdin="\n".join(json.dumps(x) for x in mcp_r2_reqs) + "\n")
        self.assertEqual(r_mcp_r2.returncode, 0, r_mcp_r2.stderr)
        mcp_r2_resps = [json.loads(line) for line in r_mcp_r2.stdout.splitlines() if line.strip()]
        self.assertEqual(len(mcp_r2_resps), 4)
        for bad_resp in mcp_r2_resps[:3]:
            self.assertIsNone(bad_resp["id"])
            self.assertEqual(bad_resp["error"]["code"], -32600)
        self.assertTrue(mcp_r2_resps[3]["result"]["isError"])
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before_mcp_r2)

        # 8. Empty `set` bypass (`title: null`, `text: ""`, `ref: []` alone) all rejected with 0 mutations
        for bad_set in (
            {"op": "set", "id": "fetch-more-stations", "title": None},
            {"op": "set", "id": "fetch-more-stations", "text": ""},
            {"op": "set", "id": "fetch-more-stations", "ref": []},
        ):
            r_bset = run("--graph", self.graph, "apply", stdin=json.dumps({"ops": [bad_set]}))
            self.assertNotEqual(r_bset.returncode, 0, f"should reject {bad_set}")
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before_mcp_r2)

        # 9. `apply --dry-run` creates NO `.graph/` directory and works inside a read-only (0555) directory
        ro_dir = self.tmp / "ro_dry_run"
        ro_dir.mkdir()
        ro_graph = ro_dir / "graph.jsonl"
        ro_graph.write_text(
            '{"schema":"research-graph/v3","project":"ro"}\n'
            '{"id":"rq","kind":"Question","title":"RO","text":"RO?","status":"open","at":"2026-12-01"}\n'
            '{"id":"rw","kind":"Work","title":"RW","text":"RW.","status":"planned","at":"2026-12-01","under":"rq"}\n',
            encoding="utf-8",
        )
        os.chmod(ro_dir, 0o555)
        try:
            r_ro = run(
                "--graph", ro_graph, "apply", "--dry-run",
                stdin=json.dumps({"ops": [{"op": "outcome", "work": "rw", "text": "Dry run in RO dir.", "done": True}]}),
            )
            self.assertEqual(r_ro.returncode, 0, r_ro.stderr)
            self.assertIn("dry-run 통과", r_ro.stdout)
            self.assertFalse((ro_dir / ".graph").exists())
        finally:
            os.chmod(ro_dir, 0o755)

    def test_astra_r3_verification_regressions(self):
        import os
        import resource
        import shutil
        import signal
        import subprocess
        import sys
        from util import RGRAPH, clean_env

        # 1a. True EFBIG during `append_applied_entry` (tmp_graph < RLIMIT_FSIZE < applied.jsonl entry):
        #     fails on applied.jsonl, cleans up tmp, leaves graph.jsonl with 0 mutations; retry applies ONCE.
        deep_dir = self.tmp / ("fsize_sub_" * 18)
        deep_dir.mkdir(parents=True)
        deep_graph = deep_dir / "graph.jsonl"
        deep_graph.write_text(
            '{"schema":"research-graph/v3","project":"f"}\n'
            '{"id":"q1","kind":"Question","text":"Q?","status":"open","at":"2026-12-01"}\n'
            '{"id":"w1","kind":"Work","text":"W.","status":"running","at":"2026-12-01","under":"q1"}\n',
            encoding="utf-8",
        )
        before_deep = deep_graph.read_text(encoding="utf-8")
        req_efbig = json.dumps({
            "request_id": "req-efbig-1",
            "ops": [{"op": "outcome", "work": "w1", "text": "Ok."}],
        })
        env_fsize = clean_env()
        env_fsize["RGRAPH_HOME"] = str(self.home)

        def _limit_380():
            signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
            resource.setrlimit(resource.RLIMIT_FSIZE, (380, 380))

        r_efbig = subprocess.run(
            [str(RGRAPH), "--graph", str(deep_graph), "apply"],
            input=req_efbig,
            text=True,
            capture_output=True,
            env=env_fsize,
            preexec_fn=_limit_380,
        )
        self.assertNotEqual(r_efbig.returncode, 0)
        self.assertIn("applied.jsonl", r_efbig.stderr)
        self.assertEqual(deep_graph.read_text(encoding="utf-8"), before_deep)
        # No stray temp files left behind
        self.assertEqual(sorted(p.name for p in deep_dir.iterdir()), [".graph", "graph.jsonl"])
        # Retry after lifting RLIMIT_FSIZE -> applies ONCE, then duplicate skipped
        r_efbig_ok1 = run("--graph", deep_graph, "apply", stdin=req_efbig)
        self.assertEqual(r_efbig_ok1.returncode, 0, r_efbig_ok1.stderr)
        r_efbig_ok2 = run("--graph", deep_graph, "apply", stdin=req_efbig)
        self.assertEqual(r_efbig_ok2.returncode, 0, r_efbig_ok2.stderr)
        self.assertIn("이미 적용된 요청", r_efbig_ok2.stdout)
        recs_deep = {
            r["id"]: r
            for r in (json.loads(line) for line in deep_graph.read_text(encoding="utf-8").splitlines() if line.strip())
            if "id" in r
        }
        self.assertEqual(len(recs_deep["w1"]["outcomes"]), 1)

        # 1b. Exact Astra R3 4095-byte no-newline UF_APPEND log + RLIMIT_FSIZE=4096 AND rename-failure rollback:
        #     single-write append + compensating abort marker guarantees 1 outcome total, NEVER 2.
        fsize_dir = self.tmp / "fsize_apply"
        fsize_dir.mkdir()
        fsize_graph = fsize_dir / "graph.jsonl"
        fsize_graph.write_text(
            '{"schema":"research-graph/v3","project":"fsize"}\n'
            '{"id":"q1","kind":"Question","title":"Q1","text":"Q1?","status":"open","at":"2026-12-01"}\n'
            '{"id":"w1","kind":"Work","title":"W1","text":"W1.","status":"running","at":"2026-12-01","under":"q1"}\n',
            encoding="utf-8",
        )
        real_fg = str(fsize_graph.resolve())
        log_p = fsize_dir / ".graph" / "applied.jsonl"
        log_p.parent.mkdir(parents=True, exist_ok=True)
        seed_lines = []
        idx = 0
        while True:
            cand = json.dumps({
                "t": "2026-12-01T00:00:00Z",
                "graph": real_fg,
                "request_id": f"seed-{idx:02d}",
                "payload_hash": "0123456789abcdef",
                "hash": "0123456789ab",
                "summary": "seed",
            }, separators=(",", ":"))
            next_len = len(("\n".join(seed_lines + [cand])).encode("utf-8"))
            if next_len >= 4095:
                break
            seed_lines.append(cand)
            idx += 1
        raw_log = "\n".join(seed_lines)
        pad_need = 4095 - len(raw_log.encode("utf-8"))
        last_obj = json.loads(seed_lines[-1])
        last_obj["summary"] += "p" * pad_need
        seed_lines[-1] = json.dumps(last_obj, separators=(",", ":"))
        raw_log = "\n".join(seed_lines)
        self.assertEqual(len(raw_log.encode("utf-8")), 4095)
        log_p.write_text(raw_log, encoding="utf-8")

        before_fsize = fsize_graph.read_text(encoding="utf-8")
        req_fsize = json.dumps({
            "request_id": "req-fsize-1",
            "ops": [{"op": "outcome", "work": "w1", "text": "Only once after EFBIG."}],
        })
        chflags_bin = shutil.which("chflags") if sys.platform == "darwin" else None
        uappend_set = False
        uchg_set = False
        try:
            if chflags_bin:
                uappend_set = subprocess.run([chflags_bin, "uappend", str(log_p)]).returncode == 0
                # Simulate rename failure on graph.jsonl while applied.jsonl is UF_APPEND -> must abort-rollback!
                uchg_set = subprocess.run([chflags_bin, "uchg", str(fsize_graph)]).returncode == 0
                if uchg_set:
                    r_ren_fail = run("--graph", fsize_graph, "apply", stdin=req_fsize)
                    self.assertNotEqual(r_ren_fail.returncode, 0)
                    self.assertEqual(fsize_graph.read_text(encoding="utf-8"), before_fsize)
                    subprocess.run([chflags_bin, "nouchg", str(fsize_graph)], check=True)
                    uchg_set = False

            def _limit_4096():
                signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
                resource.setrlimit(resource.RLIMIT_FSIZE, (4096, 4096))

            r_run1 = subprocess.run(
                [str(RGRAPH), "--graph", str(fsize_graph), "apply"],
                input=req_fsize,
                text=True,
                capture_output=True,
                env=env_fsize,
                preexec_fn=_limit_4096,
            )
            # Either succeeded atomically (if OS allowed single O_APPEND write) OR failed with 0 graph mutations:
            if r_run1.returncode != 0:
                self.assertEqual(fsize_graph.read_text(encoding="utf-8"), before_fsize)

            # Retry without RLIMIT_FSIZE -> total outcomes MUST be exactly 1 (never 2!)
            r_ok1 = run("--graph", fsize_graph, "apply", stdin=req_fsize)
            self.assertEqual(r_ok1.returncode, 0, r_ok1.stderr)
            r_ok2 = run("--graph", fsize_graph, "apply", stdin=req_fsize)
            self.assertEqual(r_ok2.returncode, 0, r_ok2.stderr)
            self.assertIn("이미 적용된 요청", r_ok2.stdout)

            recs = {
                r["id"]: r
                for r in (json.loads(line) for line in fsize_graph.read_text(encoding="utf-8").splitlines() if line.strip())
                if "id" in r
            }
            self.assertEqual(len(recs["w1"]["outcomes"]), 1)
        finally:
            if chflags_bin and uchg_set:
                subprocess.run([chflags_bin, "nouchg", str(fsize_graph)])
            if chflags_bin and uappend_set:
                subprocess.run([chflags_bin, "nouappend", str(log_p)])

        # 2. Dangling `.graph` symlinks in ALL 4 combinations of sort order & target/draft direction
        sample_graph = (
            '{"schema":"research-graph/v3","project":"dang"}\n'
            '{"id":"q1","kind":"Question","title":"Q","text":"Q?","status":"open","at":"2026-12-01"}\n'
        )
        for case_idx, (link_from, target_side, use_rel) in enumerate([
            ("a", "a", False),  # a/.graph -> b/.graph (dangling), target=a, draft=b
            ("a", "b", False),  # a/.graph -> b/.graph (dangling), target=b, draft=a
            ("b", "a", False),  # b/.graph -> a/.graph (dangling), target=a, draft=b
            ("b", "b", True),   # b/.graph -> ../a/.graph (relative dangling), target=b, draft=a
        ]):
            root = self.tmp / f"dangling_case_{case_idx}"
            da = root / "a"
            db = root / "b"
            da.mkdir(parents=True)
            db.mkdir(parents=True)
            if link_from == "a":
                os.symlink(Path("../b/.graph") if use_rel else (db / ".graph"), da / ".graph")
            else:
                os.symlink(Path("../a/.graph") if use_rel else (da / ".graph"), db / ".graph")
            tdir = da if target_side == "a" else db
            ddir = db if target_side == "a" else da
            tfile = tdir / "graph.jsonl"
            dfile = ddir / "graph.draft.jsonl"
            dfile.write_text(sample_graph, encoding="utf-8")
            r_sw = run("switch", "--graph", tfile, "--expect-hash", "none", dfile)
            self.assertEqual(r_sw.returncode, 0, f"case {case_idx} failed: {r_sw.stderr}")
            self.assertTrue(tfile.is_file())

    def test_astra_r4_verification_regressions(self):
        import resource
        import shutil
        import subprocess
        import sys
        from util import RGRAPH, clean_env

        env_clean = clean_env()
        env_clean["RGRAPH_HOME"] = str(self.home)

        # 1. R4-P2: Default SIGXFSZ (caller does NOT set SIG_IGN) -> rgraph itself ignores SIGXFSZ,
        #    exits cleanly with code 1 (not -25), leaves 0 tmp files and 0 corrupt log bytes, and retry succeeds!
        d_sig = self.tmp / ("sigxfsz_sub_" * 18)
        d_sig.mkdir(parents=True)
        g_sig = d_sig / "graph.jsonl"
        g_sig.write_text(
            '{"schema":"research-graph/v3","project":"s"}\n'
            '{"id":"q1","kind":"Question","text":"Q?","status":"open","at":"2026-12-01"}\n'
            '{"id":"w1","kind":"Work","text":"W.","status":"running","at":"2026-12-01","under":"q1"}\n',
            encoding="utf-8",
        )
        before_sig = g_sig.read_text(encoding="utf-8")
        req_sig = json.dumps({
            "request_id": "req-sigxfsz-1",
            "ops": [{"op": "outcome", "work": "w1", "text": "Ok."}],
        })

        def _limit_default_sig():
            # Intentionally DO NOT ignore SIGXFSZ!
            resource.setrlimit(resource.RLIMIT_FSIZE, (380, 380))

        r_sig = subprocess.run(
            [str(RGRAPH), "--graph", str(g_sig), "apply"],
            input=req_sig,
            text=True,
            capture_output=True,
            env=env_clean,
            preexec_fn=_limit_default_sig,
        )
        self.assertEqual(r_sig.returncode, 1, (r_sig.returncode, r_sig.stderr))
        self.assertIn("applied.jsonl", r_sig.stderr)
        self.assertEqual(g_sig.read_text(encoding="utf-8"), before_sig)
        self.assertEqual(sorted(p.name for p in d_sig.iterdir()), [".graph", "graph.jsonl"])
        self.assertEqual((d_sig / ".graph" / "applied.jsonl").stat().st_size, 0)
        # Retry without limit succeeds cleanly with 1 outcome
        r_sig_ok = run("--graph", g_sig, "apply", stdin=req_sig)
        self.assertEqual(r_sig_ok.returncode, 0, r_sig_ok.stderr)
        recs_sig = {
            r["id"]: r
            for r in (json.loads(line) for line in g_sig.read_text(encoding="utf-8").splitlines() if line.strip())
            if "id" in r
        }
        self.assertEqual(len(recs_sig["w1"]["outcomes"]), 1)

        # 2. R4-P1: Empty UF_APPEND log truncated 1 byte short of trailing `\n` (leaving complete valid
        #    `state:"pending"` JSON with 0 graph mutations) MUST NOT falsely skip retry as duplicate!
        d_exact = self.tmp / ("exact_nl_sub_" * 14)
        d_exact.mkdir(parents=True)
        g_exact = d_exact / "graph.jsonl"
        g_exact.write_text(
            '{"schema":"research-graph/v3","project":"e"}\n'
            '{"id":"q1","kind":"Question","text":"Q?","status":"open","at":"2026-12-01"}\n'
            '{"id":"w1","kind":"Work","text":"W.","status":"running","at":"2026-12-01","under":"q1"}\n',
            encoding="utf-8",
        )
        # Measure the exact pending JSON length first on an identical sibling dir, then test limit = pending_len - 1 (missing ONLY `\n`)!
        d_probe = self.tmp / ("exact_nl_prb_" * 14)
        d_probe.mkdir(parents=True)
        g_probe = d_probe / "graph.jsonl"
        g_probe.write_text(g_exact.read_text(encoding="utf-8"), encoding="utf-8")
        req_exact = json.dumps({
            "request_id": "req-exact-nl",
            "ops": [{"op": "outcome", "work": "w1", "text": "Ok."}],
        })
        self.assertEqual(run("--graph", g_probe, "apply", stdin=req_exact).returncode, 0)
        pending_line = (d_probe / ".graph" / "applied.jsonl").read_text(encoding="utf-8").splitlines()[0]
        pending_json_bytes = len(pending_line.encode("utf-8"))
        # Verify the staged graph is smaller than pending_json_bytes so stage_atomic succeeds and pending append hits EFBIG at exact `\n`!
        self.assertLess(g_probe.stat().st_size, pending_json_bytes)

        log_exact = d_exact / ".graph" / "applied.jsonl"
        log_exact.parent.mkdir(parents=True, exist_ok=True)
        log_exact.write_text("", encoding="utf-8")
        before_exact = g_exact.read_text(encoding="utf-8")
        chflags_bin = shutil.which("chflags") if sys.platform == "darwin" else None
        uappend_set = False
        try:
            if chflags_bin:
                uappend_set = subprocess.run([chflags_bin, "uappend", str(log_exact)]).returncode == 0

            def _limit_exact():
                resource.setrlimit(resource.RLIMIT_FSIZE, (pending_json_bytes, pending_json_bytes))

            r_ex_fail = subprocess.run(
                [str(RGRAPH), "--graph", str(g_exact), "apply"],
                input=req_exact,
                text=True,
                capture_output=True,
                env=env_clean,
                preexec_fn=_limit_exact,
            )
            self.assertEqual(r_ex_fail.returncode, 1, (r_ex_fail.returncode, r_ex_fail.stderr))
            self.assertEqual(g_exact.read_text(encoding="utf-8"), before_exact)
            # Pre-flight RLIMIT_FSIZE budget check rejects BEFORE writing any partial byte!
            self.assertEqual(log_exact.stat().st_size, 0)

            # Also simulate an abrupt power-loss/crash leaving an unterminated `state:"pending"` JSON line
            # with 0 graph mutations: retry MUST still apply (never falsely skip as duplicate!).
            if chflags_bin and uappend_set:
                subprocess.run([chflags_bin, "nouappend", str(log_exact)], check=True)
            injected_pending = json.loads(pending_line)
            injected_pending["graph"] = str(g_exact.resolve())
            log_exact.write_text(json.dumps(injected_pending, separators=(",", ":")), encoding="utf-8")
            if chflags_bin and uappend_set:
                subprocess.run([chflags_bin, "uappend", str(log_exact)], check=True)

            # Retry after lifting limit MUST actually apply (NOT falsely skip as duplicate!)
            r_ex_ok1 = run("--graph", g_exact, "apply", stdin=req_exact)
            self.assertEqual(r_ex_ok1.returncode, 0, r_ex_ok1.stderr)
            self.assertNotIn("이미 적용된 요청", r_ex_ok1.stdout)
            self.assertIn("outcome 추가함", r_ex_ok1.stdout)
            # Subsequent retry IS skipped as duplicate
            r_ex_ok2 = run("--graph", g_exact, "apply", stdin=req_exact)
            self.assertEqual(r_ex_ok2.returncode, 0, r_ex_ok2.stderr)
            self.assertIn("이미 적용된 요청", r_ex_ok2.stdout)

            recs_ex = {
                r["id"]: r
                for r in (json.loads(line) for line in g_exact.read_text(encoding="utf-8").splitlines() if line.strip())
                if "id" in r
            }
            self.assertEqual(len(recs_ex["w1"]["outcomes"]), 1)
        finally:
            if chflags_bin and uappend_set:
                subprocess.run([chflags_bin, "nouappend", str(log_exact)])

    def test_astra_r5_verification_regressions(self):
        import resource
        import shutil
        import subprocess
        import sys
        from util import RGRAPH, clean_env

        env_clean = clean_env()
        env_clean["RGRAPH_HOME"] = str(self.home)

        # 1. Existing applied.jsonl larger than RLIMIT_FSIZE (e.g. ~950+ bytes, limit=470):
        #    pre-flight budget check returns EFBIG with 0 bytes written and 0 corruption!
        d1 = self.tmp / "r5_old_len_gt_limit"
        d1.mkdir()
        g1 = d1 / "graph.jsonl"
        g1.write_text(
            '{"schema":"research-graph/v3","project":"r5"}\n'
            '{"id":"q1","kind":"Question","text":"Q?","status":"open","at":"2026-12-01"}\n'
            '{"id":"w1","kind":"Work","text":"W.","status":"running","at":"2026-12-01","under":"q1"}\n',
            encoding="utf-8",
        )
        req1 = json.dumps({"request_id": "r5-seed-1", "ops": [{"op": "outcome", "work": "w1", "text": "Seed 1."}]})
        req2 = json.dumps({"request_id": "r5-seed-2", "ops": [{"op": "outcome", "work": "w1", "text": "Seed 2."}]})
        self.assertEqual(run("--graph", g1, "apply", stdin=req1).returncode, 0)
        self.assertEqual(run("--graph", g1, "apply", stdin=req2).returncode, 0)
        log1 = d1 / ".graph" / "applied.jsonl"
        before_log1 = log1.read_bytes()
        before_g1 = g1.read_text(encoding="utf-8")
        # Pick RLIMIT_FSIZE > staged graph size (so stage_atomic succeeds!) AND < len(before_log1)
        # so the failure specifically exercises `applied.jsonl`'s pre-flight `check_fsize_budget`.
        fsize_mid = len(before_g1.encode("utf-8")) + 220
        self.assertGreater(len(before_log1), fsize_mid)

        req3 = json.dumps({"request_id": "r5-new-3", "ops": [{"op": "outcome", "work": "w1", "text": "New 3."}]})
        def _limit_mid():
            resource.setrlimit(resource.RLIMIT_FSIZE, (fsize_mid, fsize_mid))
        r_mid = subprocess.run(
            [str(RGRAPH), "--graph", str(g1), "apply"],
            input=req3, text=True, capture_output=True, env=env_clean, preexec_fn=_limit_mid,
        )
        self.assertEqual(r_mid.returncode, 1, (r_mid.returncode, r_mid.stderr))
        self.assertIn("applied.jsonl", r_mid.stderr)
        self.assertIn("Errno 27", r_mid.stderr)
        self.assertEqual(log1.read_bytes(), before_log1)
        self.assertEqual(g1.read_text(encoding="utf-8"), before_g1)
        # After lifting limit, BOTH existing ID (duplicate skip) AND new ID succeed!
        r_dup = run("--graph", g1, "apply", stdin=req1)
        self.assertEqual(r_dup.returncode, 0, r_dup.stderr)
        self.assertIn("이미 적용된 요청", r_dup.stdout)
        r_new = run("--graph", g1, "apply", stdin=req3)
        self.assertEqual(r_new.returncode, 0, r_new.stderr)
        self.assertIn("outcome 추가함", r_new.stdout)

        # 2. Pending WAL recovery (`committed` seal & `aborted` reconcile) under tight RLIMIT_FSIZE=345
        #    on BOTH normal and UF_APPEND logs: MUST exit 1 (never 0) and write 0 corrupt bytes!
        chflags_bin = shutil.which("chflags") if sys.platform == "darwin" else None
        for mode in ("normal", "uappend"):
            d2 = self.tmp / f"r5_pending_rec_{mode}"
            d2.mkdir()
            g2 = d2 / "graph.jsonl"
            g2.write_text(
                '{"schema":"research-graph/v3","project":"r5p"}\n'
                '{"id":"q1","kind":"Question","text":"Q?","status":"open","at":"2026-12-01"}\n'
                '{"id":"w1","kind":"Work","text":"W.","status":"running","at":"2026-12-01","under":"q1"}\n',
                encoding="utf-8",
            )
            before_g2 = g2.read_text(encoding="utf-8")
            req_p = json.dumps({"request_id": "r5-pend-1", "ops": [{"op": "outcome", "work": "w1", "text": "Pend."}]})
            # Apply once cleanly, then strip the `committed` line so only `pending` remains (cur == after_hash!)
            self.assertEqual(run("--graph", g2, "apply", stdin=req_p).returncode, 0)
            after_g2 = g2.read_text(encoding="utf-8")
            log2 = d2 / ".graph" / "applied.jsonl"
            pend_only = log2.read_text(encoding="utf-8").splitlines()[0] + "\n"
            log2.write_text(pend_only, encoding="utf-8")
            pend_bytes = log2.read_bytes()

            uappend_on = False
            try:
                if mode == "uappend" and chflags_bin:
                    uappend_on = subprocess.run([chflags_bin, "uappend", str(log2)]).returncode == 0
                def _limit_345():
                    resource.setrlimit(resource.RLIMIT_FSIZE, (345, 345))
                # Case A: retrying `r5-pend-1` when cur == after_hash under 345-byte limit -> exit 1, 0 bytes written!
                r_seal_fail = subprocess.run(
                    [str(RGRAPH), "--graph", str(g2), "apply"],
                    input=req_p, text=True, capture_output=True, env=env_clean, preexec_fn=_limit_345,
                )
                self.assertEqual(r_seal_fail.returncode, 1, (mode, r_seal_fail.returncode, r_seal_fail.stderr))
                self.assertIn("applied.jsonl", r_seal_fail.stderr)
                self.assertEqual(log2.read_bytes(), pend_bytes)
                self.assertEqual(g2.read_text(encoding="utf-8"), after_g2)

                # Case B: new request triggering `reconcile_pending_entries` (`committed`) under 345-byte limit -> exit 1!
                req_next = json.dumps({"request_id": "r5-next-2", "ops": [{"op": "outcome", "work": "w1", "text": "Next."}]})
                r_rec_fail = subprocess.run(
                    [str(RGRAPH), "--graph", str(g2), "apply"],
                    input=req_next, text=True, capture_output=True, env=env_clean, preexec_fn=_limit_345,
                )
                self.assertEqual(r_rec_fail.returncode, 1, (mode, r_rec_fail.returncode, r_rec_fail.stderr))
                self.assertIn("applied.jsonl", r_rec_fail.stderr)
                self.assertEqual(log2.read_bytes(), pend_bytes)
                self.assertEqual(g2.read_text(encoding="utf-8"), after_g2)

                # After lifting limit, BOTH `r5-pend-1` (seals + skips duplicate) AND `r5-next-2` succeed!
                r_seal_ok = run("--graph", g2, "apply", stdin=req_p)
                self.assertEqual(r_seal_ok.returncode, 0, r_seal_ok.stderr)
                self.assertIn("이미 적용된 요청", r_seal_ok.stdout)
                r_next_ok = run("--graph", g2, "apply", stdin=req_next)
                self.assertEqual(r_next_ok.returncode, 0, r_next_ok.stderr)
                self.assertIn("outcome 추가함", r_next_ok.stdout)
            finally:
                if chflags_bin and uappend_on:
                    subprocess.run([chflags_bin, "nouappend", str(log2)])

            # Case C: `before_hash` match (pending never renamed) -> `reconcile_pending_entries` abort under 345B limit
            d3 = self.tmp / f"r5_pending_abort_{mode}"
            d3.mkdir()
            g3 = d3 / "graph.jsonl"
            g3.write_text(before_g2, encoding="utf-8")
            log3 = d3 / ".graph" / "applied.jsonl"
            log3.parent.mkdir(parents=True, exist_ok=True)
            pend_obj = json.loads(pend_only)
            pend_obj["graph"] = str(g3.resolve())
            log3.write_text(json.dumps(pend_obj, separators=(",", ":")) + "\n", encoding="utf-8")
            pend3_bytes = log3.read_bytes()
            uappend3 = False
            try:
                if mode == "uappend" and chflags_bin:
                    uappend3 = subprocess.run([chflags_bin, "uappend", str(log3)]).returncode == 0
                req_other = json.dumps({"request_id": "r5-other-3", "ops": [{"op": "outcome", "work": "w1", "text": "Other."}]})
                r_ab_fail = subprocess.run(
                    [str(RGRAPH), "--graph", str(g3), "apply"],
                    input=req_other, text=True, capture_output=True, env=env_clean,
                    preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_FSIZE, (345, 345)),
                )
                self.assertEqual(r_ab_fail.returncode, 1, (mode, r_ab_fail.returncode, r_ab_fail.stderr))
                self.assertIn("applied.jsonl", r_ab_fail.stderr)
                self.assertEqual(log3.read_bytes(), pend3_bytes)
                self.assertEqual(g3.read_text(encoding="utf-8"), before_g2)
                # After lifting limit, abort + new apply both succeed cleanly!
                r_ab_ok = run("--graph", g3, "apply", stdin=req_other)
                self.assertEqual(r_ab_ok.returncode, 0, r_ab_ok.stderr)
                self.assertIn("outcome 추가함", r_ab_ok.stdout)
                self.assertIn('"aborted": true', log3.read_text(encoding="utf-8"))
            finally:
                if chflags_bin and uappend3:
                    subprocess.run([chflags_bin, "nouappend", str(log3)])


if __name__ == "__main__":
    unittest.main()
