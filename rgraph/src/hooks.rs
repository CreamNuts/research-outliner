//! Hook handlers for Claude Code, Codex and Antigravity.
//!
//! Because all graph writes go through `rgraph` write commands (validated immediately and logged
//! directly), only three lifecycle hooks remain: `session-start`, `prompt`, and `session-end`.
//! A conversation not in research mode costs one missing-file read and stays silent.

use crate::base::{self, Error, Result};
use crate::conv::{thread_from_env, Agent, Caller, Native};
use crate::graph::{self, load, Graph};
use crate::sessions::{self, Active, New, Session};
use crate::text::{cut, label, mode_context, rules, size, HOOK_BUDGET};
use crate::where_cmd;
use indexmap::IndexSet;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const PROMPT_LINES: usize = 6;
const PULSE_BASE_TURNS: usize = 5;
const PULSE_BASE_HOURS: f64 = 6.0;
const AGY_RULES_REFRESH_HOURS: f64 = 24.0;

pub const EVENTS: [&str; 3] = ["session-start", "prompt", "session-end"];

#[derive(Clone, Copy, PartialEq)]
enum Source {
    New,
    Resume,
    Compact,
}

enum Event {
    Start(Source),
    Prompt { input: Option<String> },
    End,
}

struct Hook {
    agent: Agent,
    event: Event,
    caller: Caller,
}

fn parse_hook(name: &str, agent: Option<Agent>, stdin: &str) -> Result<Hook> {
    let payload: Value = if base::strip(stdin).is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(stdin).map_err(|e| Error { kind: "JSONDecodeError", msg: e.to_string() })?
    };
    let empty = Map::new();
    let o = payload.as_object().unwrap_or(&empty);
    let text = |k: &str| o.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let (agent, id, input) = if agent == Some(Agent::Antigravity) {
        (Agent::Antigravity, text("conversationId"), o.get("lastUserInput").and_then(Value::as_str).map(str::to_string))
    } else {
        let transcript = text("transcript_path");
        let rollout = transcript.as_deref().is_some_and(|t| base::file_name(Path::new(t)).starts_with("rollout-"));
        let codex = o.contains_key("turn_id") || rollout || std::env::var_os("PLUGIN_ROOT").is_some();
        (if codex { Agent::Codex } else { Agent::Claude }, text("session_id"), text("prompt"))
    };
    let event = match name {
        "session-start" => Event::Start(match text("source").as_deref() {
            Some("resume") => Source::Resume,
            Some("compact") => Source::Compact,
            _ => Source::New,
        }),
        "prompt" => Event::Prompt { input },
        _ => Event::End,
    };
    let native = id.and_then(|id| Native::new(agent, &id));
    let workspaces = o.get("workspacePaths").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let mut roots: Vec<PathBuf> = text("cwd").into_iter().chain(workspaces.map(str::to_string)).map(PathBuf::from).collect();
    roots.dedup();
    if roots.is_empty() {
        roots.push(base::cwd());
    }
    Ok(Hook { agent, event, caller: Caller { thread: thread_from_env(), native, roots } })
}

fn render(h: &Hook, text: Option<String>) -> Option<String> {
    if h.agent == Agent::Antigravity {
        return Some(match (&h.event, text) {
            (Event::Start(_) | Event::Prompt { .. }, Some(t)) => base::dumps(&json!({"injectSteps": [{"systemMessage": {"systemMessage": t}}]}), false),
            _ => "{}".to_string(),
        });
    }
    let name = match h.event {
        Event::Start(_) => "SessionStart",
        Event::Prompt { .. } => "UserPromptSubmit",
        Event::End => "SessionEnd",
    };
    text.map(|t| base::dumps(&json!({"hookSpecificOutput": {"hookEventName": name, "additionalContext": t}}), false))
}

pub fn on_error(agent: Option<Agent>) -> Option<&'static str> {
    (agent == Some(Agent::Antigravity)).then_some("{}")
}

/// Questions this conversation works under (using the unified timeline & rollup filter in
/// `where_cmd::session_focus`), falling back to `read` only when nothing was targeted/written.
fn touched(g: &Graph, s: &Session) -> (Vec<String>, Vec<String>) {
    let f = where_cmd::session_focus(g, s);
    let read_fallback = || -> Vec<String> {
        let mut out: IndexSet<String> = IndexSet::new();
        for i in s.ids("read").into_iter().filter(|i| !i.is_empty()) {
            if let Some(h) = g.home(&i) {
                out.insert(h.to_string());
            }
        }
        out.into_iter().collect()
    };
    let for_mode = if !f.active.is_empty() {
        f.active
    } else if !f.touched.is_empty() {
        f.touched.clone()
    } else {
        read_fallback()
    };
    let for_changes = if !f.touched.is_empty() { f.touched } else { read_fallback() };
    (for_mode, for_changes)
}

fn mode(a: &Active, rgraph: &str) -> Result<String> {
    let g = load(&a.graph)?;
    let (qs, _) = touched(&g, &a.session);
    Ok(mode_context(&g, rgraph, &a.session.key.short(), &qs, HOOK_BUDGET))
}

fn mode_with_budget(a: &Active, g: &Graph, rgraph: &str, budget: usize) -> String {
    let (qs, _) = touched(g, &a.session);
    mode_context(g, rgraph, &a.session.key.short(), &qs, budget)
}

fn active(h: &Hook, reopen: bool) -> Result<Option<Active>> {
    sessions::active(&h.caller, reopen)
}

fn start(h: &Hook, source: Source, rgraph: &str) -> Result<Option<String>> {
    let Some(a) = active(h, source == Source::Resume)? else { return Ok(None) };
    if !a.newcomer && source == Source::New {
        return Ok(None);
    }
    mode(&a, rgraph).map(Some)
}

/// One line per record another conversation wrote, since this one last looked, in its scope
/// (including records that `uses`, are used by, or `bears` on Claims in this conversation's scope),
/// plus a 1-line external-drift notice when `graph.jsonl` changed outside any tracked session write
/// (e.g., `git pull`, draft switch, or keyless CLI edit).
fn changes(a: &Active, g: &Graph, cur_hash: Option<&str>) -> Vec<String> {
    let since = a.session.since().unwrap_or("").to_string();
    let (_, mine) = touched(g, &a.session);
    let mut scope: HashSet<String> = mine.iter().cloned().collect();
    for q in &mine {
        scope.extend(g.descendants(q));
    }
    let others: Vec<Session> = sessions::all_sessions(&a.graph)
        .into_iter()
        .filter(|s| s.key != a.session.key)
        .collect();
    let mut lines = Vec::new();
    for other in &others {
        let mut ids: IndexSet<&str> = IndexSet::new();
        for e in other.events.iter().filter(|e| e.e == "write" && e.t.as_str() >= since.as_str()) {
            ids.extend(e.ids.iter().map(String::as_str));
        }
        for i in ids {
            if let Some(r) = g.get(i) {
                let bears_in_scope = r
                    .outcomes
                    .iter()
                    .flat_map(|o| o.bears.iter())
                    .any(|b| g.home(&b.claim).is_some_and(|h| scope.contains(h)));
                let in_scope = g.home(&r.id).is_some_and(|h| scope.contains(h))
                    || r.uses.iter().any(|u| g.home(u).is_some_and(|h| scope.contains(h)))
                    || g.used_by(&r.id).iter().any(|u| g.home(&u.id).is_some_and(|h| scope.contains(h)))
                    || bears_in_scope;
                if in_scope {
                    lines.push(format!("- 다른 대화 {}가 `{}`를 고쳤습니다: {}", other.key.short(), r.id, cut(&r.text, 90)));
                }
            }
        }
    }
    // External content drift check: only alert when a baseline hash exists AND no session's write
    // explains the current file fingerprint (avoids false positives on out-of-scope CLI writes).
    if let (Some(cur), Some(prev)) = (cur_hash, a.session.last_graph_hash()) {
        if cur != prev {
            let explained = a.session.has_write_hash(cur) || others.iter().any(|o| o.has_write_hash(cur));
            if !explained {
                lines.push("- 외부에서 graph.jsonl이 변경되었습니다 — rgraph outline 또는 rgraph scope로 최신 상태를 확인하세요.".to_string());
            }
        }
    }
    if lines.len() > PROMPT_LINES {
        let more = lines.len() - PROMPT_LINES;
        lines.truncate(PROMPT_LINES);
        lines.push(format!("- … {more}건 더 — rgraph show <id>"));
    }
    lines
}

/// Write-gap reminder pulse (with exponential backoff) and periodic rules refresh for Antigravity
/// (which has no `SessionStart(compact)` event). Never fires on newcomer turns or mode-off turns.
fn maybe_pulse(a: &Active, g: &Graph, agent: Agent, rgraph: &str) -> Option<(String, bool)> {
    let gap = a.session.write_gap();
    let seen_since_write = gap.seen_since_write + 1;
    let seen_since_nudge = gap.seen_since_nudge + 1;
    let hours_since_write = base::minutes_since(gap.last_write_or_on_t) / 60.0;
    let hours_since_nudge = base::minutes_since(gap.last_nudge_or_write_t) / 60.0;
    let shift = gap.nudges_since_write.min(2);
    let turn_due = seen_since_nudge >= (PULSE_BASE_TURNS << shift);
    let hour_due = hours_since_nudge.is_finite() && hours_since_nudge >= PULSE_BASE_HOURS * ((1usize << shift) as f64);

    let agy_rules_due = agent == Agent::Antigravity && {
        let hrs = base::minutes_since(gap.last_rules_t) / 60.0;
        hrs.is_finite() && hrs >= AGY_RULES_REFRESH_HOURS
    };

    if !turn_due && !hour_due && !agy_rules_due {
        return None;
    }

    let focus = where_cmd::session_focus(g, &a.session);
    let primary_id = focus.active.first().map(String::as_str).or_else(|| a.session.question());
    let focus_label = match primary_id.and_then(|id| g.get(id)) {
        Some(q) => format!("초점 {}", label(q)),
        None => match primary_id {
            Some(id) => format!("초점 `{id}`"),
            None => "초점 미지정".to_string(),
        },
    };
    let hrs_str = if hours_since_write.is_finite() && hours_since_write >= 1.0 {
        format!("·약 {}시간", hours_since_write.floor() as i64)
    } else {
        String::new()
    };

    // Concise status summary from touched branches (status content only — never a trigger).
    let mut running_no_out = 0usize;
    let mut stale_open = 0usize;
    for qid in &focus.touched {
        if let Some(q) = g.get(qid).filter(|r| r.kind == "Question" && r.status == "open") {
            if q.positions.is_empty() || g.stale_date(q).is_some() {
                stale_open += 1;
            }
        }
    }
    for wid in a.session.ids("write") {
        if g.get(&wid).is_some_and(|r| r.kind == "Work" && r.status == "running" && r.outcomes.is_empty()) {
            running_no_out += 1;
        }
    }
    let mut status_bits = Vec::new();
    if running_no_out > 0 {
        status_bits.push(format!("진행 중 작업(결과 없음) {running_no_out}건"));
    }
    if stale_open > 0 {
        status_bits.push(format!("입장 갱신 필요 {stale_open}건"));
    }
    let status_line = if status_bits.is_empty() {
        String::new()
    } else {
        format!("\n현재 상태: {}", status_bits.join(" · "))
    };

    if agy_rules_due {
        let header = format!(
            "연구 모드 주기 갱신 ({focus_label}, 대화 {}): 마지막 그래프 기록 이후 {seen_since_write}턴{hrs_str} 경과.{status_line}",
            a.session.key.short()
        );
        let body = rules(rgraph, &a.graph, primary_id, &a.session.key.short());
        return Some((format!("{header}\n\n{body}"), true));
    }

    let msg = format!(
        "연구 모드 켜짐 ({focus_label}, 대화 {}): 마지막 그래프 기록 이후 {seen_since_write}턴{hrs_str} 경과.{status_line}\n새 실험 결과·판단·결정이 생겼으면 {rgraph} CLI로 기록하고, 단순 탐색·질문이면 무시하세요 (전체 규칙: {rgraph} rules).",
        a.session.key.short()
    );
    Some((msg, false))
}

fn prompt(h: &Hook, input: Option<&str>, rgraph: &str) -> Result<Option<String>> {
    let Some(a) = active(h, false)? else { return Ok(None) };
    let mut hash = None;
    if h.agent == Agent::Antigravity {
        let digest = base::sha1_hex(input.unwrap_or("").as_bytes())[..12].to_string();
        if a.session.seen_input() == Some(digest.as_str()) {
            if a.newcomer {
                return mode(&a, rgraph).map(Some);
            }
            return Ok(None);
        }
        hash = Some(digest);
    }

    let cur_hash = graph::file_fingerprint(&a.graph);
    let g = load(&a.graph)?;
    let lines = changes(&a, &g, cur_hash.as_deref());
    let changes_block = (!lines.is_empty()).then(|| format!("지난 턴 이후 이 대화의 범위에서 바뀐 기록:\n{}", lines.join("\n")));
    let changes_bytes = changes_block.as_deref().map_or(0, size);

    let mut parts = Vec::new();
    let mut nudge_rules: Option<bool> = None;
    if a.newcomer {
        let mode_budget = HOOK_BUDGET.saturating_sub(changes_bytes + if changes_bytes > 0 { 8 } else { 0 }).max(1200);
        parts.push(mode_with_budget(&a, &g, rgraph, mode_budget));
    } else if let Some((pulse_msg, is_rules)) = maybe_pulse(&a, &g, h.agent, rgraph) {
        if size(&pulse_msg) + changes_bytes + 8 <= HOOK_BUDGET {
            parts.push(pulse_msg);
            nudge_rules = Some(is_rules);
        }
    }
    if let Some(cb) = changes_block {
        parts.push(cb);
    }
    sessions::append(&a.graph, &a.session.key, New::Seen { input: hash.as_deref(), hash: cur_hash.as_deref() })?;
    if let Some(is_rules) = nudge_rules {
        let _ = sessions::append(&a.graph, &a.session.key, New::Nudge { rules: is_rules });
    }
    Ok((!parts.is_empty()).then(|| parts.join("\n\n")))
}

fn end(h: &Hook) -> Result<Option<String>> {
    let Some(found) = sessions::find(&h.caller) else { return Ok(None) };
    let s = sessions::load_session(&found.graph, &found.key);
    if s.on() && h.caller.native.is_some() && s.current() == h.caller.native {
        sessions::append(&found.graph, &found.key, New::Ended)?;
    }
    Ok(None)
}

pub fn run(name: &str, agent: Option<Agent>, stdin: &str, rgraph: &str) -> Result<Option<String>> {
    let h = parse_hook(name, agent, stdin)?;
    let text = match &h.event {
        Event::Start(source) => start(&h, *source, rgraph)?,
        Event::Prompt { input } => prompt(&h, input.as_deref(), rgraph)?,
        Event::End => end(&h)?,
    };
    Ok(render(&h, text))
}
