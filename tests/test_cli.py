"""`rgraph init/on/off/add/outcome/position/set/scope/show/check` as skills and agents run them."""

import json
import os
import re
import unittest
from pathlib import Path

from util import ROOT, ProjectCase, command_name, key, short

SID = "cccccccc-0000-4000-8000-000000000003"


class InitTest(ProjectCase):
    def test_init_creates_a_valid_v3_graph_with_root_question(self):
        target = self.tmp / "fresh" / "research" / "graph.jsonl"
        r = self.rgraph("init", "main-q", "--graph", str(target), "--project", "fresh-proj",
                        "--title", "핵심 질문", "--text", "새로운 질문에 답할 수 있는가?")
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = target.read_text(encoding="utf-8").splitlines()
        self.assertEqual(json.loads(lines[0]), {"schema": "research-graph/v3", "project": "fresh-proj"})
        rec = json.loads(lines[1])
        self.assertEqual((rec["id"], rec["kind"], rec["title"], rec["status"]), ("main-q", "Question", "핵심 질문", "open"))
        self.assertIn("새로운 질문에 답할 수 있는가?", lines[1])  # UTF-8 unescaped for clean git diff
        out = self.rgraph("--graph", str(target), "outline").stdout
        self.assertIn("핵심 질문 (`main-q`) [open]", out)
        chk = self.rgraph("--graph", str(target), "check")
        self.assertEqual((chk.returncode, chk.stdout.strip()), (0, "위반 없음"))

    def test_init_refuses_to_overwrite_existing_graph(self):
        r = self.rgraph("init", "root-q", "--text", "Overwrite?")
        self.assertEqual(r.returncode, 1)
        self.assertIn("이미 파일이 있습니다", r.stderr)


class OnOffTest(ProjectCase):
    def test_on_prints_rules_outline_and_scope(self):
        out = self.on("data-q", session=SID)
        k = key(SID)
        self.assertIn("연구 모드가 켜졌습니다 (질문 `data-q`)", out)
        self.assertIn(f"{command_name()} scope <질문 id>", out)
        self.assertIn(f"{command_name()} add <question|claim|work|decision>", out)
        self.assertIn("질문 지도", out)
        self.assertIn("## 질문 `data-q` [open]", out)
        log = self.log(k)
        self.assertEqual([e["e"] for e in log][:2], ["on", "read"])
        self.assertEqual((log[0]["graph"], log[0]["agent"], log[0]["native"]), (self.graph, "claude", SID))
        self.assertEqual(log[1]["ids"], ["data-q"])  # scope logs only the question itself
        self.assertEqual(self.pointer(SID), [self.graph, k])
        self.assertEqual((Path(self.graph).parent / ".graph" / ".gitignore").read_text(), "*\n")

    def test_each_agent_keys_its_own_conversation_outside_t3(self):
        for agent in ("claude", "codex", "antigravity"):
            self.on(session=SID[:-1] + agent[0], agent=agent)
            k = key(SID[:-1] + agent[0], agent)
            self.assertEqual(self.log(k)[0]["agent"], agent)

    def test_the_launcher_comes_from_the_plugin_root_the_agent_names(self):
        link = self.tmp / "plugins" / "research"
        link.parent.mkdir()
        link.symlink_to(ROOT)
        out = self.on(session=SID, env={"PLUGIN_ROOT": str(link)})
        self.assertIn(f'"{link}/bin/rgraph" scope <질문 id>', out)
        out = self.on(session=SID, env={"PLUGIN_ROOT": "/nowhere"})
        self.assertIn(f"{command_name()} scope <질문 id>", out)

    def test_unknown_question_still_turns_the_mode_on(self):
        out = self.on("no-such-question", session=SID)
        self.assertIn("질문 `no-such-question`를 그래프에서 찾지 못했습니다", out)
        self.assertIsNone(self.log(key(SID))[0]["question"])

    def test_off(self):
        self.on(session=SID)
        r = self.rgraph("off", session=SID)
        self.assertEqual(r.returncode, 0)
        self.assertEqual(self.mode(key(SID)), "off")

    def test_on_needs_a_session(self):
        r = self.rgraph("on")
        self.assertEqual(r.returncode, 1)
        self.assertIn("CLAUDE_CODE_SESSION_ID", r.stderr)


class WriteCommandsTest(ProjectCase):
    def test_add_outcome_position_set_round_trip_and_logs_writes(self):
        k = self.turn_on(SID, "data-q")
        # 1. add a running Work with title
        r = self.rgraph("add", "work", "clean-outliers",
                        "--title", "이상치 필터링 검증",
                        "--text", "이상치 관측소 필터링이 겨울철 오차를 줄이는지 실험한다.",
                        "--under", "data-q", "--status", "running",
                        "--need", "이상치 영향 확인", "--expect", "오차 0.2 °C 이상 감소",
                        "--uses", "use-stations", session=SID)
        self.assertEqual(r.returncode, 0, r.stderr)
        # set title on existing Question too
        r = self.rgraph("set", "data-q", "--title", "관측 소스 선정", session=SID)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("관측 소스 선정 (`data-q`) [open]", self.rgraph("outline").stdout)
        self.assertIn("  - title: 이상치 필터링 검증", self.rgraph("show", "clean-outliers").stdout)
        # 2. append outcome with --detail and mark done, supporting claim + showing figure
        r = self.rgraph("outcome", "clean-outliers",
                        "이상치 3개 지점을 제외하자 겨울 오차가 1.1 °C에서 0.8 °C로 줄었다.",
                        "--supports", "stations-beat-satellite",
                        "--shows", "supports|figs/outliers.png|이상치 제거 후 겨울 오차 감소",
                        "--ref", "logs/outliers.md", "--detail", "run1: MAE 0.81, sigma=2.5",
                        "--at", "2026-11-28", "--done", session=SID)
        self.assertEqual(r.returncode, 0, r.stderr)
        # Second outcome --detail appends without overwriting the first
        r = self.rgraph("outcome", "clean-outliers",
                        "검증 분할에서도 0.82 °C로 재현됐다.",
                        "--detail", "run2: val MAE 0.82", "--at", "2026-11-29", session=SID)
        self.assertEqual(r.returncode, 0, r.stderr)
        # 3. update question position
        r = self.rgraph("position", "data-q",
                        "이상치 필터를 적용한 지상 관측소 데이터가 겨울철에도 0.8 °C 오차로 가장 안정적이다.",
                        session=SID)
        self.assertEqual(r.returncode, 0, r.stderr)
        # 4. set updates existing Decision
        r = self.rgraph("set", "buy-satellite-license", "--status", "declined",
                        "--why", "이상치 제거만으로 목표 오차 달성", "--by", "user", session=SID)
        self.assertEqual(r.returncode, 0, r.stderr)

        # Verify graph stays clean and carries `in: short(k)` on newly added record
        chk = self.rgraph("check")
        self.assertEqual(chk.returncode, 0, chk.stdout)
        lines = [json.loads(x) for x in Path(self.graph).read_text(encoding="utf-8").splitlines()[1:]]
        rec = next(x for x in lines if x["id"] == "clean-outliers")
        self.assertEqual((rec["status"], rec["in"], rec["uses"]), ("done", short(k), ["use-stations"]))
        self.assertEqual(rec["outcomes"][0]["bears"], [{"dir": "supports", "claim": "stations-beat-satellite"}])
        self.assertEqual(rec["outcomes"][0]["shows"][0]["path"], "figs/outliers.png")
        self.assertEqual(rec["detail"], "[2026-11-28] run1: MAE 0.81, sigma=2.5\n[2026-11-29] run2: val MAE 0.82")
        writes = [e["ids"] for e in self.log(k) if e["e"] == "write"]
        self.assertEqual(writes, [["clean-outliers"], ["data-q"], ["clean-outliers"], ["clean-outliers"], ["data-q"], ["buy-satellite-license"]])

    def test_invalid_write_fails_without_modifying_graph(self):
        before = Path(self.graph).read_text(encoding="utf-8")
        # done Work without outcome is a hard violation
        r = self.rgraph("add", "work", "bad-done", "--text", "Done without outcome.",
                        "--under", "data-q", "--status", "done", session=SID)
        self.assertEqual(r.returncode, 1)
        self.assertIn("done인데 outcome 없음", r.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)
        # made Decision without why
        r = self.rgraph("add", "decision", "bad-dec", "--text", "No why.",
                        "--under", "data-q", "--status", "made", session=SID)
        self.assertEqual(r.returncode, 1)
        self.assertIn("made인데 why 없음", r.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)

    def test_version_and_readonly_rules_do_not_consume_takeover(self):
        v1 = self.rgraph("--version")
        v2 = self.rgraph("-V")
        self.assertEqual(v1.returncode, 0)
        self.assertEqual(v1.stdout, v2.stdout)
        self.assertRegex(v1.stdout.strip(), r"^rgraph \d+\.\d+\.\d+$")

        # Claude turns on in a T3 thread and ends; Codex runs `rgraph rules` first -> read-only, no `joined`.
        thread = "thread_rules_readonly"
        k = self.turn_on(SID, "data-q", agent="claude", thread=thread)
        self.log_append(k, "ended")
        before_len = len(self.log(k))
        rr = self.rgraph("rules", session="codex-1", agent="codex", thread=thread)
        self.assertEqual(rr.returncode, 0, rr.stderr)
        self.assertIn("연구 모드가 켜졌습니다 (질문 `data-q`)", rr.stdout)
        self.assertEqual(len(self.log(k)), before_len)

    def test_ensure_clean_refuses_write_on_corrupt_or_duplicate_graph(self):
        # 1. Corrupt JSON line refuses write without stripping the corrupt line
        with open(self.graph, "a", encoding="utf-8") as fh:
            fh.write("{corrupt json line\n")
        corrupt_text = Path(self.graph).read_text(encoding="utf-8")
        r = self.rgraph("set", "try-gbm", "--need", "Should refuse", session=SID)
        self.assertEqual(r.returncode, 1)
        self.assertIn("손상되어 쓰기를 중단했습니다", r.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), corrupt_text)

        # 2. Duplicate ID refuses write without dropping the duplicate
        clean_lines = [l for l in corrupt_text.splitlines() if l != "{corrupt json line"]
        dup_line = next(l for l in clean_lines if '"try-gbm"' in l)
        dup_text = "\n".join([*clean_lines, dup_line]) + "\n"
        Path(self.graph).write_text(dup_text, encoding="utf-8")
        r2 = self.rgraph("position", "data-q", "Should also refuse", session=SID)
        self.assertEqual(r2.returncode, 1)
        self.assertIn("중복 id", r2.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), dup_text)

    def test_nonfatal_session_log_write_keeps_atomic_graph_save(self):
        k = self.turn_on(SID, "data-q")
        sessions_dir = self.log_file(k).parent
        log_path = self.log_file(k)
        os.chmod(log_path, 0o444)
        os.chmod(sessions_dir, 0o555)
        try:
            r = self.rgraph("outcome", "fetch-more-stations", "로그 실패에도 그래프 저장 완료.", "--done", session=SID)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn("세션 로그 기록 실패", r.stderr)
            # Graph MUST still hold the saved outcome
            shown = self.rgraph("show", "fetch-more-stations").stdout
            self.assertIn("로그 실패에도 그래프 저장 완료.", shown)
        finally:
            os.chmod(sessions_dir, 0o755)
            os.chmod(log_path, 0o644)

    def test_outcome_amend_and_set_append_detail(self):
        self.turn_on(SID, "data-q")
        # Add two outcomes so we can test numbered amend + hash guard + ambiguous latest guard
        self.rgraph("outcome", "fetch-more-stations", "1차 실행 오차 1.9도.", "--at", "2026-11-21", session=SID)
        self.rgraph("outcome", "fetch-more-stations", "2차 실행 오차 1.4도.", "--at", "2026-11-22", session=SID)
        shown = self.rgraph("show", "fetch-more-stations").stdout
        m = re.search(r"outcome #1 \[([0-9a-f]{8})\]: 2026-11-21 \| 1차 실행 오차 1\.9도\.", shown)
        self.assertIsNotNone(m, shown)
        h1 = m.group(1)

        # Ambiguous `--amend latest` with >=2 outcomes and no --expect-hash is rejected
        amb = self.rgraph("outcome", "fetch-more-stations", "--amend", "latest", "새 문장.", session=SID)
        self.assertEqual(amb.returncode, 1)
        self.assertIn("--expect-hash", amb.stderr)

        # Wrong --expect-hash is rejected
        bad = self.rgraph("outcome", "fetch-more-stations", "--amend", "1", "새 문장.", "--expect-hash", "deadbeef", session=SID)
        self.assertEqual(bad.returncode, 1)
        self.assertIn("바뀌었습니다", bad.stderr)

        # Valid numbered amend with matching hash + --supports updates in place, archives old text, prints diff
        ok = self.rgraph("outcome", "fetch-more-stations", "--amend", "1", "1차 보정 오차 1.5도.",
                         "--expect-hash", h1, "--supports", "stations-beat-satellite",
                         "--supports", "stations-beat-satellite", session=SID)
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.assertIn("이전:", ok.stdout)
        self.assertIn("변경:", ok.stdout)
        lines = [json.loads(x) for x in Path(self.graph).read_text(encoding="utf-8").splitlines()[1:]]
        rec = next(x for x in lines if x["id"] == "fetch-more-stations")
        self.assertEqual(len(rec["outcomes"]), 2)
        self.assertEqual(rec["outcomes"][0]["text"], "1차 보정 오차 1.5도.")
        self.assertEqual(rec["outcomes"][0]["bears"], [{"dir": "supports", "claim": "stations-beat-satellite"}])  # deduped
        self.assertIn("[2026-11-21 outcome #1 원문] 1차 실행 오차 1.9도.", rec["detail"])

        # set --append-detail appends without overwriting, and set --detail prints overwrite notice
        r_app = self.rgraph("set", "fetch-more-stations", "--append-detail", "추가 메모 1", session=SID)
        self.assertEqual(r_app.returncode, 0, r_app.stderr)
        r_ovr = self.rgraph("set", "fetch-more-stations", "--detail", "완전 교체 메모", session=SID)
        self.assertEqual(r_ovr.returncode, 0, r_ovr.stderr)
        self.assertIn("기존 detail을 덮어썼습니다", r_ovr.stdout)
        lines2 = [json.loads(x) for x in Path(self.graph).read_text(encoding="utf-8").splitlines()[1:]]
        rec2 = next(x for x in lines2 if x["id"] == "fetch-more-stations")
        self.assertEqual(rec2["detail"], "완전 교체 메모")


class ReadLogTest(ProjectCase):
    def test_scope_and_show_log_reads_only_in_research_mode(self):
        self.rgraph("scope", "data-q", session=SID)
        self.assertEqual(self.log(key(SID)), [])
        k = self.turn_on(SID)
        self.rgraph("scope", "data-q", session=SID)
        self.assertEqual(self.log(k)[-1]["ids"], ["data-q"])  # only the requested question, never child bloat
        r = self.rgraph("show", "try-gbm", "old-need", session=SID)
        self.assertIn("- **Work `try-gbm`** [planned]", r.stdout)
        self.assertEqual(self.log(k)[-1]["ids"], ["try-gbm", "compare-sources"])

    def test_show_folds_long_body_unless_full(self):
        long_body = "세부 설명 " * 80
        r = self.rgraph("set", "try-gbm", "--body", long_body)
        self.assertEqual(r.returncode, 0, r.stderr)
        folded = self.rgraph("show", "try-gbm").stdout
        self.assertIn("rgraph show try-gbm --full", folded)
        full = self.rgraph("show", "--full", "try-gbm").stdout
        self.assertNotIn("rgraph show try-gbm --full", full)
        self.assertIn(long_body.strip(), full)

    def test_graph_is_found_from_the_working_folder_and_beside_many_files(self):
        for i in range(1500):
            (Path(self.graph).parent / f"fig_{i:04d}.png").touch()
        r = self.rgraph("outline")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(self.graph, r.stdout.splitlines()[0])


class CheckCommandTest(ProjectCase):
    fixture = "broken.jsonl"

    def test_exit_status_and_one_line_each(self):
        r = self.rgraph("check")
        self.assertEqual(r.returncode, 1)
        self.assertIn("8: `dangling` replaces의 `nowhere`가 그래프에 없음", r.stdout.splitlines())
        self.assertRegex(r.stdout.strip().splitlines()[-1], r"^위반 \d+건$")

    def test_clean_ids_exit_zero(self):
        r = self.rgraph("check", "--ids", "q")
        self.assertEqual((r.returncode, r.stdout.strip()), (0, "위반 없음"))


if __name__ == "__main__":
    unittest.main()
