//! `rgraph`: the research graph CLI (`graph.jsonl`, schema `research-graph/v3`).
//! Text output for the agent, Korean framing, atomic locked writes with immediate validation.

mod apply;
mod base;
mod check;
mod conv;
mod find;
mod graph;
mod hooks;
mod mcp;
mod sessions;
mod setup;
mod splice;
mod survey;
mod text;
mod where_cmd;
mod workspace;

use apply::{append_detail_line, clean_id, parse_replace, parse_show, push_refs, push_shows, push_unique, push_unique_bears};
use base::{Error, Result};
use conv::{Agent, Caller};
use graph::{load, Bear, Dated, Outcome, Record, SCHEMA};
use indexmap::IndexMap;
use sessions::New;
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::exit;

// --- arguments ---------------------------------------------------------------------------------

const TOP_USAGE: &str = "usage: rgraph [-h] [-V] [--graph GRAPH]
              {init,on,off,rules,outline,scope,show,where,brief,find,add,outcome,position,set,apply,check,splice,switch,survey,hook,setup,mcp}
              ...
";

const TOP_HELP: &str = "
연구 그래프(graph.jsonl v3)를 읽고 쓰는 CLI

positional arguments:
  {init,on,off,rules,outline,scope,show,where,brief,find,add,outcome,position,set,apply,check,splice,switch,survey,hook,setup,mcp}
    init                새 graph.jsonl과 루트 질문 생성
    on                  이 대화의 연구 모드를 켜고 규칙·지도·현황/범위를 출력
    off                 이 대화의 연구 모드를 끔
    rules               현재 대화의 연구 모드 규칙만 읽기 전용으로 출력
    outline             질문 지도
    scope               한 질문의 범위
    show                기록 상세 (기본 긴 본문·이전 이력 접음, --full로 전부)
    where               현재 대화의 프로젝트 내 위치·목적·접점 (--json [--compact])
    brief               읽기 전용 프로젝트 현황 (지도·최전선·현황; 질문을 지정하면 `scope`와 같음)
    find                키워드·종류·상태·분기·ref·기간으로 그래프 검색 (--offset 페이지, --json)
    add                 새 기록 추가 (question|claim|work|decision)
    outcome             Work에 결과 추가 또는 기존 항목 수정 (--amend <번호|oN>)
    position            Question에 현재 입장 추가, 유지 확인(--hold) 또는 문장 제자리 수정(--amend)
    set                 기존 기록의 필드/상태 갱신 (--append-detail로 detail 누적, --rm-ref·--rm-uses로 항목 삭제)
    apply               여러 기록 변경을 단일 lock으로 원자적 일괄 적용 (JSON stdin/파일, --schema)
    check               규칙 위반 및 권고 검사 (--all로 묶인 권고 전부 표시)
    splice              JSONL 기록 조각을 초안에 id로 끼워 넣음 (--graph <초안>)
    switch              검증된 초안을 lock 안에서 지문 확인 후 대상 graph.jsonl로 원자 교체
    survey              초기 임포트/정리 전 프로젝트 현황 조사 (지문 포함)
    hook                에이전트 훅 진입점
    setup               에이전트별 플러그인 설치 여부 (--apply: Antigravity 등록)
    mcp                 선택적 stdio MCP 서버 (rgraph_brief · rgraph_find · rgraph_apply)

options:
  -h, --help            show this help message and exit
  -V, --version         CLI 버전 출력
  --graph GRAPH         graph.jsonl 경로 (없으면 이 대화의 그래프, 그다음 작업 폴더에서 찾음)
";

#[derive(Clone, Copy, PartialEq)]
enum Nargs {
    One,
    Optional,
    Any,
    Some,
}

struct Spec {
    name: &'static str,
    positionals: &'static [(&'static str, Nargs)],
    flags: &'static [&'static str],
    options: &'static [&'static str],
    usage: &'static str,
    positional_help: &'static str,
    option_help: &'static str,
}

const fn spec(name: &'static str, positionals: &'static [(&'static str, Nargs)], flags: &'static [&'static str],
              options: &'static [&'static str], usage: &'static str, positional_help: &'static str, option_help: &'static str) -> Spec {
    Spec { name, positionals, flags, options, usage, positional_help, option_help }
}

const RECORD_OPTS: &[&str] = &["--title", "--text", "--under", "--status", "--at", "--need", "--expect", "--by", "--why",
                               "--on", "--replaces", "--uses", "--ref", "--was", "--body", "--detail", "--append-detail",
                               "--supported-by", "--weakened-by"];
const SET_OPTS: &[&str] = &["--title", "--text", "--under", "--status", "--at", "--need", "--expect", "--by", "--why",
                            "--on", "--replaces", "--uses", "--ref", "--was", "--body", "--detail", "--append-detail",
                            "--supported-by", "--weakened-by", "--rm-ref", "--rm-uses"];

const SPECS: [Spec; 23] = [
    spec("workspace", &[("action", Nargs::One)], &[], &[], "usage: rgraph workspace status|share|import|export|flush\n", "  action\n", ""),
    spec("init", &[("root_id", Nargs::One)], &[], &["--title", "--text", "--project", "--at"],
         "usage: rgraph init [-h] [--graph GRAPH] [--project NAME] [--title TITLE] --text TEXT root_id\n",
         "  root_id\n", "  --title TITLE  짧은 제목 (30자 이하 권장, 40자 초과 시 경고)\n  --text TEXT    루트 질문 문장\n  --project NAME 프로젝트 이름\n  --at DATE      YYYY-MM-DD (생략 시 로컬 오늘 날짜)\n"),
    spec("on", &[("question", Nargs::Any)], &["--no-rules"], &[],
         "usage: rgraph on [-h] [--graph GRAPH] [--no-rules] [question ...]\n",
         "  question\n", "  --no-rules     규칙·지도 반복 출력 생략 (초점 전환·범위 로드용)\n"),
    spec("off", &[], &[], &[], "usage: rgraph off [-h] [--graph GRAPH]\n", "", ""),
    spec("rules", &[], &[], &[], "usage: rgraph rules [-h] [--graph GRAPH]\n", "", ""),
    spec("outline", &[], &[], &[], "usage: rgraph outline [-h] [--graph GRAPH]\n", "", ""),
    spec("scope", &[("question", Nargs::One)], &["--full"], &[], "usage: rgraph scope [-h] [--graph GRAPH] [--full] question\n",
         "  question\n", "  --full         예산 없이 전부\n"),
    spec("show", &[("ids", Nargs::Some)], &["--full"], &[], "usage: rgraph show [-h] [--graph GRAPH] [--full] ids [ids ...]\n",
         "  ids\n", "  --full         body/detail 전문 및 전체 position·outcome 이력 포함\n"),
    spec("where", &[], &["--json", "--compact"], &[], "usage: rgraph where [-h] [--graph GRAPH] [--json] [--compact]\n",
         "", "  --json         JSON으로 출력 (research-where·research-explain 스킬용)\n  --compact      --json과 함께 사용: 중복 제거 + 9 KB 하드 상한\n"),
    spec("brief", &[("question", Nargs::Any)], &[], &[], "usage: rgraph brief [-h] [--graph GRAPH] [question ...]\n",
         "  question       선택: 특정 질문 id 또는 키워드 (지정하면 `rgraph scope`와 같은 가지 화면)\n", ""),
    spec("find", &[("query", Nargs::Any)], &["--json"],
         &["--kind", "--status", "--under", "--ref", "--since", "--until", "--limit", "--offset"],
         "usage: rgraph find [-h] [--graph GRAPH] [--kind K] [--status S] [--under Q] [--ref P] [--since DATE] [--until DATE] [--limit N] [--offset N] [--json] [query ...]\n",
         "  query          선택: 공백 구분 검색어 (AND 매칭)\n",
         "  --kind K       question|claim|work|decision (반복·쉼표 가능)\n  --status S     상태 필터 (반복·쉼표 가능)\n  --under Q      특정 Question 및 하위 분기로 제한\n  --ref P        ref/shows 경로 부분 일치\n  --since DATE   YYYY-MM-DD 이후\n  --until DATE   YYYY-MM-DD 이전\n  --limit N      최대 출력 수 (기본 20, 1~200; 200 초과는 오류)\n  --offset N     앞에서 건너뛸 결과 수 (기본 0; 다음 페이지는 안내된 `--offset` 또는 JSON `next_offset`)\n  --json         구조화 JSON 출력 (total·offset·limit·shown·omitted·next_offset·graph_hash·results)\n"),
    spec("add", &[("kind", Nargs::One), ("id", Nargs::One)], &[], RECORD_OPTS,
         "usage: rgraph add [-h] [--graph GRAPH] kind id [--title TITLE] --text TEXT [--under Q] [--why TEXT] ...\n",
         "  kind           question|claim|work|decision\n  id             소문자 kebab-case id\n",
         "  --title TITLE  짧은 제목 (2~6단어, 30자 이하 권장, 40자 초과 시 경고)\n  --text TEXT    한 문장 (90자 이하 권장, 최대 160자)\n  --under Q      속한 Question id\n  --supported-by W Claim 전용: 지지 근거 Work id (`w` 또는 `w#oN`, --status 생략 시 supported 자동 설정)\n  --weakened-by W  Claim 전용: 약화 근거 Work id (`w` 또는 `w#oN`, --status 생략 시 weakened 자동 설정)\n  --why TEXT     Decision made 사유 (별칭 --because, --reason, --rationale)\n  --uses ID      이어받는 앞 기록 id (반복·쉼표 가능)\n  --need/--expect/--by/--on/--replaces/--ref/--was/--body/--detail\n"),
    spec("outcome", &[("work", Nargs::One), ("text", Nargs::Optional)], &["--done", "--no-keep-detail"],
         &["--at", "--supports", "--weakens", "--unlink", "--shows", "--ref", "--detail", "--amend", "--expect-hash"],
         "usage: rgraph outcome [-h] [--graph GRAPH] [--amend N|oN] [--expect-hash H] [--done] [--supports C] [--weakens C] [--unlink C] [--shows S] [--detail TEXT] work [text]\n",
         "  work           Work id\n  text           결과 한 문장 (--amend에서는 생략 가능)\n",
         "  --at DATE      YYYY-MM-DD (생략 시 로컬 오늘 날짜)\n  --amend N|oN   기존 outcome #N 또는 id(`o1`) 제자리 수정 (`rgraph show --full` 확인)\n  --expect-hash  --amend 대상의 [hash] 확인값 (동시 수정 충돌 방지)\n  --no-keep-detail --amend 문장 교체 시 원문을 detail에 보존하지 않음\n  --done         Work status를 done으로 변경\n  --supports C   지지하는 Claim id (반복 가능)\n  --weakens C    약화하는 Claim id (반복 가능)\n  --unlink C     --amend 대상과 Claim의 잘못된 연결 해제 (반복 가능, 방향을 바꿀 때는 --supports/--weakens와 함께)\n  --shows S      `<supports|weakens|context>|경로|설명` (반복 가능, 경로는 --ref처럼 프로젝트 루트 기준)\n  --ref PATH     참고 보고서/로그 경로 (프로젝트 루트 기준, 반복 가능)\n  --detail TEXT  세부 수치·플래그 (기존 detail 뒤에 덧붙임)\n"),
    spec("position", &[("question", Nargs::One), ("text", Nargs::Optional)], &["--hold", "--no-keep-detail"],
         &["--at", "--covers", "--amend", "--expect-hash"],
         "usage: rgraph position [-h] [--graph GRAPH] [--hold] [--at DATE] [--covers REFS] [--amend N|latest [--expect-hash H] [--no-keep-detail]] question [text]\n",
         "  question       Question id\n  text           현재 입장 문장 (--hold 사용 시 생략, --amend 시 새 문장)\n",
         "  --hold         새 결과 검토 후 기존 입장이 그대로 유효함을 기록 (이력 중복 방지)\n  --at DATE      YYYY-MM-DD (생략 시 로컬 오늘 날짜)\n  --covers REFS  검토 완료한 결과 ref (예: `w1#o2`, none은 추가 확인 없음, 생략 시 직접 결과 전체 검토)\n  --amend N|latest 기존 position #N의 문장만 제자리 수정 (at·covers 유지, 검토로 치지 않음; 예: `rgraph position <q> --amend 3 \"새 문장\"`, #번호·[hash]는 `rgraph show <q> --full`)\n  --expect-hash  --amend 대상의 [hash] 확인값 (position이 여러 건이면 latest에 필요)\n  --no-keep-detail --amend 문장 교체 시 원문을 Question detail에 보존하지 않음\n"),
    spec("set", &[("id", Nargs::One)], &[], SET_OPTS,
         "usage: rgraph set [-h] [--graph GRAPH] id [--status S] [--title TITLE] [--text TEXT] [--append-detail TEXT] [--ref P] [--rm-ref P] [--uses ID] [--rm-uses ID] ...\n",
         "  id             대상 기록 id\n",
         "  --supported-by W Claim 전용: 지지 근거 Work id (`w` 또는 `w#oN`, 반복 가능)\n  --weakened-by W  Claim 전용: 약화 근거 Work id (`w` 또는 `w#oN`, 반복 가능)\n  --rm-ref P     ref에서 정확히 일치하는 항목 삭제 (반복 가능, 쉼표로 나누지 않음, --ref 추가보다 먼저 적용)\n  --rm-uses ID   잘못 이은 앞 기록 연결 해제 (반복 가능)\n  --why TEXT     Decision made 사유 (별칭 --because, --reason, --rationale)\n  --title/--text/--under/--need/--expect/--by/--on/--replaces/--uses/--ref/--was/--body/--detail/--append-detail\n  문자열 필드(--title·--text·--status·--under·--need·--expect·--by·--why·--body·--detail·--at)는 덮어쓰고, 목록 필드(--on·--uses·--was·--replaces·--ref·--append-detail)는 기존 값 뒤에 추가합니다 (삭제는 --rm-ref·--rm-uses)\n  `set`은 상태를 자동으로 바꾸지 않음: --supported-by/--weakened-by로 근거를 이어도 Claim 상태는 --status로 직접 정합니다\n"),
    spec("apply", &[("file", Nargs::Optional)], &["--schema", "--dry-run", "--maintenance"], &[],
         "usage: rgraph apply [-h] [--graph GRAPH] [--schema] [--dry-run] [--maintenance] [file]\n",
         "  file           JSON 파일 경로 (생략 또는 `-`이면 stdin에서 읽음)\n",
         "  --schema       지원하는 JSON 스키마와 최소 예시 출력\n  --maintenance  현재 연구 방향을 유지하며 정리\n  --dry-run      검증만 수행하고 그래프를 수정하지 않음\n"),
    spec("check", &[], &["--all"], &["--ids"], "usage: rgraph check [-h] [--graph GRAPH] [--ids IDS] [--all]\n",
         "", "  --ids IDS      쉼표로 구분한 id만 (없는 id는 실패)\n  --all          묶인 권고와 조상 낡음 경고를 모두 펼쳐서 출력\n"),
    spec("splice", &[("fragments", Nargs::Some)], &[], &["--expect-hash"],
         "usage: rgraph splice [-h] --graph GRAPH [--expect-hash H] fragments [fragments ...]\n",
         "  fragments\n", "  --expect-hash  대상 그래프의 12자리 SHA-1 지문 확인값\n"),
    spec("switch", &[("draft", Nargs::One)], &["--keep-draft"], &["--expect-hash", "--backup"],
         "usage: rgraph switch [-h] --graph GRAPH [--expect-hash H|none] [--backup PATH] [--keep-draft] draft\n",
         "  draft          검증된 초안 파일 경로 (예: research/graph.draft.jsonl)\n",
         "  --expect-hash  대상 그래프의 12자리 SHA-1 지문 또는 신규 생성 시 `none`\n  --backup PATH  교체 전 기존 graph.jsonl 백업 경로\n  --keep-draft   교체 후 초안 파일을 삭제하지 않음\n"),
    spec("survey", &[("dir", Nargs::Optional)], &[], &[], "usage: rgraph survey [-h] [dir]\n", "  dir\n", ""),
    spec("hook", &[("event", Nargs::One)], &[], &["--agent"],
         "usage: rgraph hook [-h] [--agent {antigravity}] {session-start,prompt,session-end}\n",
         "  {session-start,prompt,session-end}\n",
         "  --agent {antigravity}\n                        훅을 부른 에이전트\n"),
    spec("setup", &[("plugin", Nargs::Optional)], &["--apply"], &[], "usage: rgraph setup [-h] [--apply] [plugin]\n",
         "  plugin         플러그인 폴더 (없으면 Claude Code가 받아 둔 마켓플레이스의 plugin/)\n",
         "  --apply        Antigravity에 설치: 자기 홈에는 링크, T3 프로필마다 복사본\n"),
    spec("mcp", &[], &[], &[], "usage: rgraph mcp [-h]\n", "", ""),
];

fn help(s: &Spec) -> String {
    let w = if s.name == "hook" { 22 } else { 15 };
    let positional = if s.positional_help.is_empty() { String::new() } else { format!("\npositional arguments:\n{}", s.positional_help) };
    let statuses = if s.options.contains(&"--status") {
        format!("  {:<w$}상태 ({})\n", "--status S", graph::status_summary())
    } else {
        String::new()
    };
    format!("{}{positional}\noptions:\n  {:<w$}show this help message and exit\n  {:<w$}graph.jsonl 경로 (없으면 이 대화의 그래프, 그다음 작업 폴더에서 찾음)\n{}{}",
            s.usage, "-h, --help", "--graph GRAPH", statuses, s.option_help)
}

fn usage_error(usage: &str, prog: &str, msg: &str) -> ! {
    eprint!("{usage}");
    eprintln!("{prog}: error: {msg}");
    exit(2)
}

struct Args {
    reason_alias: bool,
    cmd: &'static str,
    graph: Option<String>,
    positionals: HashMap<&'static str, Vec<String>>,
    flags: HashSet<&'static str>,
    options: HashMap<&'static str, Vec<String>>,
}

impl Args {
    fn one(&self, name: &str) -> Option<&str> {
        self.positionals.get(name).and_then(|v| v.first()).map(String::as_str)
    }

    fn many(&self, name: &str) -> &[String] {
        self.positionals.get(name).map_or(&[], Vec::as_slice)
    }

    fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }

    fn option(&self, name: &str) -> Option<&str> {
        self.options.get(name).and_then(|v| v.last()).map(String::as_str)
    }

    fn option_all(&self, name: &str) -> &[String] {
        self.options.get(name).map_or(&[], Vec::as_slice)
    }
}

// Only suggest one unambiguous edit. Never autocorrect a flag that can mutate data.
fn nearby_option<'a>(spec: &'a Spec, input: &str) -> Option<&'a str> {
    if !input.starts_with("--") || !input.is_ascii() {
        return None;
    }
    let mut choices = spec.options.iter().chain(spec.flags).chain(["--graph"].iter()).copied().filter(|opt| {
        let (mut x, mut y) = (input.as_bytes(), opt.as_bytes());
        if x.len().abs_diff(y.len()) > 1 || x == y { return false; }
        if x.len() < y.len() { std::mem::swap(&mut x, &mut y); }
        let i = x.iter().zip(y).take_while(|(a,b)| a == b).count();
        if x.len() != y.len() { return x[i+1..] == y[i..]; }
        x[i + 1..] == y[i + 1..]
            || (i + 1 < x.len() && x[i] == y[i + 1] && x[i + 1] == y[i] && x[i + 2..] == y[i + 2..])
    });
    let first = choices.next()?;
    choices.next().is_none().then_some(first)
}

fn parse_args(argv: &[String]) -> Args {
    let mut graph = None;
    let mut i = 0;
    while let Some(a) = argv.get(i) {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{TOP_USAGE}{TOP_HELP}");
                exit(0)
            }
            "-V" | "--version" => {
                println!("rgraph {}", env!("CARGO_PKG_VERSION"));
                exit(0)
            }
            "--graph" => {
                i += 1;
                match argv.get(i) {
                    Some(v) if !v.starts_with('-') => graph = Some(v.clone()),
                    _ => usage_error(TOP_USAGE, "rgraph", "argument --graph: expected one argument"),
                }
            }
            s if s.starts_with("--graph=") => graph = Some(s["--graph=".len()..].to_string()),
            s if s.starts_with('-') && s != "-" => usage_error(TOP_USAGE, "rgraph", &format!("unrecognized arguments: {s}")),
            _ => break,
        }
        i += 1;
    }
    let Some(cmd) = argv.get(i) else { usage_error(TOP_USAGE, "rgraph", "the following arguments are required: cmd") };
    let Some(spec) = SPECS.iter().find(|s| s.name == cmd) else {
        let names: Vec<String> = SPECS.iter().map(|s| format!("'{}'", s.name)).collect();
        let lowered = cmd.to_ascii_lowercase();
        let kind_hint;
        let cmd_hint = match lowered.as_str() {
            "question" | "claim" | "work" | "decision" => {
                kind_hint = format!(" (힌트: 새 기록 추가는 `rgraph add {lowered} <id> --title \"…\" --text \"…\" --under <질문>`)");
                kind_hint.as_str()
            }
            "decide" => {
                " (힌트: 결정 기록은 `rgraph add decision <id> --title \"…\" --text \"…\" --under <질문> --by user --why \"…\"`)"
            }
            "edit" | "update" | "modify" | "change" => {
                " (힌트: 기존 기록 수정은 `rgraph set <id> [--status S] [--title \"…\"] [--text \"…\"] [--append-detail \"…\"]`)"
            }
            "link" | "connect" | "bear" | "bears" => {
                " (힌트: 근거 연결은 `rgraph set <claim> --supported-by <work>` 또는 `rgraph outcome <work> --amend <번호> --supports <claim>`)"
            }
            "list" | "ls" | "search" | "grep" | "query" => {
                " (힌트: 검색·필터는 `rgraph find [검색어] [--kind K] [--status S]`, 전체 지도는 `rgraph outline`)"
            }
            "log" | "record" | "result" | "add-outcome" => {
                " (힌트: 실험 결과 기록은 `rgraph outcome <work-id> \"…\" [--supports C] [--done]`)"
            }
            "status" | "summary" | "review" => {
                " (힌트: 프로젝트 현황은 `rgraph brief`, 한 가지는 `rgraph scope <질문>`, 세션 위치는 `rgraph where`)"
            }
            "batch" | "tx" | "transaction" => {
                " (힌트: 원자적 일괄 쓰기는 `rgraph apply --schema`)"
            }
            _ => "",
        };
        usage_error(
            TOP_USAGE,
            "rgraph",
            &format!("argument cmd: invalid choice: '{cmd}' (choose from {}){cmd_hint}", names.join(", ")),
        );
    };
    let prog = format!("rgraph {}", spec.name);
    let mut a = Args { reason_alias: false, cmd: spec.name, graph, positionals: HashMap::new(), flags: HashSet::new(), options: HashMap::new() };
    let (mut rest, mut unknown) = (Vec::new(), Vec::new());
    let mut only_positional = false;
    let args = &argv[i + 1..];
    let mut j = 0;
    while let Some(arg) = args.get(j) {
        j += 1;
        if only_positional || arg == "-" || !arg.starts_with('-') {
            rest.push(arg.clone());
            continue;
        }
        if arg == "--" {
            only_positional = true;
            continue;
        }
        if arg == "-h" || arg == "--help" {
            print!("{}", help(spec));
            exit(0)
        }
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let name = if spec.options.contains(&"--why") && matches!(name, "--because" | "--reason" | "--rationale") {
            a.reason_alias = true;
            "--why"
        } else { name };
        if name == "--why" && a.option("--why").is_some() {
            usage_error(spec.usage, &prog, "결정 사유는 --why 또는 별칭 중 하나로 한 번만 지정하세요");
        }
        if let Some(&opt) = ["--graph"].iter().chain(spec.options).find(|o| **o == name) {
            let value = match inline {
                Some(v) => v,
                None => match args.get(j) {
                    Some(v) if !(v == "-h" || (v.starts_with("--") && !v.contains(char::is_whitespace))) => {
                        j += 1;
                        v.clone()
                    }
                    _ => usage_error(spec.usage, &prog, &format!("argument {opt}: expected one argument")),
                },
            };
            if opt == "--graph" {
                a.graph = Some(value);
            } else {
                if opt == "--agent" && value != "antigravity" {
                    usage_error(spec.usage, &prog, &format!("argument --agent: invalid choice: '{value}' (choose from 'antigravity')"));
                }
                a.options.entry(opt).or_default().push(value);
            }
        } else if let Some(&flag) = spec.flags.iter().find(|f| **f == name && inline.is_none()) {
            a.flags.insert(flag);
        } else {
            unknown.push(arg.clone());
        }
    }
    let mut rest = rest.into_iter().peekable();
    let mut missing = Vec::new();
    for &(name, nargs) in spec.positionals {
        let taken: Vec<String> = match nargs {
            Nargs::One | Nargs::Optional => rest.next().into_iter().collect(),
            Nargs::Any | Nargs::Some => rest.by_ref().collect(),
        };
        if taken.is_empty() && matches!(nargs, Nargs::One | Nargs::Some) {
            missing.push(name);
        }
        if name == "event" {
            if let Some(e) = taken.first().filter(|e| !hooks::EVENTS.contains(&e.as_str())) {
                let names: Vec<String> = hooks::EVENTS.iter().map(|n| format!("'{n}'")).collect();
                usage_error(spec.usage, &prog, &format!("argument event: invalid choice: '{e}' (choose from {})", names.join(", ")));
            }
        }
        a.positionals.insert(name, taken);
    }
    if !missing.is_empty() {
        usage_error(spec.usage, &prog, &format!("the following arguments are required: {}", missing.join(", ")));
    }
    if a.reason_alias && a.cmd == "add" && !a.one("kind").is_some_and(|k| k.eq_ignore_ascii_case("decision")) {
        usage_error(spec.usage, &prog, "사유 별칭은 Decision 전용입니다. Work 목적은 --need로 지정하세요");
    }
    unknown.extend(rest);
    if !unknown.is_empty() {
        let flags: Vec<&str> = unknown.iter().map(|u| u.split('=').next().unwrap_or(u.as_str())).collect();
        let hint = if spec.name == "outcome" && flags.contains(&"--show") {
            r#" (그림마다 --shows "supports|figs/plot.png|핵심 비교" 형식으로 지정하세요. 방향은 supports, weakens, context 중 하나입니다.)"#
        } else if matches!(spec.name, "add" | "set")
            && flags.iter().any(|f| matches!(*f, "--bears" | "--supports" | "--weakens"))
        {
            " (힌트: Claim에 근거 Work를 연결하려면 --supported-by <work-id> / --weakened-by <work-id>를 쓰거나, `rgraph outcome <work-id> --amend <번호> --supports <claim-id>`를 쓰세요)"
        } else if spec.name == "outcome" && flags.iter().any(|f| *f == "--status") {
            " (힌트: 완료 표시는 `--done` 플래그를 쓰세요. 상태 직접 변경은 `rgraph set <work-id> --status …`)"
        } else if spec.name == "outcome" && flags.iter().any(|f| matches!(*f, "--text" | "--summary" | "--msg" | "--message")) {
            " (힌트: 결과 문장은 플래그 없이 위치 인자로 넘깁니다: `rgraph outcome <work-id> \"결과 문장\" [--done]`)"
        } else if spec.name == "add" && flags.iter().any(|f| *f == "--id") {
            " (힌트: id는 플래그가 아니라 위치 인자입니다: `rgraph add <kind> <id> --title \"…\" --text \"…\" --under <질문>`)"
        } else if spec.name == "add" && flags.iter().any(|f| matches!(*f, "--parent" | "--question" | "--for" | "--q")) {
            " (힌트: 소속 질문은 `--under <question-id>`로 지정합니다)"
        } else if spec.name == "add" && flags.iter().any(|f| matches!(*f, "--summary" | "--desc" | "--description" | "--hypothesis")) {
            " (힌트: 기록 본문은 `--text \"…\"`로 지정합니다)"
        } else if matches!(spec.name, "add" | "set" | "outcome")
            && flags.iter().any(|f| matches!(*f, "--log" | "--file" | "--path" | "--refs"))
        {
            " (힌트: 로그·보고서 경로는 `--ref <경로>`로 지정합니다 — 여러 경로는 `--ref`를 반복)"
        } else if spec.name == "position" && flags.iter().any(|f| matches!(*f, "--text" | "--summary")) {
            " (힌트: 입장 문장은 위치 인자입니다: `rgraph position <question-id> \"…\"`, 기존 입장 유지는 `--hold`)"
        } else if spec.name == "find" && flags.iter().any(|f| matches!(*f, "--type" | "--record-type")) {
            " (힌트: 종류 필터는 `--kind <question|claim|work|decision>`입니다)"
        } else if spec.name == "find" && flags.iter().any(|f| matches!(*f, "--page" | "--skip")) {
            " (힌트: 페이지 이동은 `--offset <N>`입니다)"
        } else if spec.name == "find" && flags.iter().any(|f| *f == "--full") {
            " (힌트: `find`에는 `--full`이 없습니다 — 기계 읽기는 `--json`, 개별 기록 전문은 `rgraph show <id> --full`)"
        } else if spec.name == "set" && flags.iter().any(|f| matches!(*f, "--remove-ref" | "--replace-ref" | "--clear-ref")) {
            " (힌트: ref 제거는 `--rm-ref <경로>`입니다)"
        } else if spec.name == "add" && flags.iter().any(|f| *f == "--rm-ref") {
            " (힌트: `--rm-ref`는 기존 기록용입니다: `rgraph set <id> --rm-ref <경로>`)"
        } else if matches!(spec.name, "add" | "set")
            && (flags.iter().any(|f| matches!(*f, "--continues" | "--follows" | "--from"))
                || (!a.option_all("--uses").is_empty() && unknown.iter().all(|u| graph::valid_id(u))))
        {
            " (힌트: 이어받는 앞 기록은 `--uses <id>`로 지정합니다 — 여러 개는 `--uses a,b` 또는 `--uses`를 반복)"
        } else if spec.name == "add" && unknown.iter().all(|u| !u.starts_with('-')) {
            " (힌트: `add`의 제목과 본문은 위치 인자가 아니라 `--title \"…\" --text \"…\"` 옵션으로 넘깁니다)"
        } else {
            ""
        };
        let extra = if !hint.is_empty() {
            String::new()
        } else if a.one("kind").is_some_and(|k| k.eq_ignore_ascii_case("decision")) {
            r#" (예: rgraph add decision d --under q --title "기준" --text "기준 유지" --why "조건 일치")"#.to_string()
        } else if let Some(opt) = flags.iter().find_map(|f| nearby_option(spec, f)) {
            format!(" (힌트: {prog} {opt} 확인)")
        } else {
            format!(" ({prog} --help)")
        };
        usage_error(spec.usage, &prog, &format!("unrecognized arguments: {}{hint}{extra}", unknown.join(" ")));
    }
    a
}

// --- where things are ----------------------------------------------------------------------------

fn entry() -> PathBuf {
    let exe = base::exe();
    let named = ["CLAUDE_PLUGIN_ROOT", "PLUGIN_ROOT"].iter().filter_map(std::env::var_os).map(|r| PathBuf::from(r).join("bin").join("rgraph"));
    let beside = exe.parent().and_then(Path::parent).map(|d| d.join("rgraph"));
    named.chain(beside).find(|l| l.is_file() && *l != exe).unwrap_or(exe)
}

fn rgraph_command() -> String {
    let p = entry().to_string_lossy().into_owned();
    if base::needs_quotes(&p) { format!("\"{p}\"") } else { p }
}

fn path_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn resolve_graph(explicit: Option<&str>, caller: &Caller) -> Result<String> {
    if let Some(p) = explicit {
        let path=base::realpath(Path::new(p));
        if !path.ends_with("research-memory-v1/research/graph.jsonl"){workspace::client(&path);}
        return Ok(path_string(&workspace::resolve(&path)));
    }
    if let Some(known) = sessions::find(caller).map(|f| f.graph).filter(|g| Path::new(g).exists()) {
        return Ok(known);
    }
    let cwd = base::cwd();
    let found = graph::find_under(&cwd);
    match found.as_slice() {
        [one] => Ok(path_string(&base::realpath(one))),
        [] => Err(Error::cli("이 작업 폴더 아래에서 graph.jsonl(schema: research-graph/v3)을 찾지 못했습니다. --graph <경로>로 지정하거나 `rgraph init`으로 만드세요.")),
        many => {
            let listed: Vec<String> = many.iter().map(|p| p.strip_prefix(&cwd).unwrap_or(p).display().to_string()).collect();
            Err(Error::cli(format!("graph.jsonl이 여러 개입니다: {}. --graph <경로>로 하나를 고르세요.", listed.join(", "))))
        }
    }
}

fn acting(graph: &str, caller: &Caller) -> Result<Option<sessions::Active>> {
    let a = sessions::active(caller, false)?.filter(|a| a.graph == graph);
    if let Some(a) = a.as_ref().filter(|a| a.newcomer) {
        let g = load(graph)?;
        let focus_q = where_cmd::session_focus(&g, &a.session).active.into_iter().next();
        say(&text::rules(
            &rgraph_command(),
            graph,
            focus_q.as_deref().or_else(|| a.session.question()),
            &a.session.key.short(),
        ));
        if let Some(id) = focus_q {
            if text::integrity_guard(&g).is_none() { say(&text::recovery(&g, &id, 1500)); }
        }
        say("");
    }
    Ok(a)
}

fn log_read(a: Option<&sessions::Active>, ids: &[String]) -> Result<()> {
    match a {
        Some(a) if !ids.is_empty() => sessions::append(&a.graph, &a.session.key, New::Read(ids)),
        _ => Ok(()),
    }
}

/// Logs a write event after an atomic graph save; never fails the CLI command if session logging
/// errors (the graph is already durably saved, so exiting 1 would trigger duplicate retries).
fn log_write_nonfatal(
    graph: &str,
    caller: &Caller,
    a: Option<&sessions::Active>,
    ids: &[String],
    primary: Option<&str>,
    hash: Option<&str>,
    maintenance: bool,
    outcomes: &[String],
) {
    saved(primary.or_else(|| ids.first().map(String::as_str)), ids.len());
    if let Some(active) = a.filter(|a| !maintenance && a.session.hook_unconfirmed()) {
        let count = active.session.events.iter().rev().take_while(|e| e.e!="joined" && e.e!="on")
            .filter(|e| e.e=="write" && !e.maintenance).count();
        if count.is_power_of_two() {
            eprintln!("rgraph: 프롬프트 훅 미확인 — rgraph rules 및 rgraph where --json --compact로 맥락을 복원하세요.");
        }
    }
    if let Err(e) = sessions::log_write_any(graph, caller, a, ids, primary, hash, maintenance, outcomes) {
        eprintln!("rgraph: 경고: 그래프는 저장했지만 세션 로그 기록 실패: {e}");
    }
}

fn saved(id: Option<&str>, count: usize) {
    let more = if count > 1 { format!(" +{}", count - 1) } else { String::new() };
    say(&format!("[saved] {}{more}", id.unwrap_or("graph")));
}

fn say(text: &str) {
    let _ = writeln!(io::stdout().lock(), "{text}");
}

// --- helpers for write commands ---------------------------------------------------------------

fn apply_record_options(r: &mut Record, a: &Args, graph_path: &str) -> Result<()> {
    if let Some(t) = a.option("--title") {
        r.title = Some(base::strip(t).to_string()).filter(|s| !s.is_empty());
    }
    if let Some(t) = a.option("--text") {
        r.text = base::strip(t).to_string();
    }
    if let Some(u) = a.option("--under") {
        let u = clean_id(u);
        r.under = (!u.is_empty()).then_some(u);
    }
    if let Some(s) = a.option("--status") {
        r.status = base::strip(s).to_string();
    }
    if let Some(d) = a.option("--at") {
        r.at = base::strip(d).to_string();
    }
    if let Some(v) = a.option("--need") {
        r.need = Some(base::strip(v).to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = a.option("--expect") {
        apply::check_expect_immutable(r, Some(v))?;
        r.expect = Some(base::strip(v).to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = a.option("--by") {
        r.by = Some(base::strip(v).to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = a.option("--why") {
        r.why = Some(base::strip(v).to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = a.option("--body") {
        r.body = Some(base::strip(v).to_string()).filter(|s| !s.is_empty());
    }
    if let Some(v) = a.option("--detail") {
        r.detail = Some(base::strip(v).to_string()).filter(|s| !s.is_empty());
    }
    let today = base::today();
    for raw in a.option_all("--append-detail") {
        let v = base::strip(raw);
        if !v.is_empty() {
            let line = if v.starts_with('[') { v.to_string() } else { format!("[{today}] {v}") };
            append_detail_line(r, &line);
        }
    }
    push_unique(&mut r.on, a.option_all("--on"), true);
    push_unique(&mut r.uses, a.option_all("--uses"), true);
    push_unique(&mut r.was, a.option_all("--was"), true);
    push_refs(&mut r.refs, a.option_all("--ref"), graph_path);
    for raw in a.option_all("--replaces") {
        let rep = parse_replace(raw)?;
        if let Some(existing) = r.replaces.iter_mut().find(|x| x.id == rep.id) {
            if rep.why.is_some() {
                existing.why = rep.why;
            }
        } else {
            r.replaces.push(rep);
        }
    }
    Ok(())
}

fn attach_claim_evidence(g: &mut graph::Graph, claim_id: &str, a: &Args) -> Result<Vec<(String, usize, Option<String>, &'static str)>> {
    let sup_by = apply::parse_nonempty_id_list(a.option_all("--supported-by"), "--supported-by")?;
    let wk_by = apply::parse_nonempty_id_list(a.option_all("--weakened-by"), "--weakened-by")?;
    apply::attach_claim_evidence_specs(g, claim_id, &sup_by, &wk_by)
}

fn validate_and_save_many(
    g: &mut graph::Graph,
    path: &str,
    primary_id: &str,
    extra_ids: &[String],
    check_title: bool,
    check_text: bool,
) -> Result<Vec<check::Violation>> {
    g.reindex();
    let mut check_ids = vec![primary_id.to_string()];
    for eid in extra_ids {
        if !check_ids.contains(eid) {
            check_ids.push(eid.clone());
        }
    }
    let problems = check::check(g, Some(&check_ids));
    if !problems.is_empty() {
        let msgs: Vec<String> = problems.iter().map(|p| p.message.clone()).collect();
        return Err(Error::cli(format!("`{primary_id}` 저장 거부: {}", msgs.join("; "))));
    }
    g.write_atomic(path)?;
    Ok(check::write_warnings(g, &[primary_id.to_string()], check_title, check_text))
}

fn validate_and_save(g: &mut graph::Graph, path: &str, id: &str, check_title: bool, check_text: bool) -> Result<Vec<check::Violation>> {
    validate_and_save_many(g, path, id, &[], check_title, check_text)
}

fn print_claim_bears_hint(id: &str, warns: &[check::Violation]) {
    if warns.iter().any(|w| w.message == "supported인데 supports bears가 없음") {
        say(&format!(
            "힌트: 근거 연결은 `rgraph set {id} --supported-by <work-id>` 또는 `rgraph outcome <work-id> --amend <번호> --supports {id}`"
        ));
    }
    if warns.iter().any(|w| w.message.ends_with("인데 weakens bears가 없음")) {
        say(&format!(
            "힌트: 근거 연결은 `rgraph set {id} --weakened-by <work-id>` 또는 `rgraph outcome <work-id> --amend <번호> --weakens {id}`"
        ));
    }
}

fn format_others_block(others: &[String]) -> Option<String> {
    if others.is_empty() {
        return None;
    }
    let mut lines: Vec<String> = others.iter().take(4).cloned().collect();
    let extra = others.len().saturating_sub(4);
    if extra > 0 {
        lines.push(format!("… {extra}개 더 — rgraph where"));
    }
    Some(format!("### 함께 켜진 다른 대화\n{}", lines.join("\n")))
}

// --- commands ---------------------------------------------------------------------------------

fn cmd_init(a: &Args) -> Result<i32> {
    let root_id = clean_id(a.one("root_id").unwrap_or(""));
    let text = a.option("--text").map(base::strip).filter(|s| !s.is_empty())
        .ok_or_else(|| Error::cli("rgraph init: --text \"<루트 질문 문장>\"이 필요합니다"))?;
    let target = match a.graph.as_deref() {
        Some(p) => base::realpath(Path::new(p)),
        None => workspace::resolve(&base::cwd().join("research/graph.jsonl")),
    };
    if target.exists() {
        return Err(Error::cli(format!("이미 파일이 있습니다: {}", target.display())));
    }
    let project = a.option("--project").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| {
        base::file_name(&base::cwd())
    });
    let mut r = Record::empty("Question", &root_id);
    r.title = a.option("--title").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string);
    r.text = text.to_string();
    r.status = "open".to_string();
    r.at = a.option("--at").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(base::today);
    r.ts = Some(base::now_iso());
    r.line = 2;
    let mut records = IndexMap::new();
    records.insert(r.id.clone(), r);
    let path_str = path_string(&target);
    let _lock = graph::lock_for(&path_str)?;
    // Re-check inside `.graph/lock` to prevent concurrent `init` TOCTOU overwrite races.
    if target.exists() {
        return Err(Error::cli(format!("이미 파일이 있습니다: {}", target.display())));
    }
    let mut g = graph::Graph::build(&path_str, SCHEMA.to_string(), project, records, Vec::new(), Vec::new());
    validate_and_save(&mut g, &path_str, &root_id, true, true)?;
    saved(Some(&root_id), 1);
    say(&format!("생성함: {path_str} (루트 질문 `{root_id}`)"));
    Ok(0)
}

enum StartTarget<'a> {
    None,
    /// Unambiguous exact match (exact record id / `was` alias, or exact full Question title).
    Exact(&'a Record),
    /// Weak or ambiguous candidate matches (token-bounded id or partial title) — never persisted
    /// as `on.question` without confirmation, preventing false-positive focus locks on free-form prose.
    Suggestions(Vec<&'a Record>),
    NotFound,
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'
}

/// Checks whether `needle` appears in `haystack` at ASCII identifier boundaries (so `data-q` never
/// matches `data-quality`, `ood` never matches `good`, and `eval` never matches `retrieval`).
fn contains_id_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let left_ok = haystack[..idx].chars().next_back().is_none_or(|c| !is_id_char(c));
        let right_ok = haystack[end..].chars().next().is_none_or(|c| !is_id_char(c));
        if left_ok && right_ok {
            return true;
        }
        start = idx + needle.chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Checks whether `needle` appears in `haystack` bounded by whitespace or punctuation (so Korean
/// title `"평가"` never matches inside `"재평가하자"`).
fn contains_word_phrase(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let is_sep = |c: char| c.is_whitespace() || matches!(c, '`' | '"' | '\'' | ',' | '.' | ':' | ';' | '(' | ')' | '[' | ']' | '/' | '?' | '!');
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + needle.len();
        let left_ok = haystack[..idx].chars().next_back().is_none_or(is_sep);
        let right_ok = haystack[end..].chars().next().is_none_or(is_sep);
        if left_ok && right_ok {
            return true;
        }
        start = idx + needle.chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn resolve_start_target<'a>(g: &'a graph::Graph, want: &str) -> StartTarget<'a> {
    if want.is_empty() {
        return StartTarget::None;
    }
    // 1. Exact ID or `was` alias match on the full argument
    if let Some(r) = g.get(want) {
        return StartTarget::Exact(r);
    }
    let q_lower = want.to_lowercase();
    let questions: Vec<&Record> = g.records.values().filter(|r| r.kind == "Question").collect();
    // 2. Exact full title match (case-insensitive; open preferred over non-open)
    let mut exact_titles: Vec<&Record> = questions
        .iter()
        .copied()
        .filter(|r| r.title.as_deref().is_some_and(|t| base::strip(t).to_lowercase() == q_lower))
        .collect();
    if !exact_titles.is_empty() {
        let open_only: Vec<&Record> = exact_titles.iter().copied().filter(|r| r.status == "open").collect();
        if !open_only.is_empty() && open_only.len() < exact_titles.len() {
            exact_titles = open_only;
        }
        exact_titles.sort_by_key(|r| (r.status != "open", r.line));
        if exact_titles.len() == 1 {
            return StartTarget::Exact(exact_titles[0]);
        }
        exact_titles.truncate(5);
        return StartTarget::Suggestions(exact_titles);
    }
    // Single-character queries are too ambiguous for fuzzy suggestion matching
    if base::len(want) < 2 {
        return StartTarget::NotFound;
    }
    // 3. Token-bounded candidate suggestions (never persisted blindly as `on.question`)
    let mut cands: Vec<&Record> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    // 3a. Exact ID tokens appearing in prose (e.g. `data-q` in `data-q 겨울 오차 분석하자`, or both in `ood 말고 aug-q`)
    for r in &questions {
        if base::len(&r.id) >= 2 && contains_id_token(&q_lower, &r.id.to_lowercase()) && seen.insert(r.id.as_str()) {
            cands.push(r);
        }
    }
    // 3b. Exact full title phrase bounded by whitespace/punctuation in prose (e.g. `신뢰도 보정 이어서 하자`)
    for r in &questions {
        if let Some(t) = r.title.as_deref().map(base::strip).filter(|t| base::len(t) >= 2) {
            if contains_word_phrase(&q_lower, &t.to_lowercase()) && seen.insert(r.id.as_str()) {
                cands.push(r);
            }
        }
    }
    // 3c. Partial id/title match when the query is a short keyword (<= 2 words)
    if cands.is_empty() && want.split_whitespace().count() <= 2 {
        for r in &questions {
            let id_l = r.id.to_lowercase();
            let title_l = r.title.as_deref().map(|t| base::strip(t).to_lowercase()).unwrap_or_default();
            if (id_l.contains(&q_lower) || (!title_l.is_empty() && title_l.contains(&q_lower))) && seen.insert(r.id.as_str()) {
                cands.push(r);
            }
        }
    }
    if !cands.is_empty() {
        let open_only: Vec<&Record> = cands.iter().copied().filter(|r| r.status == "open").collect();
        if !open_only.is_empty() && open_only.len() < cands.len() {
            cands = open_only;
        }
        cands.sort_by_key(|r| (r.status != "open", r.line));
        cands.truncate(5);
        return StartTarget::Suggestions(cands);
    }
    StartTarget::NotFound
}

fn cmd_on(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let key = caller.keys().into_iter().next().ok_or_else(|| {
        Error::cli("이 대화의 세션 id가 없습니다 (CLAUDE_CODE_SESSION_ID, CODEX_SESSION_ID, ANTIGRAVITY_CONVERSATION_ID, T3CODE_THREAD_ID). 에이전트 안에서 실행하세요.")
    })?;
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
    let want = base::strip(&a.many("question").join(" ")).trim_matches('`').to_string();
    let no_rules = a.flag("--no-rules");
    if let Some(guard) = text::integrity_guard(&g) { return Err(Error::cli(guard)); }
    let prior_focus = where_cmd::session_focus(&g, &sessions::load_session(&graph, &key)).active;
    let resolved = resolve_start_target(&g, &want);

    let restored_q: Option<&str> = match &resolved {
        StartTarget::None => prior_focus
            .first()
            .filter(|qid| g.get(qid).is_some_and(|r| r.kind == "Question"))
            .map(String::as_str),
        _ => None,
    };
    let question: Option<&str> = match &resolved {
        StartTarget::Exact(record) => Some(g.home(&record.id).unwrap_or(record.id.as_str())),
        StartTarget::None => restored_q,
        _ => None,
    };
    sessions::append(&graph, &key, New::On { question, graph: &graph, native: caller.native.as_ref() })?;
    if a.graph.is_some(){sessions::bind_explicit(&graph,&key);}
    sessions::point(&caller, &sessions::Found { graph: graph.clone(), key: key.clone() });

    let focus_for_others: Vec<String> = question.map(|q| vec![q.to_string()]).unwrap_or_default();
    let others = where_cmd::active_other_sessions(&g, Some(&key), &focus_for_others);

    let body_budget = text::ON_BUDGET - 1;
    let mut parts = Vec::new();
    let mut avail = body_budget;
    if !no_rules {
        let rules_text = text::rules_compact(&rgraph_command(), &graph, question, &key.short());
        avail = avail.saturating_sub(text::size(&rules_text));
        parts.push(rules_text);
        if question.is_some() {
            let map = text::outline(&g, text::SIDE_MAP_BUDGET, text::MapView::Questions);
            if text::size(&map) + 2 <= avail {
                avail -= text::size(&map) + 2;
                parts.push(map);
            }
        }
    }
    let other_block = format_others_block(&others);
    let push_note = |parts: &mut Vec<String>, avail: &mut usize, note: String| {
        let sep = if parts.is_empty() { 0 } else { 2 };
        let need = text::size(&note) + sep;
        if need <= *avail {
            *avail -= need;
            parts.push(note);
        }
    };
    let push_scoped = |parts: &mut Vec<String>, avail: usize, qid: &str| -> Result<Vec<String>> {
        let sep = if parts.is_empty() { 0 } else { 2 };
        let ob_need = other_block.as_deref().map_or(0, |b| text::size(b) + 2);
        let keep_ob = ob_need > 0 && avail >= sep + ob_need + 1200;
        let mut for_scope = avail.saturating_sub(sep).saturating_sub(if keep_ob { ob_need } else { 0 });
        let summary = text::recovery(&g,qid,for_scope.saturating_sub(2500));
        if !summary.is_empty() {
            for_scope = for_scope.saturating_sub(summary.len()+2);
            parts.push(summary);
        }
        let (text, ids) = text::scope(&g, qid, Some(for_scope.min(text::SCOPE_BUDGET)))?;
        parts.push(text);
        if keep_ob {
            if let Some(ob) = &other_block {
                parts.push(ob.clone());
            }
        }
        Ok(ids)
    };
    let push_choice = |parts: &mut Vec<String>, avail: usize| {
        let sep = if parts.is_empty() { 0 } else { 2 };
        parts.push(text::branch_choice(&g, &others, avail.saturating_sub(sep)));
    };
    let want_shown = text::cut(&want, 80);
    match resolved {
        StartTarget::Exact(record) => {
            let qid = g.home(&record.id).unwrap_or(&record.id);
            let ids = push_scoped(&mut parts, avail, qid)?;
            sessions::append(&graph, &key, New::Read(&ids))?;
        }
        StartTarget::Suggestions(cands) => {
            let listed: Vec<String> = cands.iter().map(|c| text::label(c)).collect();
            push_note(
                &mut parts,
                &mut avail,
                format!(
                    "입력 `{want_shown}`와 관련된 질문 후보: {} — 초점을 고정하려면 `rgraph on --no-rules <id>`로 선택하세요.",
                    listed.join(", ")
                ),
            );
            push_choice(&mut parts, avail);
        }
        StartTarget::NotFound => {
            push_note(
                &mut parts,
                &mut avail,
                format!("질문 `{want_shown}`를 그래프에서 찾지 못했습니다. 아래 질문 지도에서 고르세요."),
            );
            push_choice(&mut parts, avail);
        }
        StartTarget::None => {
            if let Some(prev_q) = restored_q {
                let lbl = g.get(prev_q).map(text::label).unwrap_or_else(|| format!("`{prev_q}`"));
                push_note(&mut parts, &mut avail, format!("이전 초점 질문 {lbl}의 범위를 이어서 불러왔습니다."));
                let ids = push_scoped(&mut parts, avail, prev_q)?;
                sessions::append(&graph, &key, New::Read(&ids))?;
            } else {
                push_choice(&mut parts, avail);
            }
        }
    }
    say(&text::join_within_budget(&parts, body_budget));
    Ok(0)
}

/// Pure read-only deterministic decision briefing (never requires a session ID, never writes logs or
/// pointers) so reviewers / read-only / forked sessions get structured evidence without raw JSONL.
fn cmd_brief(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
    if let Some(guard) = text::integrity_guard(&g) {
        say(&guard);
        return Ok(1);
    }
    let peeked = sessions::peek(&caller).filter(|p| p.graph == graph);
    let cur_key = peeked.as_ref().map(|p| &p.session.key);
    let want = base::strip(&a.many("question").join(" ")).trim_matches('`').to_string();
    let want_shown = text::cut(&want, 80);
    let resolved = resolve_start_target(&g, &want);
    let body_budget = text::ON_BUDGET - 1;
    let (branch, note) = match resolved {
        StartTarget::Exact(record) => (Some(g.home(&record.id).unwrap_or(&record.id)), None),
        StartTarget::Suggestions(cands) if cands.len() == 1 => {
            (Some(cands[0].id.as_str()), Some(format!("입력 `{want_shown}`에서 질문 {}를 선택했습니다.", text::label(cands[0]))))
        }
        StartTarget::Suggestions(cands) => {
            let listed: Vec<String> = cands.iter().map(|c| text::label(c)).collect();
            let note = format!(
                "입력 `{want_shown}`에 여러 질문이 일치합니다: {} — 특정 분기는 `rgraph brief <id>` 또는 `rgraph find`로 보세요.",
                listed.join(", ")
            );
            (None, Some(note))
        }
        StartTarget::NotFound => {
            (None, Some(format!("질문 `{want_shown}`를 그래프에서 찾지 못했습니다. 아래 전체 현황과 `rgraph find`를 참고하세요.")))
        }
        StartTarget::None => (None, None),
    };
    let mut parts: Vec<String> = note.into_iter().collect();
    if let Some(qid) = branch {
        let others = format_others_block(&where_cmd::active_other_sessions(&g, cur_key, &[qid.to_string()]));
        let used: usize = parts.iter().chain(&others).map(|p| text::size(p) + 2).sum();
        parts.push(text::scope(&g, qid, Some(text::SCOPE_BUDGET.min(body_budget.saturating_sub(used))))?.0);
        parts.extend(others);
    } else {
        parts.insert(0, text::outline(&g, 3000.min(text::OUTLINE_BUDGET), text::MapView::Stances));
        let used: usize = parts.iter().map(|p| text::size(p) + 2).sum();
        let others = where_cmd::active_other_sessions(&g, cur_key, &[]);
        parts.push(text::project_brief(&g, &others, body_budget.saturating_sub(used)));
    }
    parts.retain(|p| !p.is_empty());
    say(&text::join_within_budget(&parts, body_budget));
    Ok(0)
}

fn cmd_find(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
    let mut kinds = Vec::new();
    push_unique(&mut kinds, a.option_all("--kind"), false);
    let mut statuses = Vec::new();
    push_unique(&mut statuses, a.option_all("--status"), false);
    let limit = match a.option("--limit") {
        Some(raw) => {
            let n: usize = base::strip(raw)
                .parse()
                .map_err(|_| Error::cli(format!("--limit 값이 잘못됨: `{raw}` (1~{})", find::MAX_LIMIT)))?;
            if n == 0 {
                return Err(Error::cli(format!("--limit은 1 이상이어야 합니다 (최대 {})", find::MAX_LIMIT)));
            }
            n
        }
        None => find::DEFAULT_LIMIT,
    };
    let offset = match a.option("--offset") {
        Some(raw) => base::strip(raw)
            .parse::<usize>()
            .map_err(|_| Error::cli(format!("--offset 값이 잘못됨: `{raw}` (0 이상의 정수)")))?,
        None => 0,
    };
    let opts = find::FindOpts {
        query: a.many("query").join(" "),
        kinds,
        statuses,
        under: a.option("--under").map(clean_id).filter(|s| !s.is_empty()),
        ref_substr: a.option("--ref").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string),
        since: a.option("--since").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string),
        until: a.option("--until").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string),
        limit,
        offset,
    };
    let res = find::query(&g, &opts)?;
    if a.flag("--json") {
        say(&base::dumps(&find::render_json(&g, &res), false));
    } else {
        say(&find::render_text(&g, &res, &opts));
    }
    Ok(0)
}

fn cmd_off(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let closed = if let Some(explicit) = a.graph.as_deref() {
        let real_path = workspace::resolve(Path::new(explicit));
        workspace::check_target(&real_path)?;
        let target = if !real_path.is_file() {
            None
        } else {
            let real = path_string(&real_path);
            let mut keys = caller.keys();
            if let Some(n) = caller.native.as_ref().filter(|_| caller.thread.is_none()) {
                let alias_path = sessions::own_file(&real, "natives", &conv::Key::native(n), "key");
                if let Ok(raw) = std::fs::read_to_string(alias_path) {
                    if let Some(k) = conv::Key::parse(base::strip(&raw)) {
                        if !keys.contains(&k) {
                            keys.push(k);
                        }
                    }
                }
            }
            keys.into_iter().find_map(|k| {
                let s = sessions::load_session(&real, &k);
                let same_graph = s
                    .graph()
                    .is_some_and(|g| workspace::resolve(Path::new(g)) == real_path || real_path.ends_with("research-memory-v1/research/graph.jsonl"));
                (same_graph && s.latest_mode_t().is_some() && s.state() != "off")
                    .then(|| sessions::Found { graph: real.clone(), key: k })
            })
        };
        if let Some(found) = target {
            sessions::append(&found.graph, &found.key, New::Off)?;
            true
        } else {
            false
        }
    } else {
        sessions::close_all(&caller)?
    };
    if closed {
        say(&format!("연구 모드를 껐습니다. 다시 켜려면 {}.", conv::invocation("research-start")));
    } else {
        say("이 대화는 연구 모드가 아닙니다.");
    }
    Ok(0)
}

fn cmd_rules(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
    let peeked = sessions::peek(&caller).filter(|p| p.graph == graph);
    let (focus_q, short) = match peeked.as_ref() {
        Some(p) => {
            let f = where_cmd::session_focus(&g, &p.session).active.into_iter().next();
            (f.or_else(|| p.session.question().map(str::to_string)), p.session.key.short())
        }
        None => (None, "off".to_string()),
    };
    say(&text::rules(&rgraph_command(), &graph, focus_q.as_deref(), &short));
    Ok(0)
}

fn cmd_outline(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
    if let Some(guard) = text::integrity_guard(&g) { return Err(Error::cli(guard)); }
    acting(&graph, &caller)?;
    say(&text::outline(&g, text::OUTLINE_BUDGET, text::MapView::Stances));
    Ok(0)
}

fn cmd_scope(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
    if let Some(guard) = text::integrity_guard(&g) { return Err(Error::cli(guard)); }
    let want = clean_id(a.one("question").unwrap_or(""));
    let r = g.get(&want).ok_or_else(|| Error::cli(format!("`{want}`가 그래프에 없습니다 (rgraph outline으로 질문 id를 보세요).")))?;
    let budget = if a.flag("--full") { None } else { Some(text::SCOPE_BUDGET) };
    let (text, ids) = text::scope(&g, g.home(&r.id).unwrap_or(&r.id), budget)?;
    let acting = acting(&graph, &caller)?;
    say(&text);
    log_read(acting.as_ref(), &ids)?;
    Ok(0)
}

fn cmd_show(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let ids: Vec<String> = a.many("ids").iter().map(|i| clean_id(i)).collect();
    let g = load(&graph)?;
    if let Some(guard) = text::integrity_guard(&g) { eprintln!("{guard}"); }
    let (text, shown) = text::show(&g, &ids, a.flag("--full"));
    let acting = acting(&graph, &caller)?;
    say(&text);
    log_read(acting.as_ref(), &shown)?;
    Ok(0)
}

fn cmd_where(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
    if let Some(guard) = text::integrity_guard(&g) { return Err(Error::cli(guard)); }
    if a.flag("--json") {
        // Read-only peek: never prints takeover rules into JSON stdout and never consumes `joined`.
        let peeked = sessions::peek(&caller).filter(|p| p.graph == graph);
        let out = if a.flag("--compact") {
            where_cmd::render_json_compact(&g, peeked.as_ref().map(|p| &p.session))
        } else {
            where_cmd::render_json(&g, peeked.as_ref().map(|p| &p.session))
        };
        say(&out);
    } else {
        let active = acting(&graph, &caller)?;
        say(&where_cmd::render_text(&g, active.as_ref().map(|a| &a.session)));
    }
    Ok(0)
}

fn cmd_add(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph_path = resolve_graph(a.graph.as_deref(), &caller)?;
    let raw_kind = a.one("kind").unwrap_or("");
    let spec = graph::kind(raw_kind).ok_or_else(|| Error::cli(format!("알 수 없는 종류 `{raw_kind}` (question, claim, work, decision 중 하나)")))?;
    let id = clean_id(a.one("id").unwrap_or(""));
    let act = acting(&graph_path, &caller)?;

    let _lock = graph::lock_for(&graph_path)?;
    let mut g = load(&graph_path)?;
    g.ensure_clean()?;
    if g.resolve(&id).is_some() {
        return Err(Error::cli(format!("`{id}`는 이미 그래프에 있습니다. 수정하려면 `rgraph set {id}`를 쓰세요.")));
    }
    let mut r = Record::empty(spec.name, &id);
    r.status = spec.default_status.to_string();
    r.at = base::today();
    r.ts = Some(base::now_iso());
    if let Some(ref active) = act {
        r.in_conv = Some(active.session.key.short());
    }
    apply_record_options(&mut r, a, &graph_path)?;
    r.line = g.records.len() + 2;

    apply::insert_record(&mut g, r);

    let linked = attach_claim_evidence(&mut g, &id, a)?;
    if a.option("--status").is_none() && !linked.is_empty() {
        match g.supports_weakens(&id) {
            (s, 0) if s > 0 => g.records.get_mut(&id).unwrap().status = "supported".to_string(),
            (0, w) if w > 0 => g.records.get_mut(&id).unwrap().status = "weakened".to_string(),
            _ => {}
        }
    }
    let extra_ids: Vec<String> = linked.iter().map(|(w, _, _, _)| w.clone()).collect();
    let warns = validate_and_save_many(&mut g, &graph_path, &id, &extra_ids, true, true)?;
    let after_hash = graph::file_fingerprint(&graph_path);
    let mut logged_ids = vec![id.clone()];
    for wid in &extra_ids {
        if !logged_ids.contains(wid) {
            logged_ids.push(wid.clone());
        }
    }
    log_write_nonfatal(&graph_path, &caller, act.as_ref(), &logged_ids, Some(&id), after_hash.as_deref(), false, &[]);
    say(&format!("추가함: {} `{id}` [{}]", spec.name, g.records[&id].status));
    for (wid, out_num, oid, dir) in &linked {
        let otag = oid.as_deref().map_or_else(|| format!("#{out_num}"), |x| format!("#{out_num}({x})"));
        say(&format!("근거 연결함: Work `{wid}` outcome {otag} → {dir} `{id}`"));
    }
    if g.records[&id].title.is_none() {
        say(&format!("권고: `{id}`에 title이 없습니다 (--title \"2~6단어 제목\" 권장)"));
    }
    for w in &warns {
        say(&format!("권고: {w}"));
    }
    print_claim_bears_hint(&id, &warns);
    if let Some(hint) = apply::unlinked_work_hint(&g, &id) {
        say(&hint);
    }
    if let Some(hint) = apply::missing_expect_hint(&g, [&id]) {
        say(&hint);
    }
    Ok(0)
}

fn cmd_outcome(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph_path = resolve_graph(a.graph.as_deref(), &caller)?;
    let want = clean_id(a.one("work").unwrap_or(""));
    let body_opt = a.one("text").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string);
    let amend_raw = match a.option("--amend") {
        Some(v) => {
            let s = base::strip(v);
            if s.is_empty() {
                return Err(Error::cli("--amend 값이 비어 있습니다 (1부터 번호, outcome id(`o1`), 또는 `latest`)"));
            }
            Some(s)
        }
        None => None,
    };
    let expect_hash = match a.option("--expect-hash") {
        Some(v) => {
            let s = base::strip(v);
            if s.is_empty() {
                return Err(Error::cli("--expect-hash 값이 비어 있습니다 (`rgraph show <id> --full`로 [hash]를 확인하세요)"));
            }
            Some(s)
        }
        None => None,
    };
    if amend_raw.is_none() && body_opt.is_none() {
        return Err(Error::cli("outcome 문장이 비어 있습니다"));
    }
    let unlink = apply::parse_nonempty_id_list(a.option_all("--unlink"), "--unlink")?;
    if amend_raw.is_none() && !unlink.is_empty() {
        return Err(Error::cli("--unlink는 --amend와 함께 사용합니다"));
    }
    if amend_raw.is_none() && expect_hash.is_some() {
        return Err(Error::cli("--expect-hash는 --amend와 함께 사용합니다"));
    }

    let mut incoming_bears = Vec::new();
    for c in apply::parse_nonempty_id_list(a.option_all("--supports"), "--supports")? {
        incoming_bears.push(Bear { dir: "supports".to_string(), claim: c });
    }
    for c in apply::parse_nonempty_id_list(a.option_all("--weakens"), "--weakens")? {
        incoming_bears.push(Bear { dir: "weakens".to_string(), claim: c });
    }
    let mut incoming_shows = Vec::new();
    for raw in a.option_all("--shows") {
        incoming_shows.push(parse_show(raw)?);
    }
    // Before any dedup, so two spellings of one file land once.
    let show_notes = apply::normalize_shows(&mut incoming_shows, &graph_path);
    let origin=workspace::origin(&graph_path);

    let act = acting(&graph_path, &caller)?;
    let _lock = graph::lock_for(&graph_path)?;
    let mut g = load(&graph_path)?;
    g.ensure_clean()?;
    let id = g.resolve(&want).ok_or_else(|| Error::cli(format!("`{want}`가 그래프에 없습니다")))?.to_string();
    if g.records[&id].kind != "Work" {
        return Err(Error::cli(format!("`{id}`는 Work가 아닙니다 ({})", g.records[&id].kind)));
    }
    let contrary_before = apply::contrary_counts(&g);

    if let Some(amend_spec) = amend_raw {
        let len = g.records[&id].outcomes.len();
        if len == 0 {
            return Err(Error::cli(format!("`{id}`에 수정할 outcome이 없습니다")));
        }
        let idx = if amend_spec.eq_ignore_ascii_case("latest") {
            if len > 1 && expect_hash.is_none() {
                return Err(Error::cli(format!(
                    "`{id}`에 outcome이 {len}건 있습니다. 동시 추가 충돌을 막으려면 `--amend <번호|oN>`(1~{len}, `rgraph show {id} --full` 확인) 또는 `--expect-hash`를 지정하세요"
                )));
            }
            len - 1
        } else {
            g.records[&id].find_outcome_index(amend_spec).ok_or_else(|| {
                Error::cli(format!("`{id}` outcome `{amend_spec}`이 없습니다 (유효 범위: 1~{len} 또는 outcome id)"))
            })?
        };
        let has_mutation = body_opt.is_some()
            || !incoming_bears.is_empty()
            || !unlink.is_empty()
            || !incoming_shows.is_empty()
            || !a.option_all("--ref").is_empty()
            || !a.option_all("--detail").is_empty()
            || a.flag("--done");
        if !has_mutation {
            return Err(Error::cli("--amend에 수정할 문장이나 옵션(--supports/--weakens/--unlink/--shows/--ref/--detail/--done)을 지정하세요"));
        }
        let cur_hash = graph::outcome_hash(&g.records[&id].outcomes[idx]);
        if let Some(want_h) = expect_hash {
            if want_h.len() < 4 || !cur_hash.starts_with(want_h) {
                return Err(Error::cli(format!(
                    "`{id}` outcome #{} 내용이 그동안 바뀌었습니다 (기대 `{want_h}`, 현재 `{cur_hash}`) — `rgraph show {id} --full`로 다시 확인하세요",
                    idx + 1
                )));
            }
        }
        apply::unlink_claims(&mut g, &id, idx, &unlink, "--unlink")?;
        let mut merged_bears = g.records[&id].outcomes[idx].bears.clone();
        push_unique_bears(&mut merged_bears, incoming_bears, &g);

        let rec = g.records.get_mut(&id).unwrap();
        let o = &mut rec.outcomes[idx];
        let old_at = o.at.clone();
        let old_text = o.text.clone();
        let mut text_changed = false;
        let mut body_len = 0usize;
        if let Some(new_body) = body_opt {
            body_len = base::len(&new_body);
            if new_body != o.text {
                text_changed = true;
                workspace::note_amendment(o, &origin);
                o.text = new_body;
            }
        }
        o.bears = merged_bears;
        push_shows(&mut o.shows, incoming_shows);
        let new_text_preview = o.text.clone();
        let new_hash = graph::outcome_hash(o);
        if text_changed && !a.flag("--no-keep-detail") {
            let archived = format!("[{old_at} outcome #{} 원문] {old_text}", idx + 1);
            append_detail_line(rec, &archived);
        }
        push_refs(&mut rec.refs, a.option_all("--ref"), &graph_path);
        let detail_at = a.option("--at").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| old_at.clone());
        for raw in a.option_all("--detail") {
            let v = base::strip(raw);
            if !v.is_empty() {
                append_detail_line(rec, &format!("[{detail_at}] {v}"));
            }
        }
        if a.flag("--done") {
            rec.status = "done".to_string();
        }
        let status = rec.status.clone();
        let mut warns = validate_and_save(&mut g, &graph_path, &id, false, false)?;
        let bear_claims: Vec<String> = g.records[&id].outcomes[idx].bears.iter().map(|b| &b.claim).chain(&unlink).cloned().collect();
        warns.extend(check::write_warnings(&g, &bear_claims, false, false));
        let after_hash = graph::file_fingerprint(&graph_path);
        let logged = &g.records[&id].outcomes[idx];
        let authored = text_changed.then(|| format!("{}@{new_hash}", logged.qualified_ref(&id, idx)));
        log_write_nonfatal(&graph_path, &caller, act.as_ref(), &[id.clone()], None, after_hash.as_deref(), false, authored.as_slice());
        say(&format!("outcome #{} 수정함: `{id}` [{status}] ({old_at}, [{new_hash}])", idx + 1));
        if text_changed {
            say(&format!("  이전: {}", text::cut(&old_text, 120)));
            say(&format!("  변경: {}", text::cut(&new_text_preview, 120)));
        }
        for n in &show_notes {
            say(n);
        }
        if body_len > check::TEXT_MAX_CHARS {
            say(&format!(
                "권고: `{id}` outcome이 {body_len}자입니다 ({}자 이하 권장, {} — `rgraph outcome {id} --amend {} \"…\"`로 다듬을 수 있습니다)",
                check::TEXT_MAX_CHARS,
                check::OUTCOME_LENGTH_ADVICE,
                idx + 1
            ));
        }
        for w in warns {
            say(&format!("권고: {w}"));
        }
        for h in apply::new_contrary_hints(&contrary_before, &g, &HashSet::new()) {
            say(&h);
        }
        let reopened = apply::reopened_review_hint(&g, &id, idx).filter(|_| text_changed);
        if let Some(hint) = reopened.or_else(|| apply::parent_review_hint(&g, &id).filter(|_| a.flag("--done"))) {
            say(&hint);
        }
        return Ok(0);
    }

    let body = body_opt.unwrap();
    let at = a.option("--at").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(base::today);
    let body_len = base::len(&body);
    let mut bears = Vec::new();
    push_unique_bears(&mut bears, incoming_bears, &g);
    let rec = g.records.get_mut(&id).unwrap();
    let oid = rec.next_outcome_id();
    let mut shows = Vec::new();
    push_shows(&mut shows, incoming_shows);
    rec.outcomes.push(Outcome {
        extra: workspace::stamp(origin),
        id: Some(oid.clone()),
        at: at.clone(),
        ts: Some(base::now_iso()),
        text: body,
        bears,
        shows,
    });
    push_refs(&mut rec.refs, a.option_all("--ref"), &graph_path);
    for raw in a.option_all("--detail") {
        let v = base::strip(raw);
        if !v.is_empty() {
            append_detail_line(rec, &format!("[{at}] {v}"));
        }
    }
    if a.flag("--done") {
        rec.status = "done".to_string();
    }
    let status = rec.status.clone();
    let count = rec.outcomes.len();
    let mut warns = validate_and_save(&mut g, &graph_path, &id, false, false)?;
    let bear_claims: Vec<String> = g.records[&id].outcomes.last().unwrap().bears.iter().map(|b| b.claim.clone()).collect();
    warns.extend(check::write_warnings(&g, &bear_claims, false, false));
    let after_hash = graph::file_fingerprint(&graph_path);
    let logged = &g.records[&id].outcomes[count - 1];
    log_write_nonfatal(&graph_path, &caller, act.as_ref(), &[id.clone()], None, after_hash.as_deref(), false, &[format!("{}@{}", logged.qualified_ref(&id, count - 1), graph::outcome_hash(logged))]);
    say(&format!("outcome 추가함: `{id}` [{status}] ({at}, 총 {count}건, `{oid}`)"));
    for n in &show_notes {
        say(n);
    }
    if body_len > check::TEXT_MAX_CHARS {
        say(&format!(
            "권고: `{id}` outcome이 {body_len}자입니다 ({}자 이하 권장, {} — 중복 추가하지 말고 `rgraph outcome {id} --amend {count} \"…\"`로 다듬으세요)",
            check::TEXT_MAX_CHARS,
            check::OUTCOME_LENGTH_ADVICE
        ));
    }
    for w in warns {
        say(&format!("권고: {w}"));
    }
    for h in apply::new_contrary_hints(&contrary_before, &g, &HashSet::new()) {
        say(&h);
    }
    if let Some(hint) = apply::unlinked_outcome_hint(&g, &id, count - 1) {
        say(&hint);
    }
    if a.flag("--done") {
        if let Some(hint) = apply::parent_review_hint(&g, &id) {
            say(&hint);
        }
    }
    Ok(0)
}

fn cmd_position(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let want = clean_id(a.one("question").unwrap_or(""));
    let hold = a.flag("--hold");
    let body_opt = a.one("text").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string);
    // `--amend` is checked first, before the graph is even located: `position q --amend "문장"`
    // takes the sentence as the option's value and must fail here with nothing written.
    let amend = match a.option("--amend") {
        Some(v) => Some(apply::parse_position_target(v).ok_or_else(|| {
            Error::cli(format!(
                "--amend 값 `{}`이 잘못됨 — 1부터 시작하는 position 번호 또는 `latest`가 필요합니다 (예: rgraph position <q> --amend 3 \"새 문장\"; #번호·[hash]는 `rgraph show <q> --full`)",
                text::cut(v, 40)
            ))
        })?),
        None => None,
    };
    let expect_hash = match a.option("--expect-hash") {
        Some(v) => {
            let s = base::strip(v);
            if s.is_empty() {
                return Err(Error::cli("--expect-hash 값이 비어 있습니다 (`rgraph show <q> --full`로 [hash]를 확인하세요)"));
            }
            Some(s)
        }
        None => None,
    };
    let Some(target) = amend else {
        if expect_hash.is_some() {
            return Err(Error::cli("--expect-hash는 --amend와 함께 사용합니다"));
        }
        if a.flag("--no-keep-detail") {
            return Err(Error::cli("--no-keep-detail은 --amend와 함께 사용합니다"));
        }
        return cmd_position_record(a, &caller, &want, hold, body_opt);
    };
    if hold {
        return Err(Error::cli("--amend는 문장만 고칩니다 — --hold와 함께 쓸 수 없습니다 (재검토 기록은 `rgraph position <q> --hold`)"));
    }
    if !a.option_all("--covers").is_empty() {
        return Err(Error::cli("--amend는 covers를 바꾸지 않습니다 — --covers와 함께 쓸 수 없습니다 (검토 범위는 `rgraph position <q> --hold --covers …`)"));
    }
    if a.option("--at").is_some() {
        return Err(Error::cli("--amend는 날짜를 바꾸지 않습니다 — --at과 함께 쓸 수 없습니다 (재검토 날짜는 `rgraph position <q> --hold --at <날짜>`)"));
    }
    let body = body_opt.ok_or_else(|| Error::cli("--amend에 새 position 문장이 필요합니다 (예: rgraph position <q> --amend 3 \"새 문장\")"))?;

    let graph_path = resolve_graph(a.graph.as_deref(), &caller)?;
    let act = acting(&graph_path, &caller)?;
    let _lock = graph::lock_for(&graph_path)?;
    let mut g = load(&graph_path)?;
    g.ensure_clean()?;
    let id = g.resolve(&want).ok_or_else(|| Error::cli(format!("`{want}`가 그래프에 없습니다")))?.to_string();
    if g.records[&id].kind != "Question" {
        return Err(Error::cli(format!("`{id}`는 Question이 아닙니다 ({})", g.records[&id].kind)));
    }
    let am = apply::amend_position(&mut g, &id, target, &body, expect_hash, !a.flag("--no-keep-detail"))?;
    if !am.changed {
        say(&format!("position #{} 변경 없음: `{id}` ({}, [{}]) — 같은 문장입니다", am.num, am.at, am.new_hash));
        return Ok(0);
    }
    g.compact_position_covers(&id);
    let warns = validate_and_save(&mut g, &graph_path, &id, false, false)?;
    let after_hash = graph::file_fingerprint(&graph_path);
    log_write_nonfatal(&graph_path, &caller, act.as_ref(), &[id.clone()], None, after_hash.as_deref(), false, &[]);
    say(&format!("position #{} 수정함: `{id}` ({}, [{}])", am.num, am.at, am.new_hash));
    say(&format!("  이전: {}", text::cut(&am.old_text, 120)));
    say(&format!("  변경: {}", text::cut(&am.new_text, 120)));
    let body_len = base::len(&am.new_text);
    if body_len > check::TEXT_MAX_CHARS {
        say(&format!(
            "권고: `{id}` position이 {body_len}자입니다 ({}자 이하 권장, 핵심 결론을 첫 문장에 두세요 — `rgraph position {id} --amend {} \"…\"`로 다시 다듬을 수 있습니다)",
            check::TEXT_MAX_CHARS,
            am.num
        ));
    }
    for w in warns {
        say(&format!("권고: {w}"));
    }
    Ok(0)
}

/// `position <q> "…"` (a new position) or `position <q> --hold` (the latest one re-reviewed).
fn cmd_position_record(a: &Args, caller: &Caller, want: &str, hold: bool, body_opt: Option<String>) -> Result<i32> {
    if hold && body_opt.is_some() {
        return Err(Error::cli("--hold는 기존 입장을 그대로 유지할 때 씁니다 (새 입장으로 바꾸려면 --hold 없이 문장을 넘기세요)"));
    }
    if !hold && body_opt.is_none() {
        return Err(Error::cli("position 문장이 비어 있습니다 (기존 입장 유지는 `--hold`, 문장 수정은 `--amend <번호> \"…\"`)"));
    }
    let graph_path = resolve_graph(a.graph.as_deref(), caller)?;
    let act = acting(&graph_path, caller)?;
    let _lock = graph::lock_for(&graph_path)?;
    let mut g = load(&graph_path)?;
    g.ensure_clean()?;
    let id = g.resolve(&want).ok_or_else(|| Error::cli(format!("`{want}`가 그래프에 없습니다")))?.to_string();
    if g.records[&id].kind != "Question" {
        return Err(Error::cli(format!("`{id}`는 Question이 아닙니다 ({})", g.records[&id].kind)));
    }
    let at = a.option("--at").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(base::today);
    let raw_covers = apply::parse_nonempty_id_list(a.option_all("--covers"), "--covers")?;
    let covers = if raw_covers.is_empty() {
        g.direct_outcome_refs(&id)
    } else {
        apply::resolve_covers(&g, &id, &raw_covers, "--covers")?
    };

    let note = (raw_covers.is_empty() && !covers.is_empty()).then(|| apply::coverage_note(&id,&covers));
    if hold {
        let rec = g.records.get_mut(&id).unwrap();
        let Some(last) = rec.positions.last_mut() else {
            return Err(Error::cli(format!(
                "`{id}`에 유지할 기존 position이 없습니다 — 먼저 `rgraph position {id} \"…\"`로 입장을 기록하세요"
            )));
        };
        last.reviewed_at = Some(at.clone());
        last.reviewed_ts = Some(base::now_iso());
        apply::merge_covers(&mut last.covers, covers);
        g.finish_hold(&id);
        g.compact_position_covers(&id);
        let warns = validate_and_save(&mut g, &graph_path, &id, false, false)?;
        let after_hash = graph::file_fingerprint(&graph_path);
        log_write_nonfatal(&graph_path, caller, act.as_ref(), &[id.clone()], None, after_hash.as_deref(), false, &[]);
        say(&format!("position 유지 확인함: `{id}` (확인 {at}, 기존 입장 유지)"));
        if let Some(msg) = note { say(&msg); }
        for w in warns {
            say(&format!("권고: {w}"));
        }
        return Ok(0);
    }

    let body = body_opt.unwrap();
    let body_len = base::len(&body);
    g.add_position(&id, Dated::new(at.clone(), Some(base::now_iso()), body, covers), !raw_covers.is_empty());
    let count = g.records[&id].positions.len();
    g.compact_position_covers(&id);
    let warns = validate_and_save(&mut g, &graph_path, &id, false, false)?;
    let after_hash = graph::file_fingerprint(&graph_path);
    log_write_nonfatal(&graph_path, caller, act.as_ref(), &[id.clone()], None, after_hash.as_deref(), false, &[]);
    say(&format!("position 추가함: `{id}` ({at}, 총 {count}건)"));
    if let Some(msg) = note { say(&msg); }
    if body_len > check::TEXT_MAX_CHARS {
        say(&format!(
            "권고: `{id}` position이 {body_len}자입니다 ({}자 이하 권장, 핵심 결론을 첫 문장에 두세요 — 중복 추가하지 말고 `rgraph position {id} --amend {count} \"…\"`로 다듬으세요)",
            check::TEXT_MAX_CHARS
        ));
    }
    for w in warns {
        say(&format!("권고: {w}"));
    }
    Ok(0)
}

fn cmd_set(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph_path = resolve_graph(a.graph.as_deref(), &caller)?;
    let want = clean_id(a.one("id").unwrap_or(""));
    let act = acting(&graph_path, &caller)?;
    let _lock = graph::lock_for(&graph_path)?;
    let mut g = load(&graph_path)?;
    g.ensure_clean()?;
    let id = g.resolve(&want).ok_or_else(|| Error::cli(format!("`{want}`가 그래프에 없습니다")))?.to_string();
    if a.reason_alias && g.records[&id].kind != "Decision" {
        return Err(Error::cli("사유 별칭은 Decision 전용입니다. Work 목적은 --need로 지정하세요"));
    }
    let old_status = g.records[&id].status.clone();
    let contrary_before = apply::contrary_counts(&g);
    let removed_refs: Vec<String> = a.option_all("--rm-ref").iter().map(|v| base::strip(v).to_string()).collect();
    apply::remove_uses(&mut g, &id, &apply::parse_nonempty_id_list(a.option_all("--rm-uses"), "--rm-uses")?, "--rm-uses")?;
    let overwrote_detail = {
        let rec = g.records.get_mut(&id).unwrap();
        let had_detail = rec.detail.as_deref().is_some_and(|d| !d.is_empty());
        let old_detail = rec.detail.clone();
        // Removals run before `--ref` additions, so `--rm-ref "a,b" --ref "a,b"` splits a joined entry.
        apply::remove_refs(rec, &removed_refs, "--rm-ref")?;
        apply_record_options(rec, a, &graph_path)?;
        had_detail && a.option("--detail").is_some() && rec.detail != old_detail
    };
    let linked = attach_claim_evidence(&mut g, &id, a)?;
    let extra_ids: Vec<String> = linked.iter().map(|(w, _, _, _)| w.clone()).collect();
    let status = g.records[&id].status.clone();
    let kind = g.records[&id].kind.clone();
    let warns = validate_and_save_many(
        &mut g,
        &graph_path,
        &id,
        &extra_ids,
        a.option("--title").is_some(),
        a.option("--text").is_some(),
    )?;
    let after_hash = graph::file_fingerprint(&graph_path);
    let mut logged_ids = vec![id.clone()];
    for wid in &extra_ids {
        if !logged_ids.contains(wid) {
            logged_ids.push(wid.clone());
        }
    }
    log_write_nonfatal(&graph_path, &caller, act.as_ref(), &logged_ids, Some(&id), after_hash.as_deref(), false, &[]);
    say(&format!("수정함: {kind} `{id}` [{status}]"));
    let mut said_removed: Vec<&str> = Vec::new();
    for r in &removed_refs {
        if !said_removed.contains(&r.as_str()) {
            said_removed.push(r);
            say(&format!("ref에서 삭제함: `{r}`"));
        }
    }
    for (wid, out_num, oid, dir) in &linked {
        let otag = oid.as_deref().map_or_else(|| format!("#{out_num}"), |x| format!("#{out_num}({x})"));
        say(&format!("근거 연결함: Work `{wid}` outcome {otag} → {dir} `{id}`"));
    }
    if overwrote_detail {
        say(&format!("참고: `{id}` 기존 detail을 덮어썼습니다 (보존 누적은 `--append-detail` 사용)"));
    }
    for w in &warns {
        say(&format!("권고: {w}"));
    }
    print_claim_bears_hint(&id, &warns);
    let status_set = a.option("--status").map(|_| id.clone()).into_iter().collect();
    for h in apply::new_contrary_hints(&contrary_before, &g, &status_set) {
        say(&h);
    }
    if status != old_status {
        if let Some(hint) = apply::missing_expect_hint(&g, [&id]) {
            say(&hint);
        }
    }
    if kind == "Work" && status == "done" && old_status != "done" {
        if let Some(hint) = apply::parent_review_hint(&g, &id) {
            say(&hint);
        }
    }
    Ok(0)
}

fn cmd_apply(a: &Args) -> Result<i32> {
    if a.flag("--schema") {
        say(&apply::schema_help());
        return Ok(0);
    }
    let caller = Caller::from_env();
    let graph_path = resolve_graph(a.graph.as_deref(), &caller)?;
    let raw_input = match a.one("file") {
        Some(p) if p != "-" => base::read_text(Path::new(p)).map_err(|e| Error::os(&e, Path::new(p)))?,
        _ => {
            let mut buf = String::new();
            io::stdin().read_to_string(&mut buf).map_err(|e| Error { kind: "OSError", msg: e.to_string() })?;
            buf
        }
    };
    if base::strip(&raw_input).is_empty() {
        return Err(Error::cli("apply 입력 JSON이 비어 있습니다 (stdin 또는 파일 경로; 스키마 확인은 `rgraph apply --schema`)"));
    }
    let payload: serde_json::Value = serde_json::from_str(&raw_input)
        .map_err(|e| Error::cli(format!("apply JSON 파싱 실패: {e} (`rgraph apply --schema` 참고)")))?;
    let dry_run = a.flag("--dry-run");
    let (act, in_conv) = if dry_run {
        let peeked = sessions::peek(&caller).filter(|p| p.graph == graph_path);
        (None, peeked.map(|p| p.session.key.short()))
    } else {
        let act = acting(&graph_path, &caller)?;
        let short = act.as_ref().map(|x| x.session.key.short());
        (act, short)
    };
    let res = apply::execute(&graph_path, &payload, dry_run, in_conv.as_deref()).map_err(|e| if dry_run {e} else {workspace::defer(&graph_path,&payload,act.as_ref().map(|x|&x.session.key),a.flag("--maintenance"),e)})?;
    if !res.dry_run && !res.duplicate && !res.touched_ids.is_empty() {
        log_write_nonfatal(
            &graph_path,
            &caller,
            act.as_ref(),
            &res.touched_ids,
            res.primary_id.as_deref(),
            res.after_hash.as_deref(),
            a.flag("--maintenance"),
            &res.outcomes,
        );
    }
    for l in &res.lines {
        say(l);
    }
    for w in &res.warnings {
        say(w);
    }
    for h in &res.hints {
        say(h);
    }
    if let Some(h) = res.after_hash.filter(|_| !res.dry_run && !res.duplicate) {
        say(&format!("지문: {h}"));
    }
    Ok(0)
}

fn cmd_check(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
    let ids: Option<Vec<String>> = a.option("--ids").map(|_| {
        a.option_all("--ids").iter().flat_map(|s| s.split(',')).map(clean_id).collect()
    });
    if let Some(wanted) = &ids {
        if wanted.iter().any(String::is_empty) {
            return Err(Error::cli("--ids에 확인할 id를 지정하세요"));
        }
        if let Some(id) = wanted.iter().find(|id| g.resolve(id).is_none()) {
            return Err(Error::cli(format!("확인 실패: `{id}`가 그래프에 없습니다. 쓰기 결과를 확인하세요")));
        }
    }
    let problems = check::check(&g, ids.as_deref());
    let warns = if ids.is_none() || a.flag("--all") { check::warnings(&g, ids.as_deref()) } else { Vec::new() };
    let written = acting(&graph, &caller)?.filter(|_| ids.is_none()).map_or_else(Vec::new, |x| x.session.written_this_turn());
    let affected = check::affected_by(&g, &written);
    let (current, earlier): (Vec<_>, Vec<_>) =
        warns.into_iter().partition(|w| w.id.as_ref().is_some_and(|id| affected.contains(id)));
    for p in &problems {
        say(&p.to_string());
    }
    if !affected.is_empty() && !earlier.is_empty() {
        say("이전 기록의 권고:");
    }
    for line in check::render_warnings(&g, &earlier, a.flag("--all")) {
        say(&line);
    }
    if ids.is_none() {
        let untitled = g.records.values().filter(|r| r.title.is_none()).count();
        if untitled > 0 {
            say(&format!("참고: title 없는 기록 {untitled}개 (rgraph set <id> --title \"…\"로 추가 가능)"));
        }
    }
    if !affected.is_empty() {
        say(if current.is_empty() { "이번 요청에서 쓴 기록: 권고 없음" } else { "이번 요청에서 쓴 기록의 권고:" });
    }
    for line in check::render_warnings(&g, &current, a.flag("--all")) {
        say(&line);
    }
    say(&if problems.is_empty() { "위반 없음".to_string() } else { format!("위반 {}건", problems.len()) });
    Ok(i32::from(!problems.is_empty()))
}

fn cmd_hook(event: &str, agent: Option<Agent>) -> i32 {
    std::panic::set_hook(Box::new(|_| {}));
    let ran = std::panic::catch_unwind(|| {
        let mut stdin = Vec::new();
        io::stdin().read_to_end(&mut stdin).map_err(|e| Error { kind: "OSError", msg: e.to_string() })?;
        hooks::run(event, agent, &String::from_utf8_lossy(&stdin), &rgraph_command())
    });
    let failed = match ran {
        Ok(Ok(Some(out))) => {
            say(&out);
            None
        }
        Ok(Ok(None)) => None,
        Ok(Err(e)) => Some((e.kind, e.msg)),
        Err(panic) => {
            let msg = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
            Some(("panic", msg.unwrap_or_default()))
        }
    };
    if let Some((kind, msg)) = failed {
        if let Some(out) = hooks::on_error(agent) {
            say(out);
        }
        let _ = writeln!(io::stderr(), "rgraph hook {event}: {kind}: {}", base::take(&msg, 160).replace('\n', " "));
    }
    0
}

fn cmd_splice(a: &Args) -> Result<i32> {
    let draft = a.graph.as_deref().ok_or_else(|| Error::cli("rgraph splice --graph <초안> <조각>…: 초안 경로가 필요합니다"))?;
    if workspace::resolve(Path::new(draft))!=base::realpath(Path::new(draft)){return Err(Error::cli("공유 스냅샷은 초안이 아닙니다"))}
    let res = splice::splice(draft, a.many("fragments"), a.option("--expect-hash"))?;
    for line in res.lines {
        say(&line);
    }
    let real_graph = path_string(&base::realpath(Path::new(draft)));
    let caller = Caller::from_env();
    let act = sessions::active(&caller, false).ok().flatten().filter(|x| x.graph == real_graph);
    log_write_nonfatal(&real_graph, &caller, act.as_ref(), &res.touched_ids, None, res.after_hash.as_deref(), false, &[]);
    Ok(0)
}

fn cmd_switch(a: &Args) -> Result<i32> {
    let target = a.graph.as_deref().ok_or_else(|| Error::cli("rgraph switch --graph <대상> <초안>: --graph <대상 graph.jsonl>이 필요합니다"))?;
    let draft = a.one("draft").unwrap_or("");
    let resolved=workspace::resolve(Path::new(target));
    let target=resolved.to_str().ok_or_else(||Error::cli("invalid graph path"))?;
    let res = splice::switch_draft(target, draft, a.option("--expect-hash"), a.option("--backup"), a.flag("--keep-draft"))?;
    for line in res.lines {
        say(&line);
    }
    let real_graph = path_string(&base::realpath(Path::new(target)));
    let caller = Caller::from_env();
    let act = sessions::active(&caller, false).ok().flatten().filter(|x| x.graph == real_graph);
    log_write_nonfatal(&real_graph, &caller, act.as_ref(), &res.touched_ids, None, res.after_hash.as_deref(), false, &[]);
    Ok(0)
}

fn cmd_setup(a: &Args) -> Result<i32> {
    for line in setup::setup(a.flag("--apply"), a.one("plugin"))? {
        say(&line);
    }
    Ok(0)
}

fn cmd_survey(a: &Args) -> Result<i32> {
    for line in survey::survey(Path::new(a.one("dir").unwrap_or("."))) {
        say(&line);
    }
    Ok(0)
}

fn main() {
    // Ignore SIGXFSZ so RLIMIT_FSIZE surfaces as EFBIG (Errno 27) and runs full temp-file and
    // idempotency-log cleanup rather than abruptly terminating mid-write with signal 25.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
    }
    let argv: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let a = parse_args(&argv);
    let code = match a.cmd {
        "hook" => cmd_hook(a.one("event").unwrap_or(""), a.option("--agent").and_then(Agent::parse)),
        cmd => {
            let ran = match cmd {
                "workspace" => workspace::run(a.one("action").unwrap_or("")),
                "init" => cmd_init(&a),
                "on" => cmd_on(&a),
                "off" => cmd_off(&a),
                "rules" => cmd_rules(&a),
                "outline" => cmd_outline(&a),
                "scope" => cmd_scope(&a),
                "show" => cmd_show(&a),
                "where" => cmd_where(&a),
                "brief" => cmd_brief(&a),
                "find" => cmd_find(&a),
                "add" => cmd_add(&a),
                "outcome" => cmd_outcome(&a),
                "position" => cmd_position(&a),
                "set" => cmd_set(&a),
                "apply" => cmd_apply(&a),
                "check" => cmd_check(&a),
                "splice" => cmd_splice(&a),
                "switch" => cmd_switch(&a),
                "setup" => cmd_setup(&a),
                "mcp" => mcp::serve(),
                _ => cmd_survey(&a),
            };
            ran.unwrap_or_else(|e| {
                let e=workspace::defer_single(&a,e);
                eprintln!("rgraph: {e}");
                1
            })
        }
    };
    let _ = io::stdout().flush();
    exit(code)
}
