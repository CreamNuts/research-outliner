//! `rgraph`: the research graph CLI (`graph.jsonl`, schema `research-graph/v3`).
//! Text output for the agent, Korean framing, atomic locked writes with immediate validation.

mod base;
mod check;
mod conv;
mod graph;
mod hooks;
mod sessions;
mod setup;
mod splice;
mod survey;
mod text;
mod where_cmd;

use base::{Error, Result};
use conv::{Agent, Caller};
use graph::{load, Bear, Dated, Outcome, Record, Replace, Show, SCHEMA};
use indexmap::IndexMap;
use sessions::New;
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::exit;

// --- arguments ---------------------------------------------------------------------------------

const TOP_USAGE: &str = "usage: rgraph [-h] [-V] [--graph GRAPH]
              {init,on,off,rules,outline,scope,show,where,brief,add,outcome,position,set,check,splice,survey,hook,setup}
              ...
";

const TOP_HELP: &str = "
연구 그래프(graph.jsonl v3)를 읽고 쓰는 CLI

positional arguments:
  {init,on,off,rules,outline,scope,show,where,brief,add,outcome,position,set,check,splice,survey,hook,setup}
    init                새 graph.jsonl과 루트 질문 생성
    on                  이 대화의 연구 모드를 켜고 규칙·지도·현황/범위를 출력
    off                 이 대화의 연구 모드를 끔
    rules               현재 대화의 연구 모드 규칙만 읽기 전용으로 출력
    outline             질문 지도
    scope               한 질문의 범위
    show                기록 상세 (기본 긴 본문·이전 이력 접음, --full로 전부)
    where               현재 대화의 프로젝트 내 위치·목적·접점 (--json [--compact])
    brief               연구 모드를 켜지 않고 읽기 전용으로 지도·활성 최전선·핵심 현황 출력
    add                 새 기록 추가 (question|claim|work|decision)
    outcome             Work에 결과 추가 또는 기존 항목 수정 (--amend <번호>)
    position            Question에 현재 입장 한 줄 추가
    set                 기존 기록의 필드/상태 갱신 (--append-detail로 detail 누적)
    check               규칙 위반 및 권고 검사 (--all로 묶인 권고 전부 표시)
    splice              JSONL 기록 조각을 초안에 id로 끼워 넣음 (--graph <초안>)
    survey              초기 임포트/정리 전 프로젝트 현황 조사
    setup               에이전트별 플러그인 설치 여부 (--apply: Antigravity 등록)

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

const SPECS: [Spec; 18] = [
    spec("init", &[("root_id", Nargs::One)], &[], &["--title", "--text", "--project", "--at"],
         "usage: rgraph init [-h] [--graph GRAPH] [--project NAME] [--title TITLE] --text TEXT root_id\n",
         "  root_id\n", "  --title TITLE  짧은 제목 (30자 이하 권장, 40자 초과 시 경고)\n  --text TEXT    루트 질문 문장\n  --project NAME 프로젝트 이름\n  --at DATE      YYYY-MM-DD\n"),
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
         "  question       선택: 특정 질문 id 또는 키워드\n", ""),
    spec("add", &[("kind", Nargs::One), ("id", Nargs::One)], &[], RECORD_OPTS,
         "usage: rgraph add [-h] [--graph GRAPH] kind id [--title TITLE] --text TEXT [--under Q] ...\n",
         "  kind           question|claim|work|decision\n  id             소문자 kebab-case id\n",
         "  --title TITLE  짧은 제목 (2~6단어, 30자 이하 권장, 40자 초과 시 경고)\n  --text TEXT    한 문장 (90자 이하 권장, 최대 160자)\n  --under Q      속한 Question id\n  --supported-by W Claim 전용: 지지 근거 Work id 연결 (--status 생략 시 supported 자동 설정, 반복 가능)\n  --weakened-by W  Claim 전용: 약화 근거 Work id 연결 (--status 생략 시 weakened 자동 설정, 반복 가능)\n  --need/--expect/--by/--why/--on/--replaces/--uses/--ref/--was/--body/--detail\n"),
    spec("outcome", &[("work", Nargs::One), ("text", Nargs::Optional)], &["--done", "--no-keep-detail"],
         &["--at", "--supports", "--weakens", "--shows", "--ref", "--detail", "--amend", "--expect-hash"],
         "usage: rgraph outcome [-h] [--graph GRAPH] [--amend N] [--expect-hash H] [--done] [--supports C] [--weakens C] [--shows S] [--detail TEXT] work [text]\n",
         "  work           Work id\n  text           결과 한 문장 (--amend에서는 생략 가능)\n",
         "  --amend N      기존 outcome #N(1부터, `rgraph show --full` 확인)을 제자리 수정\n  --expect-hash  --amend 대상의 [hash] 확인값 (동시 수정 충돌 방지)\n  --no-keep-detail --amend 문장 교체 시 원문을 detail에 보존하지 않음\n  --done         Work status를 done으로 변경\n  --supports C   지지하는 Claim id (반복 가능)\n  --weakens C    약화하는 Claim id (반복 가능)\n  --shows S      `<supports|weakens|context>|경로|설명` (반복 가능)\n  --ref PATH     참고 보고서/로그 경로 (반복 가능)\n  --detail TEXT  세부 수치·플래그 (기존 detail 뒤에 덧붙임)\n"),
    spec("position", &[("question", Nargs::One), ("text", Nargs::One)], &[], &["--at"],
         "usage: rgraph position [-h] [--graph GRAPH] [--at DATE] question text\n",
         "  question       Question id\n  text           현재 입장 문장\n", "  --at DATE      YYYY-MM-DD\n"),
    spec("set", &[("id", Nargs::One)], &[], RECORD_OPTS,
         "usage: rgraph set [-h] [--graph GRAPH] id [--status S] [--title TITLE] [--text TEXT] [--append-detail TEXT] ...\n",
         "  id             대상 기록 id\n",
         "  --supported-by W Claim 전용: 지지 근거 Work id를 해당 Work 최신 outcome에 연결 (반복 가능)\n  --weakened-by W  Claim 전용: 약화 근거 Work id를 해당 Work 최신 outcome에 연결 (반복 가능)\n  --title/--text/--under/--need/--expect/--by/--why/--on/--replaces/--uses/--ref/--was/--body/--detail/--append-detail\n"),
    spec("check", &[], &["--all"], &["--ids"], "usage: rgraph check [-h] [--graph GRAPH] [--ids IDS] [--all]\n",
         "", "  --ids IDS      쉼표로 구분한 id만\n  --all          묶인 권고와 조상 낡음 경고를 모두 펼쳐서 출력\n"),
    spec("splice", &[("fragments", Nargs::Some)], &[], &["--expect-hash"],
         "usage: rgraph splice [-h] --graph GRAPH [--expect-hash H] fragments [fragments ...]\n",
         "  fragments\n", "  --expect-hash  대상 그래프의 12자리 SHA-1 지문 확인값\n"),
    spec("survey", &[("dir", Nargs::Optional)], &[], &[], "usage: rgraph survey [-h] [dir]\n", "  dir\n", ""),
    spec("hook", &[("event", Nargs::One)], &[], &["--agent"],
         "usage: rgraph hook [-h] [--agent {antigravity}] {session-start,prompt,session-end}\n",
         "  {session-start,prompt,session-end}\n",
         "  --agent {antigravity}\n                        훅을 부른 에이전트\n"),
    spec("setup", &[("plugin", Nargs::Optional)], &["--apply"], &[], "usage: rgraph setup [-h] [--apply] [plugin]\n",
         "  plugin         플러그인 폴더 (없으면 Claude Code가 받아 둔 마켓플레이스의 plugin/)\n",
         "  --apply        Antigravity에 설치: 자기 홈에는 링크, T3 프로필마다 복사본\n"),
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
        usage_error(TOP_USAGE, "rgraph", &format!("argument cmd: invalid choice: '{cmd}' (choose from {})", names.join(", ")))
    };
    let prog = format!("rgraph {}", spec.name);
    let mut a = Args { cmd: spec.name, graph, positionals: HashMap::new(), flags: HashSet::new(), options: HashMap::new() };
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
    unknown.extend(rest);
    if !unknown.is_empty() {
        let hint = if matches!(spec.name, "add" | "set")
            && unknown.iter().any(|u| {
                let flag = u.split('=').next().unwrap_or(u.as_str());
                matches!(flag, "--bears" | "--supports" | "--weakens")
            })
        {
            " (힌트: Claim에 근거 Work를 연결하려면 --supported-by <work-id> / --weakened-by <work-id>를 쓰거나, `rgraph outcome <work-id> --amend <번호> --supports <claim-id>`를 쓰세요)"
        } else {
            ""
        };
        usage_error(spec.usage, &prog, &format!("unrecognized arguments: {}{hint}", unknown.join(" ")));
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
        return Ok(path_string(&base::realpath(Path::new(p))));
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
        let focus_q = load(graph)
            .ok()
            .and_then(|g| where_cmd::session_focus(&g, &a.session).active.into_iter().next());
        say(&text::rules(
            &rgraph_command(),
            graph,
            focus_q.as_deref().or_else(|| a.session.question()),
            &a.session.key.short(),
        ));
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
fn log_write_nonfatal(graph: &str, caller: &Caller, a: Option<&sessions::Active>, ids: &[String], hash: Option<&str>) {
    if let Err(e) = sessions::log_write_any(graph, caller, a, ids, hash) {
        eprintln!("rgraph: 경고: 그래프는 저장했지만 세션 로그 기록 실패: {e}");
    }
}

fn append_detail_line(rec: &mut Record, line: &str) {
    let v = base::strip(line);
    if v.is_empty() {
        return;
    }
    match rec.detail.as_mut() {
        Some(existing) if !existing.is_empty() => {
            if !existing.lines().any(|l| base::strip(l) == v) {
                existing.push('\n');
                existing.push_str(v);
            }
        }
        _ => rec.detail = Some(v.to_string()),
    }
}

fn say(text: &str) {
    let _ = writeln!(io::stdout().lock(), "{text}");
}

// --- helpers for write commands ---------------------------------------------------------------

fn clean_id(raw: &str) -> String {
    base::strip(raw).trim_matches(['`', ',']).to_string()
}

fn parse_replace(raw: &str) -> Result<Replace> {
    let s = base::strip(raw);
    let (id, why) = match s.split_once(':').or_else(|| s.split_once(" — ")) {
        Some((i, w)) => (clean_id(i), Some(base::strip(w).to_string()).filter(|x| !x.is_empty())),
        None => (clean_id(s), None),
    };
    if id.is_empty() {
        return Err(Error::cli(format!("--replaces 형식이 잘못됨: `{raw}` (`<id>` 또는 `<id>:<이유>`)")));
    }
    Ok(Replace { id, why })
}

fn parse_show(raw: &str) -> Result<Show> {
    let parts: Vec<&str> = raw.splitn(3, '|').map(base::strip).collect();
    if parts.len() < 2 || parts[1].is_empty() || !graph::SHOWS_DIRECTIONS.contains(&parts[0]) {
        let dirs = graph::SHOWS_DIRECTIONS.join("|");
        return Err(Error::cli(format!(
            "--shows 형식이 잘못됨: `{raw}` (`<{dirs}>|<경로>|<설명>`, 예: `supports|figs/plot.png|핵심 비교`)"
        )));
    }
    Ok(Show {
        dir: parts[0].to_string(),
        path: parts[1].to_string(),
        caption: parts.get(2).copied().unwrap_or("").to_string(),
    })
}

fn push_unique(vec: &mut Vec<String>, items: &[String], clean: bool) {
    for raw in items {
        for part in raw.split(',') {
            let v = if clean { clean_id(part) } else { base::strip(part).to_string() };
            if !v.is_empty() && !vec.contains(&v) {
                vec.push(v);
            }
        }
    }
}

fn ref_exists_literally(raw: &str, graph_path: &str) -> bool {
    let p = Path::new(raw);
    if p.is_absolute() || p.exists() {
        return p.exists();
    }
    if let Some(gdir) = Path::new(graph_path).parent() {
        if gdir.join(p).exists() {
            return true;
        }
        if let Some(root) = gdir.parent() {
            if root.join(p).exists() {
                return true;
            }
        }
    }
    false
}

/// Appends unique `--ref` paths, splitting comma-joined lists (`a.json,b.json`) unless the
/// comma-containing string exists literally as a single file on disk.
fn push_refs(target: &mut Vec<String>, items: &[String], graph_path: &str) {
    for raw in items {
        let trimmed = base::strip(raw);
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains(',') && !ref_exists_literally(trimmed, graph_path) {
            let parts: Vec<&str> = trimmed.split(',').map(base::strip).filter(|s| !s.is_empty()).collect();
            if parts.len() >= 2 {
                for part in parts {
                    let v = part.to_string();
                    if !target.contains(&v) {
                        target.push(v);
                    }
                }
                continue;
            }
        }
        let v = trimmed.to_string();
        if !target.contains(&v) {
            target.push(v);
        }
    }
}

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

fn attach_claim_evidence(g: &mut graph::Graph, claim_id: &str, a: &Args) -> Result<Vec<(String, usize, &'static str)>> {
    let mut specs: Vec<(String, &'static str)> = Vec::new();
    for raw in a.option_all("--supported-by") {
        for w in raw.split(',').map(clean_id).filter(|s| !s.is_empty()) {
            specs.push((w, "supports"));
        }
    }
    for raw in a.option_all("--weakened-by") {
        for w in raw.split(',').map(clean_id).filter(|s| !s.is_empty()) {
            specs.push((w, "weakens"));
        }
    }
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    if g.records[claim_id].kind != "Claim" {
        return Err(Error::cli(
            "--supported-by/--weakened-by는 Claim에만 사용합니다 (Work에는 `rgraph outcome --supports/--weakens`를 쓰세요)",
        ));
    }
    let mut resolved: Vec<(String, &'static str)> = Vec::new();
    for (want, dir) in specs {
        let flag = if dir == "supports" { "--supported-by" } else { "--weakened-by" };
        let wid = g
            .resolve(&want)
            .ok_or_else(|| Error::cli(format!("{flag}의 `{want}`가 그래프에 없습니다")))?
            .to_string();
        let wrec = &g.records[&wid];
        if wrec.kind != "Work" {
            return Err(Error::cli(format!("{flag}의 `{wid}`는 Work가 아닙니다 ({})", wrec.kind)));
        }
        if wrec.outcomes.is_empty() {
            return Err(Error::cli(format!(
                "{flag}의 Work `{wid}`에 아직 outcome이 없습니다 — 먼저 `rgraph outcome {wid} \"…\"`로 결과를 기록한 뒤 다시 연결하세요"
            )));
        }
        resolved.push((wid, dir));
    }
    let mut linked = Vec::new();
    for (wid, dir) in resolved {
        let existing = g.records[&wid].outcomes.last().unwrap().bears.clone();
        let mut merged = existing;
        push_unique_bears(
            &mut merged,
            vec![Bear { dir: dir.to_string(), claim: claim_id.to_string() }],
            g,
        );
        let wrec = g.records.get_mut(&wid).unwrap();
        let out_num = wrec.outcomes.len();
        wrec.outcomes.last_mut().unwrap().bears = merged;
        linked.push((wid, out_num, dir));
    }
    Ok(linked)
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
        None => base::cwd().join("research").join("graph.jsonl"),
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
    r.line = 2;
    let mut records = IndexMap::new();
    records.insert(r.id.clone(), r);
    let path_str = path_string(&target);
    let _lock = graph::lock_for(&path_str)?;
    let mut g = graph::Graph::build(&path_str, SCHEMA.to_string(), project, records, Vec::new(), Vec::new());
    validate_and_save(&mut g, &path_str, &root_id, true, true)?;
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
    sessions::point(&caller, &sessions::Found { graph: graph.clone(), key: key.clone() });

    let focus_for_others: Vec<String> = question.map(|q| vec![q.to_string()]).unwrap_or_default();
    let others = where_cmd::active_other_sessions(&g, Some(&key), &focus_for_others);

    let mut parts = Vec::new();
    let mut room: Option<usize> = None;
    if !no_rules {
        let rules_text = text::rules(&rgraph_command(), &graph, question, &key.short());
        let mut avail = text::ON_BUDGET.saturating_sub(text::size(&rules_text));
        parts.push(rules_text);
        let ol_cap = text::OUTLINE_BUDGET.min((avail * 2 / 5).max(800)).min(avail.saturating_sub(2));
        if ol_cap >= 400 {
            let ol = text::outline(&g, ol_cap);
            if text::size(&ol) + 2 <= avail {
                avail -= text::size(&ol) + 2;
                parts.push(ol);
            }
        }
        room = Some(avail);
    }
    let other_block = format_others_block(&others);
    let push_note = |parts: &mut Vec<String>, room: &mut Option<usize>, note: String| {
        if let Some(r) = room.as_mut() {
            let need = text::size(&note) + 2;
            if need <= *r {
                *r -= need;
                parts.push(note);
            }
        } else {
            parts.push(note);
        }
    };
    let push_scoped = |parts: &mut Vec<String>, room: Option<usize>, qid: &str| -> Result<Vec<String>> {
        let (scope_cap, include_others) = match room {
            Some(avail) => {
                let ob_need = other_block.as_deref().map_or(0, |b| text::size(b) + 2);
                let keep_ob = ob_need > 0 && avail >= ob_need + 1200;
                let for_scope = avail.saturating_sub(if keep_ob { ob_need } else { 0 }).saturating_sub(2);
                (for_scope, keep_ob)
            }
            None => (text::ON_SCOPE_BUDGET, other_block.is_some()),
        };
        let (text, ids) = text::scope(&g, qid, Some(scope_cap))?;
        parts.push(text);
        if include_others {
            if let Some(ob) = &other_block {
                parts.push(ob.clone());
            }
        }
        Ok(ids)
    };
    let push_brief = |parts: &mut Vec<String>, room: Option<usize>| {
        let brief_cap = match room {
            Some(avail) => avail.saturating_sub(2),
            None => text::ON_BRIEF_BUDGET,
        };
        if brief_cap >= 200 {
            let brief = text::project_brief(&g, &others, brief_cap);
            if !brief.is_empty() {
                parts.push(brief);
            }
        }
    };
    match resolved {
        StartTarget::Exact(record) => {
            let qid = g.home(&record.id).unwrap_or(&record.id);
            let ids = push_scoped(&mut parts, room, qid)?;
            sessions::append(&graph, &key, New::Read(&ids))?;
        }
        StartTarget::Suggestions(cands) => {
            let listed: Vec<String> = cands.iter().map(|c| text::label(c)).collect();
            push_note(
                &mut parts,
                &mut room,
                format!(
                    "입력 `{want}`와 관련된 질문 후보: {} — 초점을 고정하려면 `rgraph on --no-rules <id>`로 선택하세요.",
                    listed.join(", ")
                ),
            );
            push_brief(&mut parts, room);
        }
        StartTarget::NotFound => {
            push_note(
                &mut parts,
                &mut room,
                format!("질문 `{want}`를 그래프에서 찾지 못했습니다. 위 질문 지도의 id로 rgraph scope <id>를 보세요."),
            );
            push_brief(&mut parts, room);
        }
        StartTarget::None => {
            if let Some(prev_q) = restored_q {
                let lbl = g.get(prev_q).map(text::label).unwrap_or_else(|| format!("`{prev_q}`"));
                push_note(&mut parts, &mut room, format!("이전 초점 질문 {lbl}의 범위를 이어서 불러왔습니다."));
                let ids = push_scoped(&mut parts, room, prev_q)?;
                sessions::append(&graph, &key, New::Read(&ids))?;
            } else {
                push_brief(&mut parts, room);
            }
        }
    }
    say(&parts.join("\n\n"));
    Ok(0)
}

/// Pure read-only deterministic project digest (never requires a session ID, never writes logs or
/// pointers) so read-only / presentation / forked sessions do not have to read raw `graph.jsonl`.
fn cmd_brief(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
    let peeked = sessions::peek(&caller).filter(|p| p.graph == graph);
    let cur_key = peeked.as_ref().map(|p| &p.session.key);
    let want = base::strip(&a.many("question").join(" ")).trim_matches('`').to_string();
    let resolved = resolve_start_target(&g, &want);
    let ol = text::outline(&g, 3200.min(text::OUTLINE_BUDGET));
    let mut room = text::ON_BUDGET.saturating_sub(text::size(&ol));
    let mut parts = vec![ol];
    let push_scoped = |parts: &mut Vec<String>, room: usize, qid: &str| -> Result<()> {
        let others = where_cmd::active_other_sessions(&g, cur_key, &[qid.to_string()]);
        let other_block = format_others_block(&others);
        let ob_need = other_block.as_deref().map_or(0, |b| text::size(b) + 2);
        let keep_ob = ob_need > 0 && room >= ob_need + 1200;
        let scope_cap = room.saturating_sub(if keep_ob { ob_need } else { 0 }).saturating_sub(2);
        let (text, _) = text::scope(&g, qid, Some(scope_cap))?;
        parts.push(text);
        if keep_ob {
            if let Some(ob) = other_block {
                parts.push(ob);
            }
        }
        Ok(())
    };
    let push_brief = |parts: &mut Vec<String>, room: usize| {
        let brief_cap = room.saturating_sub(2);
        if brief_cap >= 200 {
            let others = where_cmd::active_other_sessions(&g, cur_key, &[]);
            let brief = text::project_brief(&g, &others, brief_cap);
            if !brief.is_empty() {
                parts.push(brief);
            }
        }
    };
    match resolved {
        StartTarget::Exact(record) => {
            let qid = g.home(&record.id).unwrap_or(&record.id);
            push_scoped(&mut parts, room, qid)?;
        }
        StartTarget::Suggestions(cands) if cands.len() == 1 => {
            let qid = cands[0].id.as_str();
            let note = format!("입력 `{want}`에서 질문 {}를 선택했습니다.", text::label(cands[0]));
            room = room.saturating_sub(text::size(&note) + 2);
            parts.push(note);
            push_scoped(&mut parts, room, qid)?;
        }
        StartTarget::Suggestions(cands) => {
            let listed: Vec<String> = cands.iter().map(|c| text::label(c)).collect();
            let note = format!(
                "입력 `{want}`에 여러 질문이 일치합니다: {} — 특정 분기는 `rgraph brief <id>` 또는 `rgraph scope <id>`로 보세요.",
                listed.join(", ")
            );
            room = room.saturating_sub(text::size(&note) + 2);
            parts.push(note);
            push_brief(&mut parts, room);
        }
        StartTarget::NotFound => {
            let note = format!("질문 `{want}`를 그래프에서 찾지 못했습니다. 아래 전체 현황과 질문 지도를 참고하세요.");
            room = room.saturating_sub(text::size(&note) + 2);
            parts.push(note);
            push_brief(&mut parts, room);
        }
        StartTarget::None => {
            push_brief(&mut parts, room);
        }
    }
    say(&parts.join("\n\n"));
    Ok(0)
}

fn cmd_off() -> Result<i32> {
    let Some(found) = sessions::find(&Caller::from_env()) else {
        say("이 대화는 연구 모드가 아닙니다.");
        return Ok(0);
    };
    sessions::append(&found.graph, &found.key, New::Off)?;
    say(&format!("연구 모드를 껐습니다. 다시 켜려면 {}.", conv::invocation("research-start")));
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
    acting(&graph, &caller)?;
    say(&text::outline(&g, text::OUTLINE_BUDGET));
    Ok(0)
}

fn cmd_scope(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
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
    let (text, shown) = text::show(&load(&graph)?, &ids, a.flag("--full"));
    let acting = acting(&graph, &caller)?;
    say(&text);
    log_read(acting.as_ref(), &shown)?;
    Ok(0)
}

fn cmd_where(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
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
    if let Some(ref active) = act {
        r.in_conv = Some(active.session.key.short());
    }
    apply_record_options(&mut r, a, &graph_path)?;
    r.line = g.records.len() + 2;

    // insert after the last record under the same question, else at the end
    let home = r.under.clone();
    let mut list: Vec<Record> = g.records.into_values().collect();
    let spot = list.iter().rposition(|x| home.as_ref().is_some_and(|h| &x.id == h || x.under.as_ref() == Some(h)));
    list.insert(spot.map_or(list.len(), |k| k + 1), r);
    let mut new_map = IndexMap::new();
    for (i, mut rec) in list.into_iter().enumerate() {
        rec.line = i + 2;
        new_map.insert(rec.id.clone(), rec);
    }
    g.records = new_map;
    g.reindex();

    let linked = attach_claim_evidence(&mut g, &id, a)?;
    if a.option("--status").is_none() && !linked.is_empty() {
        match g.supports_weakens(&id) {
            (s, 0) if s > 0 => g.records.get_mut(&id).unwrap().status = "supported".to_string(),
            (0, w) if w > 0 => g.records.get_mut(&id).unwrap().status = "weakened".to_string(),
            _ => {}
        }
    }
    let extra_ids: Vec<String> = linked.iter().map(|(w, _, _)| w.clone()).collect();
    let warns = validate_and_save_many(&mut g, &graph_path, &id, &extra_ids, true, true)?;
    let after_hash = graph::file_fingerprint(&graph_path);
    let mut logged_ids = vec![id.clone()];
    for wid in &extra_ids {
        if !logged_ids.contains(wid) {
            logged_ids.push(wid.clone());
        }
    }
    log_write_nonfatal(&graph_path, &caller, act.as_ref(), &logged_ids, after_hash.as_deref());
    say(&format!("추가함: {} `{id}` [{}]", spec.name, g.records[&id].status));
    for (wid, out_num, dir) in &linked {
        say(&format!("근거 연결함: Work `{wid}` outcome #{out_num} → {dir} `{id}`"));
    }
    if g.records[&id].title.is_none() {
        say(&format!("권고: `{id}`에 title이 없습니다 (--title \"2~6단어 제목\" 권장)"));
    }
    for w in &warns {
        say(&format!("권고: {w}"));
    }
    print_claim_bears_hint(&id, &warns);
    Ok(0)
}

fn push_unique_bears(target: &mut Vec<Bear>, incoming: Vec<Bear>, g: &graph::Graph) {
    for b in incoming {
        let norm_claim = g.resolve(&b.claim).unwrap_or(&b.claim);
        let dup = target
            .iter()
            .any(|e| e.dir == b.dir && g.resolve(&e.claim).unwrap_or(&e.claim) == norm_claim);
        if !dup {
            target.push(b);
        }
    }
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
                return Err(Error::cli("--amend 값이 비어 있습니다 (1부터 번호 또는 `latest`)"));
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
    if amend_raw.is_none() && expect_hash.is_some() {
        return Err(Error::cli("--expect-hash는 --amend와 함께 사용합니다"));
    }

    let mut incoming_bears = Vec::new();
    for raw in a.option_all("--supports") {
        for c in raw.split(',').map(clean_id).filter(|s| !s.is_empty()) {
            incoming_bears.push(Bear { dir: "supports".to_string(), claim: c });
        }
    }
    for raw in a.option_all("--weakens") {
        for c in raw.split(',').map(clean_id).filter(|s| !s.is_empty()) {
            incoming_bears.push(Bear { dir: "weakens".to_string(), claim: c });
        }
    }
    let mut incoming_shows = Vec::new();
    for raw in a.option_all("--shows") {
        incoming_shows.push(parse_show(raw)?);
    }

    let act = acting(&graph_path, &caller)?;
    let _lock = graph::lock_for(&graph_path)?;
    let mut g = load(&graph_path)?;
    g.ensure_clean()?;
    let id = g.resolve(&want).ok_or_else(|| Error::cli(format!("`{want}`가 그래프에 없습니다")))?.to_string();
    if g.records[&id].kind != "Work" {
        return Err(Error::cli(format!("`{id}`는 Work가 아닙니다 ({})", g.records[&id].kind)));
    }

    if let Some(amend_spec) = amend_raw {
        let len = g.records[&id].outcomes.len();
        if len == 0 {
            return Err(Error::cli(format!("`{id}`에 수정할 outcome이 없습니다")));
        }
        let idx = if amend_spec.eq_ignore_ascii_case("latest") {
            if len > 1 && expect_hash.is_none() {
                return Err(Error::cli(format!(
                    "`{id}`에 outcome이 {len}건 있습니다. 동시 추가 충돌을 막으려면 `--amend <번호>`(1~{len}, `rgraph show {id} --full` 확인) 또는 `--expect-hash`를 지정하세요"
                )));
            }
            len - 1
        } else {
            let n: usize = amend_spec.parse().map_err(|_| Error::cli(format!("--amend 번호가 잘못됨: `{amend_spec}` (1~{len})")))?;
            if n == 0 || n > len {
                return Err(Error::cli(format!("`{id}` outcome #{n}이 없습니다 (유효 범위: 1~{len})")));
            }
            n - 1
        };
        let has_mutation = body_opt.is_some()
            || !incoming_bears.is_empty()
            || !incoming_shows.is_empty()
            || !a.option_all("--ref").is_empty()
            || !a.option_all("--detail").is_empty()
            || a.flag("--done");
        if !has_mutation {
            return Err(Error::cli("--amend에 수정할 문장이나 옵션(--supports/--weakens/--shows/--ref/--detail/--done)을 지정하세요"));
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
        // Resolve claim aliases against immutable `g` before mutating the record.
        let existing_bears = g.records[&id].outcomes[idx].bears.clone();
        let mut merged_bears = existing_bears;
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
                o.text = new_body;
            }
        }
        o.bears = merged_bears;
        for sh in incoming_shows {
            if !o.shows.contains(&sh) {
                o.shows.push(sh);
            }
        }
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
        let bear_claims: Vec<String> = g.records[&id].outcomes[idx].bears.iter().map(|b| b.claim.clone()).collect();
        warns.extend(check::write_warnings(&g, &bear_claims, false, false));
        let after_hash = graph::file_fingerprint(&graph_path);
        log_write_nonfatal(&graph_path, &caller, act.as_ref(), &[id.clone()], after_hash.as_deref());
        say(&format!("outcome #{} 수정함: `{id}` [{status}] ({old_at}, [{new_hash}])", idx + 1));
        if text_changed {
            say(&format!("  이전: {}", text::cut(&old_text, 120)));
            say(&format!("  변경: {}", text::cut(&new_text_preview, 120)));
        }
        if body_len > check::TEXT_MAX_CHARS {
            say(&format!(
                "권고: `{id}` outcome이 {body_len}자입니다 ({}자 이하 권장, 핵심 결론을 첫 문장에 두세요 — `rgraph outcome {id} --amend {} \"…\"`로 다듬을 수 있습니다)",
                check::TEXT_MAX_CHARS,
                idx + 1
            ));
        }
        for w in warns {
            say(&format!("권고: {w}"));
        }
        return Ok(0);
    }

    let body = body_opt.unwrap();
    let at = a.option("--at").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(base::today);
    let body_len = base::len(&body);
    let mut bears = Vec::new();
    push_unique_bears(&mut bears, incoming_bears, &g);
    let rec = g.records.get_mut(&id).unwrap();
    rec.outcomes.push(Outcome { at: at.clone(), text: body, bears, shows: incoming_shows });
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
    log_write_nonfatal(&graph_path, &caller, act.as_ref(), &[id.clone()], after_hash.as_deref());
    say(&format!("outcome 추가함: `{id}` [{status}] ({at}, 총 {count}건)"));
    if body_len > check::TEXT_MAX_CHARS {
        say(&format!(
            "권고: `{id}` outcome이 {body_len}자입니다 ({}자 이하 권장, 핵심 결론을 첫 문장에 두세요 — 중복 추가하지 말고 `rgraph outcome {id} --amend {count} \"…\"`로 다듬으세요)",
            check::TEXT_MAX_CHARS
        ));
    }
    for w in warns {
        say(&format!("권고: {w}"));
    }
    Ok(0)
}

fn cmd_position(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph_path = resolve_graph(a.graph.as_deref(), &caller)?;
    let want = clean_id(a.one("question").unwrap_or(""));
    let body = base::strip(a.one("text").unwrap_or("")).to_string();
    if body.is_empty() {
        return Err(Error::cli("position 문장이 비어 있습니다"));
    }
    let act = acting(&graph_path, &caller)?;
    let _lock = graph::lock_for(&graph_path)?;
    let mut g = load(&graph_path)?;
    g.ensure_clean()?;
    let id = g.resolve(&want).ok_or_else(|| Error::cli(format!("`{want}`가 그래프에 없습니다")))?.to_string();
    if g.records[&id].kind != "Question" {
        return Err(Error::cli(format!("`{id}`는 Question이 아닙니다 ({})", g.records[&id].kind)));
    }
    let at = a.option("--at").map(base::strip).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(base::today);
    let body_len = base::len(&body);
    let rec = g.records.get_mut(&id).unwrap();
    rec.positions.push(Dated { at: at.clone(), text: body });
    let count = rec.positions.len();
    let warns = validate_and_save(&mut g, &graph_path, &id, false, false)?;
    let after_hash = graph::file_fingerprint(&graph_path);
    log_write_nonfatal(&graph_path, &caller, act.as_ref(), &[id.clone()], after_hash.as_deref());
    say(&format!("position 추가함: `{id}` ({at}, 총 {count}건)"));
    if body_len > check::TEXT_MAX_CHARS {
        say(&format!("권고: `{id}` position이 {body_len}자입니다 ({}자 이하 권장, 핵심 결론을 첫 문장에 두세요 — 중복 추가 대신 다음 갱신부터 간결하게 쓰세요)", check::TEXT_MAX_CHARS));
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
    let overwrote_detail = {
        let rec = g.records.get_mut(&id).unwrap();
        let had_detail = rec.detail.as_deref().is_some_and(|d| !d.is_empty());
        let old_detail = rec.detail.clone();
        apply_record_options(rec, a, &graph_path)?;
        had_detail && a.option("--detail").is_some() && rec.detail != old_detail
    };
    let linked = attach_claim_evidence(&mut g, &id, a)?;
    let extra_ids: Vec<String> = linked.iter().map(|(w, _, _)| w.clone()).collect();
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
    log_write_nonfatal(&graph_path, &caller, act.as_ref(), &logged_ids, after_hash.as_deref());
    say(&format!("수정함: {kind} `{id}` [{status}]"));
    for (wid, out_num, dir) in &linked {
        say(&format!("근거 연결함: Work `{wid}` outcome #{out_num} → {dir} `{id}`"));
    }
    if overwrote_detail {
        say(&format!("참고: `{id}` 기존 detail을 덮어썼습니다 (보존 누적은 `--append-detail` 사용)"));
    }
    for w in &warns {
        say(&format!("권고: {w}"));
    }
    print_claim_bears_hint(&id, &warns);
    Ok(0)
}

fn cmd_check(a: &Args) -> Result<i32> {
    let caller = Caller::from_env();
    let graph = resolve_graph(a.graph.as_deref(), &caller)?;
    let g = load(&graph)?;
    let ids: Option<Vec<String>> = a.option("--ids").filter(|s| !s.is_empty())
        .map(|s| s.split(',').map(clean_id).filter(|i| !i.is_empty()).collect());
    let problems = check::check(&g, ids.as_deref());
    let warns = if ids.is_none() || a.flag("--all") { check::warnings(&g, ids.as_deref()) } else { Vec::new() };
    acting(&graph, &caller)?;
    for p in &problems {
        say(&p.to_string());
    }
    for line in check::render_warnings(&g, &warns, a.flag("--all")) {
        say(&line);
    }
    if ids.is_none() {
        let untitled = g.records.values().filter(|r| r.title.is_none()).count();
        if untitled > 0 {
            say(&format!("참고: title 없는 기록 {untitled}개 (rgraph set <id> --title \"…\"로 추가 가능)"));
        }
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
    let res = splice::splice(draft, a.many("fragments"), a.option("--expect-hash"))?;
    for line in res.lines {
        say(&line);
    }
    let real_graph = path_string(&base::realpath(Path::new(draft)));
    let caller = Caller::from_env();
    let act = sessions::active(&caller, false).ok().flatten().filter(|x| x.graph == real_graph);
    log_write_nonfatal(&real_graph, &caller, act.as_ref(), &res.touched_ids, res.after_hash.as_deref());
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
    let argv: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let a = parse_args(&argv);
    let code = match a.cmd {
        "hook" => cmd_hook(a.one("event").unwrap_or(""), a.option("--agent").and_then(Agent::parse)),
        cmd => {
            let ran = match cmd {
                "init" => cmd_init(&a),
                "on" => cmd_on(&a),
                "off" => cmd_off(),
                "rules" => cmd_rules(&a),
                "outline" => cmd_outline(&a),
                "scope" => cmd_scope(&a),
                "show" => cmd_show(&a),
                "where" => cmd_where(&a),
                "brief" => cmd_brief(&a),
                "add" => cmd_add(&a),
                "outcome" => cmd_outcome(&a),
                "position" => cmd_position(&a),
                "set" => cmd_set(&a),
                "check" => cmd_check(&a),
                "splice" => cmd_splice(&a),
                "setup" => cmd_setup(&a),
                _ => cmd_survey(&a),
            };
            ran.unwrap_or_else(|e| {
                eprintln!("rgraph: {e}");
                1
            })
        }
    };
    let _ = io::stdout().flush();
    exit(code)
}
