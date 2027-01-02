"""`rgraph init/on/off/add/outcome/position/set/scope/show/check` as skills and agents run them."""

import json
import os
import re
import subprocess
import unittest
from pathlib import Path

from util import RGRAPH, ROOT, ProjectCase, command_name, key, short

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
        self.assertIn("CLI add <question|claim|work|decision>", out)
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
        self.assertIn("### 가지 고르기", out)
        self.assertIsNone(self.log(key(SID))[0]["question"])

    def test_on_without_a_branch_offers_every_open_question_and_no_branch_results(self):
        self.rgraph("add", "claim", "sat-is-enough", "--title", "위성 단독 충분",
                    "--text", "위성 자료만으로도 겨울철 1.5도 오차를 달성한다.",
                    "--under", "data-q", "--status", "refuted")
        peer = "dddddddd-0000-4000-8000-000000000004"
        self.turn_on(peer, "data-q")

        out = self.on(session=SID)
        self.assertIn("### 가지 고르기", out)
        self.assertIn("- 최근에 움직인 가지: `data-q`", out)
        self.assertIn("### 함께 켜진 다른 대화", out)
        self.assertIn(short(key(peer)), out)
        for line in Path(self.graph).read_text(encoding="utf-8").splitlines()[1:]:
            r = json.loads(line)
            if r["kind"] == "Question":
                if r["status"] == "open":
                    self.assertIn(f"`{r['id']}` [open] {r['text'][:60]}", out)
                for p in r.get("positions", []):
                    self.assertNotIn(p["text"][:40], out)
            else:
                self.assertNotIn(f"`{r['id']}`", out)

        self.assertIn("Station data beats the satellite feed", self.on("data-q", session=SID))

    def test_a_focused_conversation_never_sees_a_sibling_branch_position(self):
        self.rgraph("add", "question", "wind-q", "--title", "바람 영향", "--text", "바람이 오차를 키우는가?", "--under", "root-q")
        self.rgraph("position", "wind-q", "바람은 오차와 무관하다고 본다.")
        payload = json.dumps({"session_id": SID, "source": "compact"})
        for out in (self.on("data-q", session=SID), self.rgraph("hook", "session-start", stdin=payload).stdout):
            self.assertIn("바람이 오차를 키우는가?", out)
            self.assertNotIn("바람은 오차와 무관하다고", out)

    def test_every_open_question_stays_choosable_in_a_wide_graph(self):
        for i in range(26):
            self.rgraph("add", "question", f"wide-{i}", "--title", f"넓은 질문 {i}", "--under", "data-q" if i < 20 else "wide-0",
                        "--text", f"질문 {i}: " + "여러 계절과 지형에서 관측 오차가 어떻게 달라지는지 확인할 수 있는가 " * 2)
        out = self.on(session=SID)
        self.assertLessEqual(len(out.encode("utf-8")), 9000)
        for i in range(26):
            self.assertIn(f"(`wide-{i}`)", out)

    def test_on_smart_matching_boundaries_no_rules_flags_and_reorient(self):
        self.rgraph("set", "data-q", "--title", "관측 소스 선정")
        self.rgraph("set", "model-q", "--title", "모델 구조 선정")
        self.rgraph("add", "question", "calib-q", "--title", "신뢰도 보정",
                    "--text", "겨울철 신뢰도를 어떻게 보정하는가?", "--under", "root-q")
        self.rgraph("add", "question", "ood", "--title", "분포 외 오차",
                    "--text", "분포 외 조건에서 오차가 커지는가?", "--under", "root-q")
        self.rgraph("add", "question", "eval", "--title", "평가",
                    "--text", "평가 지표가 일관적인가?", "--under", "root-q")
        peer = "eeeeeeee-0000-4000-8000-000000000005"
        self.turn_on(peer, "data-q")

        # 1. Exact ID match locks focus and flags overlapping peer
        s1 = "aaaaaaaa-1111-4000-8000-000000000001"
        out1 = self.on("data-q", session=s1)
        self.assertIn("연구 모드가 켜졌습니다 (질문 `data-q`)", out1)
        self.assertIn("## 질문 관측 소스 선정 (`data-q`)", out1)
        self.assertIn("[겹침]", out1)
        self.assertEqual(self.log(key(s1))[0]["question"], "data-q")

        # 2. Exact full title match locks focus cleanly
        s2 = "aaaaaaaa-1111-4000-8000-000000000002"
        out2 = self.on("신뢰도", "보정", session=s2)
        self.assertIn("연구 모드가 켜졌습니다 (질문 `calib-q`)", out2)
        self.assertIn("## 질문 신뢰도 보정 (`calib-q`)", out2)
        self.assertEqual(self.log(key(s2))[0]["question"], "calib-q")

        # 3. `--no-rules` switches persistent focus and prints only scope (no repeated rules/outline)
        out_sw = self.on("--no-rules", "calib-q", session=s1)
        self.assertNotIn("연구 모드가 켜졌습니다", out_sw)
        self.assertNotIn("질문 지도", out_sw)
        self.assertIn("## 질문 신뢰도 보정 (`calib-q`)", out_sw)
        self.assertEqual(self.log(key(s1))[-2]["question"], "calib-q")

        # 4. Adversarial false-positive prose MUST NOT lock onto unrelated IDs/titles
        for idx, prose in enumerate([
            ("please", "review", "the", "data-quality", "thresholds"),
            ("let's", "build", "a", "good", "baseline", "today"),
            ("retrieval", "개선"),
            ("증강", "결과", "재평가하자"),
            ("q",),
        ], 10):
            sid = f"aaaaaaaa-1111-4000-8000-0000000000{idx}"
            out = self.on(*prose, session=sid)
            self.assertIn("찾지 못했습니다", out, prose)
            self.assertIsNone(self.log(key(sid))[0]["question"], prose)

        # 5. Negated/multi-token prose (`ood 말고 calib-q 보자`) suggests candidates without locking onto `ood`
        s_neg = "aaaaaaaa-1111-4000-8000-000000000020"
        out_neg = self.on("ood", "말고", "calib-q", "보자", session=s_neg)
        self.assertIn("질문 후보:", out_neg)
        self.assertIn("`ood`", out_neg)
        self.assertIn("`calib-q`", out_neg)
        self.assertIsNone(self.log(key(s_neg))[0]["question"])

        # 6. `--` safely allows leading-dash prose (e.g. `-5도 오차` or `-h`) without CLI parse errors
        s_dash = "aaaaaaaa-1111-4000-8000-000000000021"
        r_dash = self.rgraph("on", "--", "-5도", "오차", "분석", session=s_dash)
        self.assertEqual(r_dash.returncode, 0, r_dash.stderr)
        self.assertIn("연구 모드가 켜졌습니다", r_dash.stdout)
        self.assertEqual(self.mode(key(s_dash)), "on")

        # 7. Re-running bare `rgraph on` restores prior focus with consistent header & log
        out_re = self.on(session=s1)
        self.assertIn("연구 모드가 켜졌습니다 (질문 `calib-q`)", out_re)
        self.assertIn("이전 초점 질문 신뢰도 보정 (`calib-q`)의 범위를 이어서 불러왔습니다", out_re)
        self.assertIn("## 질문 신뢰도 보정 (`calib-q`)", out_re)
        self.assertEqual(self.log(key(s1))[-2]["question"], "calib-q")

    def test_brief_is_pure_readonly_with_zero_session_side_effects(self):
        # No session env at all: works cleanly and creates NO .graph/ directory
        r = self.rgraph("brief")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("질문 지도", r.stdout)
        self.assertIn("활성 최전선: `data-q`", r.stdout)
        self.assertIn("`logs/compare.md`", r.stdout)
        self.assertIn("`fetch-more-stations`", r.stdout)
        self.assertFalse((Path(self.graph).parent / ".graph").exists())

        # Targeted brief works by ID or title and never swallows T3 agent handover
        self.rgraph("set", "data-q", "--title", "관측 소스 선정")
        thread = "thread_brief_readonly"
        k = self.turn_on(SID, "data-q", agent="claude", thread=thread)
        before_len = len(self.log(k))
        r2 = self.rgraph("brief", "관측 소스", session="codex-brief", agent="codex", thread=thread)
        self.assertEqual(r2.returncode, 0, r2.stderr)
        self.assertIn("## 질문 관측 소스 선정 (`data-q`)", r2.stdout)
        self.assertEqual(len(self.log(k)), before_len)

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

    def test_add_and_set_claim_supported_by_weakened_by_and_hints(self):
        k = self.turn_on(SID, "data-q")
        # 1. `add claim --status supported --supported-by <work>` attaches bears to work's latest outcome atomically
        r = self.rgraph("add", "claim", "filter-cuts-winter-mae",
                        "--under", "data-q", "--title", "필터링이 겨울 오차 감소",
                        "--text", "이상치 필터링이 겨울철 관측 오차를 0.3도 낮춘다.",
                        "--status", "supported", "--supported-by", "compare-sources", session=SID)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("근거 연결함: Work `compare-sources` outcome #1 → supports `filter-cuts-winter-mae`", r.stdout)
        self.assertNotIn("supported인데 supports bears가 없음", r.stdout)
        self.assertEqual(self.log(k)[-1]["ids"], ["filter-cuts-winter-mae", "compare-sources"])

        # 2. `set <claim> --weakened-by <work>` attaches weakens and deduplicates repeats
        r2 = self.rgraph("set", "filter-cuts-winter-mae", "--status", "weakened",
                         "--weakened-by", "compare-sources", "--weakened-by", "compare-sources", session=SID)
        self.assertEqual(r2.returncode, 0, r2.stderr)
        self.assertIn("근거 연결함: Work `compare-sources` outcome #1 → weakens `filter-cuts-winter-mae`", r2.stdout)
        lines = [json.loads(x) for x in Path(self.graph).read_text(encoding="utf-8").splitlines()[1:]]
        work = next(x for x in lines if x["id"] == "compare-sources")
        bears = work["outcomes"][-1]["bears"]
        self.assertEqual(bears.count({"dir": "supports", "claim": "filter-cuts-winter-mae"}), 1)
        self.assertEqual(bears.count({"dir": "weakens", "claim": "filter-cuts-winter-mae"}), 1)

        # 3. Error cases: non-Claim record, Work without outcomes, and wrong `--bears`/`--supports` flag hint
        before = Path(self.graph).read_text(encoding="utf-8")
        bad_kind = self.rgraph("add", "work", "w-bad", "--under", "data-q", "--text", "Work.",
                               "--supported-by", "compare-sources", session=SID)
        self.assertEqual(bad_kind.returncode, 1)
        self.assertIn("Claim에만 사용합니다", bad_kind.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)

        no_out = self.rgraph("add", "claim", "c-no-out", "--under", "data-q", "--text", "Claim.",
                             "--status", "supported", "--supported-by", "fetch-more-stations", session=SID)
        self.assertEqual(no_out.returncode, 1)
        self.assertIn("아직 outcome이 없습니다", no_out.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)

        for wrong_flag in ("--bears", "--supports", "--weakens"):
            bad_flag = self.rgraph("add", "claim", "c-wrong", "--under", "data-q", "--text", "Claim.",
                                   wrong_flag, "compare-sources", session=SID)
            self.assertEqual(bad_flag.returncode, 2)
            self.assertIn("--supported-by <work-id>", bad_flag.stderr)

        # 4. Unlinked supported claim emits actionable hint alongside advisory warning
        unlinked = self.rgraph("add", "claim", "c-unlinked", "--under", "data-q", "--title", "미연결 주장",
                               "--text", "근거가 아직 연결되지 않은 주장.", "--status", "supported", session=SID)
        self.assertEqual(unlinked.returncode, 0, unlinked.stderr)
        self.assertIn("supported인데 supports bears가 없음", unlinked.stdout)
        self.assertIn("rgraph set c-unlinked --supported-by <work-id>", unlinked.stdout)

    def test_add_claim_infers_status_from_evidence_flags_and_warns_when_open(self):
        self.turn_on(SID, "data-q")
        # 1. `add claim --supported-by` without `--status` auto-sets `supported`
        r_sup = self.rgraph("add", "claim", "auto-sup-claim", "--under", "data-q", "--title", "자동 지지 주장",
                            "--text", "관측소 보정이 겨울 오차를 일관되게 줄인다.",
                            "--supported-by", "compare-sources", session=SID)
        self.assertEqual(r_sup.returncode, 0, r_sup.stderr)
        self.assertIn("추가함: Claim `auto-sup-claim` [supported]", r_sup.stdout)
        self.assertIn("근거 연결함: Work `compare-sources` outcome #1 → supports `auto-sup-claim`", r_sup.stdout)
        self.assertNotIn("open인데", r_sup.stdout)

        # 2. `add claim --weakened-by` without `--status` auto-sets `weakened`
        r_wk = self.rgraph("add", "claim", "auto-wk-claim", "--under", "data-q", "--title", "자동 약화 주장",
                           "--text", "단일 위성 채널만으로 산간 편차를 보정한다.",
                           "--weakened-by", "compare-sources", session=SID)
        self.assertEqual(r_wk.returncode, 0, r_wk.stderr)
        self.assertIn("추가함: Claim `auto-wk-claim` [weakened]", r_wk.stdout)

        # 3. Mixed `--supported-by` + `--weakened-by` without `--status` stays `open` and emits check warning
        r_mix = self.rgraph("add", "claim", "mixed-claim", "--under", "data-q", "--title", "혼재 근거 주장",
                            "--text", "계절에 따라 관측소 이득이 갈린다.",
                            "--supported-by", "compare-sources", "--weakened-by", "compare-sources", session=SID)
        self.assertEqual(r_mix.returncode, 0, r_mix.stderr)
        self.assertIn("추가함: Claim `mixed-claim` [open]", r_mix.stdout)
        self.assertIn("open인데 supports·weakens 근거 있음", r_mix.stdout)

        # 4. Explicit `--status open` with `--supported-by` respects `open` and emits advisory warning
        r_exp = self.rgraph("add", "claim", "explicit-open-claim", "--under", "data-q", "--title", "명시적 열린 주장",
                            "--text", "초기 지지 근거는 있으나 추가 검증이 필요하다.",
                            "--status", "open", "--supported-by", "compare-sources", session=SID)
        self.assertEqual(r_exp.returncode, 0, r_exp.stderr)
        self.assertIn("추가함: Claim `explicit-open-claim` [open]", r_exp.stdout)
        self.assertIn("open인데 supports 근거 있음", r_exp.stdout)

        # 5. `set <open-claim> --supported-by` and `outcome --supports <open-claim>` both emit the same check warning
        self.rgraph("add", "claim", "later-supported", "--under", "data-q", "--title", "추후 지지 주장",
                    "--text", "추가 실험 후 판정할 가설.", session=SID)
        r_set = self.rgraph("set", "later-supported", "--supported-by", "compare-sources", session=SID)
        self.assertEqual(r_set.returncode, 0, r_set.stderr)
        self.assertIn("수정함: Claim `later-supported` [open]", r_set.stdout)
        self.assertIn("open인데 supports 근거 있음", r_set.stdout)

        r_out = self.rgraph("outcome", "fetch-more-stations", "추가 관측소 검증 완료.",
                            "--supports", "later-supported", session=SID)
        self.assertEqual(r_out.returncode, 0, r_out.stderr)
        self.assertIn("`later-supported` open인데 supports 근거 있음", r_out.stdout)

        # 6. Text-only `--amend` on an outcome bearing on an `open` Claim still emits the advisory
        r_amend = self.rgraph("outcome", "fetch-more-stations", "보정된 관측소 검증 완료.",
                              "--amend", "1", session=SID)
        self.assertEqual(r_amend.returncode, 0, r_amend.stderr)
        self.assertIn("`later-supported` open인데 supports 근거 있음", r_amend.stdout)

        # 7. Duplicate `--was` alias already owned by another record is rejected without writing
        self.assertEqual(self.rgraph("set", "later-supported", "--was", "shared-old", session=SID).returncode, 0)
        before = Path(self.graph).read_text(encoding="utf-8")
        r_dup_was = self.rgraph("add", "claim", "alias-clash", "--under", "data-q", "--title", "별칭 충돌",
                                "--text", "이미 쓰인 별칭을 재선언한다.", "--was", "shared-old",
                                "--supported-by", "compare-sources", session=SID)
        self.assertEqual(r_dup_was.returncode, 1)
        self.assertIn("was의 `shared-old`가 `later-supported`와 겹침", r_dup_was.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)

    def test_subcommand_parse_errors_show_subcommand_usage(self):
        # 1. `add` with unrecognized flags prints `add` usage (not TOP_USAGE)
        r_add = self.rgraph("add", "run-1", "--type", "experiment", "--parent", "data-q",
                            "--title", "테스트", "--about", "설명")
        self.assertEqual(r_add.returncode, 2)
        self.assertIn("usage: rgraph add ", r_add.stderr)
        self.assertIn("rgraph add: error: unrecognized arguments:", r_add.stderr)
        self.assertNotIn("{init,on,off,", r_add.stderr)

        # 2. `outcome` with unrecognized flag prints `outcome` usage (not TOP_USAGE)
        r_out = self.rgraph("outcome", "fetch-more-stations", "--done", "--outcome", "완료.")
        self.assertEqual(r_out.returncode, 2)
        self.assertIn("usage: rgraph outcome ", r_out.stderr)
        self.assertIn("work [text]", r_out.stderr)
        self.assertNotIn("{init,on,off,", r_out.stderr)

        # 3. `add` with extra positional text prints `add` usage showing `--text TEXT`
        r_pos = self.rgraph("add", "work", "run-1", "--under", "data-q", "--title", "실험", "본문 문장")
        self.assertEqual(r_pos.returncode, 2)
        self.assertIn("usage: rgraph add ", r_pos.stderr)
        self.assertIn("--text TEXT", r_pos.stderr)
        self.assertNotIn("{init,on,off,", r_pos.stderr)

        # 4. Missing option value before a `--flag` is rejected without writing, while `=`, negative numbers, and flag strings work
        before = Path(self.graph).read_text(encoding="utf-8")
        r_miss1 = self.rgraph("outcome", "fetch-more-stations", "완료.", "--detail", "--done")
        self.assertEqual(r_miss1.returncode, 2)
        self.assertIn("usage: rgraph outcome ", r_miss1.stderr)
        self.assertIn("argument --detail: expected one argument", r_miss1.stderr)
        r_miss2 = self.rgraph("set", "fetch-more-stations", "--title", "--bogus")
        self.assertEqual(r_miss2.returncode, 2)
        self.assertIn("usage: rgraph set ", r_miss2.stderr)
        self.assertIn("argument --title: expected one argument", r_miss2.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)

        self.assertEqual(self.rgraph("set", "fetch-more-stations", "--title=--literal").returncode, 0)
        self.assertEqual(self.rgraph("outcome", "fetch-more-stations", "완료.",
                                     "--detail", "-0.5pp 감소", "--detail", "--lr 1e-4 --bs 64").returncode, 0)

    def test_help_and_rules_list_valid_statuses_and_shows_directions(self):
        for cmd in (("set", "--help"), ("add", "--help"), ("rules",)):
            r = self.rgraph(*cmd)
            self.assertEqual(r.returncode, 0, (cmd, r.stderr))
            for marker in ("open|parked|settled|dropped", "open|supported|weakened|refuted",
                           "planned|running|done|parked|dropped", "made|pending|declined|reversed"):
                self.assertIn(marker, r.stdout, (cmd, marker))

        for cmd in (("outcome", "--help"), ("rules",)):
            r = self.rgraph(*cmd)
            self.assertEqual(r.returncode, 0, (cmd, r.stderr))
            self.assertIn("<supports|weakens|context>|경로|설명", r.stdout, cmd)

        # `--shows` bare path, missing-dir 2-part input, and invalid dir all fail cleanly without corrupting examples
        for bad_val in ("figs/plot.png", "figs/plot.png|핵심 비교", "chart|figs/plot.png|비교"):
            r = self.rgraph("outcome", "fetch-more-stations", "완료.", "--shows", bad_val)
            self.assertEqual(r.returncode, 1, bad_val)
            self.assertIn("<supports|weakens|context>|<경로>|<설명>", r.stderr, bad_val)
            self.assertNotIn("supports|핵심 비교|", r.stderr, bad_val)

    def test_empty_amend_and_expect_hash_are_rejected_and_show_hash_round_trips(self):
        self.turn_on(SID, "data-q")
        for i in range(1, 8):
            self.assertEqual(self.rgraph("outcome", "fetch-more-stations", f"실험 결과 v{i}.",
                                         "--at", "2026-12-01", session=SID).returncode, 0)
        before = Path(self.graph).read_text(encoding="utf-8")

        # Empty `--expect-hash ""` (e.g. failed parse from folded `show`) and empty `--amend ""` must fail without writing
        r_empty_hash = self.rgraph("outcome", "fetch-more-stations", "v1-덮어쓰기.",
                                   "--amend", "1", "--expect-hash", "", session=SID)
        self.assertEqual(r_empty_hash.returncode, 1)
        self.assertIn("--expect-hash", r_empty_hash.stderr)

        r_empty_amend = self.rgraph("outcome", "fetch-more-stations", "v8-오추가.",
                                    "--amend", "", session=SID)
        self.assertEqual(r_empty_amend.returncode, 1)
        self.assertIn("--amend", r_empty_amend.stderr)
        self.assertEqual(Path(self.graph).read_text(encoding="utf-8"), before)

        # Round-trip a visible hash from default `show` (#2) into a numbered amendment
        shown = self.rgraph("show", "fetch-more-stations", session=SID).stdout
        m = re.search(r"outcome #2 \[([0-9a-f]+)\]:", shown)
        self.assertIsNotNone(m, shown)
        r_ok = self.rgraph("outcome", "fetch-more-stations", "실험 결과 v2-보정.",
                           "--amend", "2", "--expect-hash", m.group(1), session=SID)
        self.assertEqual(r_ok.returncode, 0, r_ok.stderr)
        self.assertIn("outcome #2 수정함:", r_ok.stdout)

    def test_ref_splits_comma_joined_paths_unless_literal_file_exists(self):
        self.turn_on(SID, "data-q")
        # 1. Comma-joined non-existent paths split into individual refs on outcome, add, and set
        r = self.rgraph("outcome", "fetch-more-stations", "측정 완료.",
                        "--ref", "runs/a/audit.json,runs/a/sync.json,research/a/summary.html", session=SID)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.rgraph("set", "fetch-more-stations", "--ref", "logs/extra1.md, logs/extra2.md, runs/a/audit.json", session=SID)
        # 2. Literal existing file containing a comma is preserved intact
        comma_file = Path(self.graph).parent.parent / "data" / "exp,v2.csv"
        comma_file.parent.mkdir(parents=True, exist_ok=True)
        comma_file.write_text("x,y\n1,2\n", encoding="utf-8")
        self.rgraph("set", "fetch-more-stations", "--ref", "data/exp,v2.csv", session=SID)
        lines = [json.loads(x) for x in Path(self.graph).read_text(encoding="utf-8").splitlines()[1:]]
        rec = next(x for x in lines if x["id"] == "fetch-more-stations")
        self.assertEqual(rec["ref"], [
            "runs/a/audit.json",
            "runs/a/sync.json",
            "research/a/summary.html",
            "logs/extra1.md",
            "logs/extra2.md",
            "data/exp,v2.csv",
        ])

    def test_on_and_brief_stay_within_combined_9kb_budget_with_long_plugin_path(self):
        # Populate a dense graph + deep (>130-char) symlink path simulating provider userdata roots
        for i in range(18):
            self.rgraph("add", "claim", f"dense-claim-{i}", "--under", "data-q",
                        "--title", f"밀집 주장 {i}",
                        "--text", f"겨울 산간 구간 검증 결과 {i}에서 관측소 오차가 위성 대비 일관되게 낮았다.",
                        "--status", "supported")
        for i in range(10):
            self.rgraph("add", "work", f"dense-work-{i}", "--under", "data-q",
                        "--title", f"밀집 실험 {i}",
                        "--text", f"겨울 산간 구간 검증 실험 {i}의 조건과 결과를 정리한다.",
                        "--status", "running", "--need", "구간별 오차 확인", "--expect", "오차 1.2도 미만",
                        "--ref", f"runs/dense/exp_{i}.json")
            self.rgraph("outcome", f"dense-work-{i}",
                        f"실험 {i}에서 산간 오차가 1.{i % 9}도로 측정돼 기준선 대비 개선이 확인됐다.")
        deep_dir = self.tmp / ("a" * 35) / ("b" * 35) / ("c" * 35) / "plugins"
        deep_dir.mkdir(parents=True)
        link = deep_dir / "research"
        link.symlink_to(ROOT)
        env = {"PLUGIN_ROOT": str(link)}

        out_focused = self.on("data-q", session=SID, env=env)
        self.assertLessEqual(len(out_focused.encode("utf-8")), 9000)
        self.assertIn("질문 지도", out_focused)
        self.assertIn("## 질문 `data-q` [open]", out_focused)
        # Long binary path appears at most 3 times (CLI=, scope, add), not 11 times
        self.assertLessEqual(out_focused.count(f"{link}/bin/rgraph"), 3)

        out_bare = self.on(session="ffffffff-0000-4000-8000-000000000099", env=env)
        self.assertLessEqual(len(out_bare.encode("utf-8")), 9000)
        self.assertIn("### 가지 고르기", out_bare)

        br = self.rgraph("brief", env=env)
        self.assertEqual(br.returncode, 0, br.stderr)
        self.assertLessEqual(len(br.stdout.encode("utf-8")), 9000)
        br_q = self.rgraph("brief", "data-q", env=env)
        self.assertEqual(br_q.returncode, 0, br_q.stderr)
        self.assertLessEqual(len(br_q.stdout.encode("utf-8")), 9000)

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

    def test_refused_done_work_names_commands_that_work(self):
        add = ("add", "work", "late-run", "--title", "Late", "--text", "Late.", "--under", "data-q", "--status")
        refused = self.rgraph(*add, "done").stderr
        self.assertIn("`--status running`", refused)
        command = re.search(r'`rgraph (outcome late-run) "[^"]+" (--done)`', refused)
        self.assertEqual(self.rgraph(*add, "running").returncode, 0)
        r = self.rgraph(*command.group(1).split(), "It finished.", command.group(2))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("`late-run` [done]", r.stdout)

    def test_linking_an_earlier_record_points_to_uses(self):
        add = ("add", "work", "next-run", "--title", "Next", "--text", "Next.", "--under", "data-q")
        for wrong in (("--continues", "compare-sources"), ("--follows", "compare-sources"), ("--from", "compare-sources"),
                      ("--uses", "compare-sources", "try-gbm")):
            r = self.rgraph(*add, *wrong)
            self.assertEqual(r.returncode, 2)
            self.assertIn("`--uses a,b`", r.stderr, wrong)
            self.assertNotIn("위치 인자가 아니라", r.stderr, wrong)
        self.assertIn("위치 인자가 아니라", self.rgraph("add", "work", "next-run", "A bare title").stderr)
        self.assertEqual(self.rgraph(*add, "--uses", "compare-sources,try-gbm").returncode, 0)
        rec = next(json.loads(x) for x in Path(self.graph).read_text().splitlines() if '"next-run"' in x)
        self.assertEqual(rec["uses"], ["compare-sources", "try-gbm"])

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


class WriteFeedbackTest(ProjectCase):
    decision = ("add", "decision", "keep-rule", "--under", "data-q", "--title", "비교 기준",
                "--text", "기준을 유지한다", "--status", "made")

    def test_reason_aliases_and_receipts(self):
        for i, opt in enumerate(("--because", "--reason", "--rationale")):
            args = self.decision if i == 0 else ("set", "keep-rule")
            result = self.rgraph(*args, f"{opt}=조건 {i}")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("[saved] keep-rule", result.stdout)
            record = next(r for r in map(json.loads, Path(self.graph).read_text().splitlines())
                          if r.get("id") == "keep-rule")
            self.assertEqual(record["why"], f"조건 {i}")
            self.assertNotIn(opt[2:], record)

    def test_rejected_write_and_missing_id(self):
        before = Path(self.graph).read_bytes()
        for flags in [(), ("--why", "a", "--because", "b"), ("--whyy", "a")]:
            result = self.rgraph(*self.decision, *flags)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("--why", result.stderr)
            self.assertNotIn("[saved]", result.stdout)
        for ids in ["data-q,keep-rule", "", ","]:
            check = self.rgraph("check", "--ids", ids)
            self.assertNotEqual(check.returncode, 0)
            self.assertNotIn("위반 없음", check.stdout)
        self.assertEqual(Path(self.graph).read_bytes(), before)

    def test_write_then_check(self):
        for extra in [(), ("--because", "조건 일치")]:
            result = subprocess.run(
                ["sh", "-c", '"$@" && "$1" check --ids keep-rule', "sh", str(RGRAPH), *self.decision, *extra],
                cwd=self.project, env=self.env, capture_output=True, text=True, timeout=30,
            )
            self.assertEqual(result.returncode == 0, bool(extra), result.stderr)
            self.assertEqual("[saved] keep-rule" in result.stdout, bool(extra))
            self.assertEqual("위반 없음" in result.stdout, bool(extra))

    def test_option_hints_are_scoped(self):
        for cmd, typo, expected in [("find", "--limt", "--limit"), ("apply", "--dryrun", "--dry-run"),
                                    ("check", "--id", "--ids"), ("where", "--jsno", "--json")]:
            result = self.rgraph(cmd, typo)
            self.assertEqual(result.returncode, 2)
            self.assertIn(expected, result.stderr.split("error:")[-1])
        self.assertNotEqual(self.rgraph("set", "data-q", "--reason", "why").returncode, 0)


if __name__ == "__main__":
    unittest.main()
