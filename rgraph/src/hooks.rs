//! Hook handlers for Claude Code, Codex and Antigravity.
//!
//! Because all graph writes go through `rgraph` write commands (validated immediately and logged
//! directly), only three lifecycle hooks remain: `session-start`, `prompt`, and `session-end`.
//! A conversation not in research mode costs one missing-file read and stays silent.

use crate::base::{self, Error, Result};
use crate::conv::{thread_from_env, Agent, Caller, Native};
use crate::graph::{self, load, Graph};
use crate::sessions::{self, Active, New, Session};
use crate::text::{cut, label, mode_context, rules_compact, size, HOOK_BUDGET};
use crate::where_cmd;
use indexmap::IndexSet;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const PROMPT_LINES: usize = 6;
const UPKEEP_LINES: usize = 3;
const UPKEEP_BUDGET: usize = 1200;
const CHANGES_BUDGET: usize = 2400;
const PULSE_BASE_TURNS: usize = 5;
const PULSE_BASE_HOURS: f64 = 6.0;
const AGY_SYNTAX_REFRESH_HOURS: f64 = 2.0;
const AGY_SYNTAX_REFRESH_TURNS: usize = 15;
const AGY_RULES_REFRESH_HOURS: f64 = 8.0;
const AGY_AUTONOMOUS_MINS: f64 = 20.0;
const AGY_NEW_TURN_MINS: f64 = 1.0;

pub const EVENTS: [&str; 3] = ["session-start", "prompt", "session-end"];

#[derive(Clone, Copy, PartialEq)]
enum Source {
    New,
    Resume,
    Compact,
}

enum Event {
    Start(Source),
    Prompt { input: Option<String>, invocation_num: Option<u64> },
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
    let invocation_num = o.get("invocationNum").and_then(Value::as_u64);
    let event = match name {
        "session-start" => Event::Start(match text("source").as_deref() {
            Some("resume") => Source::Resume,
            Some("compact") => Source::Compact,
            _ => Source::New,
        }),
        "prompt" => Event::Prompt { input, invocation_num },
        _ => Event::End,
    };
    let native = id.and_then(|id| Native::new(agent, &id));
    let workspaces = o.get("workspacePaths").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let mut roots: Vec<PathBuf> = text("cwd").into_iter().chain(workspaces.map(str::to_string)).map(PathBuf::from).collect();
    roots.dedup();
    if roots.len()>1 && text("cwd").is_some(){
        if roots[0].ancestors().any(|p|p.join(".git").exists()) || !crate::graph::find_under(&roots[0]).is_empty(){
            roots.truncate(1);
        } else { roots.remove(0); }
    }
    if let Some(p)=roots.first(){crate::workspace::client(&base::realpath(p));}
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
    let questions_read = || -> Vec<String> {
        let read: IndexSet<String> = s.ids("read").iter().filter_map(|i| g.resolve(i)).map(str::to_string).collect();
        read.into_iter().filter(|i| g.home(i) == Some(i.as_str())).collect()
    };
    let for_mode = if !f.active.is_empty() {
        f.active
    } else if !f.touched.is_empty() {
        f.touched.clone()
    } else {
        questions_read()
    };
    let for_changes = if !f.touched.is_empty() { f.touched } else { questions_read() };
    (for_mode, for_changes)
}

fn mode(a: &Active, rgraph: &str) -> Result<String> {
    let g = load(&a.graph)?;
    Ok(mode_with_budget(a, &g, rgraph, HOOK_BUDGET))
}

fn mode_with_budget(a: &Active, g: &Graph, rgraph: &str, budget: usize) -> String {
    if let Some(guard) = crate::text::integrity_guard(g) { return guard; }
    let (qs, _) = touched(g, &a.session);
    let others = where_cmd::active_other_sessions(g, Some(&a.session.key), &qs);
    mode_context(g, rgraph, &a.session.key.short(), &qs, &others, budget)
}

fn active(h: &Hook, reopen: bool) -> Result<Option<Active>> {
    sessions::active(&h.caller, reopen)
}

fn start(h: &Hook, source: Source, rgraph: &str) -> Result<Option<String>> {
    let Some(a) = active(h, source == Source::Resume)? else { return Ok(None) };
    if !a.newcomer && source == Source::New {
        return Ok(None);
    }
    let seen = a.session.events.iter().rev().find(|e|e.e=="seen").and_then(|e|e.checkout.as_deref());
    if let Some(warning) = crate::workspace::code_warning(&a.graph, seen) {
        let g = load(&a.graph)?;
        let body = mode_with_budget(&a, &g, rgraph, HOOK_BUDGET.saturating_sub(size(warning)+1));
        return Ok(Some(format!("{warning}\n{body}")));
    }
    // A prompt from this same native session on this exact snapshot is the only
    // fast path. Unknown history, agent changes and compact always restore fully.
    if source == Source::Resume && !a.newcomer {
        let g = load(&a.graph)?;
        if let Some(guard) = crate::text::integrity_guard(&g) { return Ok(Some(guard)); }
        let last = a.session.events.iter().rev().find(|e| {
            !matches!(e.e.as_str(), "nudge" | "ended" | "read")
                && !(e.e == "joined" && e.native == h.caller.native)
        });
        if last.is_some_and(|e| e.e=="seen" && e.native.is_some() && e.native == h.caller.native && e.hash.as_ref()==Some(&g.fingerprint) && base::minutes_since(Some(&e.t)) < 30.0) {
            if let Some(id) = where_cmd::session_focus(&g,&a.session).active.first() {
                let brief = format!("연구 모드 유지 · `{id}` · 그래프 변경 없음. 맥락이 부족하면 `{rgraph} rules`, `{rgraph} scope {id}`\n{}",crate::text::continuity(&g,id).join("\n"));
                if brief.len() <= 1500 { return Ok(Some(brief)); }
            }
        }
        return Ok(Some(mode_with_budget(&a,&g,rgraph,HOOK_BUDGET)));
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
                    lines.push(format!("- 다른 대화 {}가 `{}`를 고쳤습니다: {}", other.key.short(), cut(&r.id, 60), cut(&r.text, 90)));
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
    let total = lines.len();
    if total == 0 {
        return lines;
    }
    let mut kept: Vec<String> = lines.into_iter().take(PROMPT_LINES).collect();
    let footer_for = |shown: usize| -> Option<String> {
        let omitted = total.saturating_sub(shown);
        (omitted > 0).then(|| format!("- … {omitted}건 더 — rgraph show <id>"))
    };
    let rendered_bytes = |items: &[String]| -> usize {
        let body: usize = items.iter().map(|s| size(s)).sum::<usize>() + items.len().saturating_sub(1);
        match footer_for(items.len()) {
            Some(f) => if items.is_empty() { size(&f) } else { body + 1 + size(&f) },
            None => body,
        }
    };
    while kept.len() > 1 && rendered_bytes(&kept) > CHANGES_BUDGET {
        kept.pop();
    }
    if let Some(note) = footer_for(kept.len()) {
        if kept.is_empty() || rendered_bytes(&kept) <= CHANGES_BUDGET {
            kept.push(note);
        } else if kept.len() == 1 && size(&note) <= CHANGES_BUDGET {
            // Even 1 ultra-long line + footer exceeds budget: keep the accurate summary count.
            kept.clear();
            kept.push(footer_for(0).unwrap());
        }
    }
    kept
}

/// Write-gap reminder pulse (with exponential backoff), lightweight Antigravity CLI syntax refresh
/// (every ~2h or 15 turns, preventing post-compaction flag amnesia without 9 KB map spam), and
/// periodic full rules+map refresh (every 8h). Never fires on newcomer or mode-off turns.
/// Returns `(message, is_gap, is_rules, is_syntax)`.
fn maybe_pulse(a: &Active, g: &Graph, agent: Agent, rgraph: &str, max_budget: usize) -> Option<(String, bool, bool, bool)> {
    let gap = a.session.write_gap();
    let seen_since_write = gap.seen_since_write + 1;
    let seen_since_nudge = gap.seen_since_nudge + 1;
    let hours_since_write = base::minutes_since(gap.last_write_or_on_t) / 60.0;
    let hours_since_nudge = base::minutes_since(gap.last_nudge_or_write_t) / 60.0;
    let shift = gap.nudges_since_write.min(2);
    let turn_due = seen_since_nudge >= (PULSE_BASE_TURNS << shift);
    let hour_due = hours_since_nudge.is_finite() && hours_since_nudge >= PULSE_BASE_HOURS * ((1usize << shift) as f64);
    let gap_due = turn_due || hour_due;

    let agy_rules_due = agent == Agent::Antigravity && {
        let hrs = base::minutes_since(gap.last_rules_t) / 60.0;
        hrs.is_finite() && hrs >= AGY_RULES_REFRESH_HOURS
    };
    let agy_syntax_due = agent == Agent::Antigravity && !agy_rules_due && {
        let hrs = base::minutes_since(gap.last_syntax_t) / 60.0;
        (hrs.is_finite() && hrs >= AGY_SYNTAX_REFRESH_HOURS)
            || gap.seen_since_syntax + 1 >= AGY_SYNTAX_REFRESH_TURNS
    };

    if !gap_due && !agy_rules_due && !agy_syntax_due {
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
    let mut running_no_out: Vec<String> = Vec::new();
    for wid in a.session.ids("write") {
        if g.get(&wid).is_some_and(|r| r.kind == "Work" && r.status == "running" && r.outcomes.is_empty()) {
            running_no_out.push(wid);
        }
    }
    let mut status_bits = Vec::new();
    if !running_no_out.is_empty() {
        let shown: Vec<String> = running_no_out.iter().take(3).map(|id| format!("`{id}`")).collect();
        let extra = running_no_out.len().saturating_sub(shown.len());
        let tail = if extra > 0 { format!(" 외 {extra}건") } else { String::new() };
        status_bits.push(format!("진행 중 작업(결과 없음) {}건 ({}{tail})", running_no_out.len(), shown.join(", ")));
    }
    let status_line = if status_bits.is_empty() {
        String::new()
    } else {
        format!("\n현재 상태: {}", status_bits.join(" · "))
    };
    let gap_action = format!(
        "새 실험·결과·판단·결정이 생겼으면 {rgraph} CLI(`add work` · `outcome` · `position` · `add decision` · `apply`)로 기록하고, 단순 탐색·질문이면 무시하세요 (전체 규칙: {rgraph} rules)."
    );

    if agy_rules_due {
        let mut header = format!(
            "연구 모드 주기 갱신 ({focus_label}, 대화 {}): 마지막 그래프 기록 이후 {seen_since_write}턴{hrs_str} 경과.{status_line}",
            a.session.key.short()
        );
        if gap_due {
            header.push('\n');
            header.push_str(&gap_action);
        }
        let avail = max_budget.saturating_sub(size(&header) + 2);
        let rules_only = rules_compact(rgraph, &a.graph, primary_id, &a.session.key.short());
        let body = if avail >= size(&rules_only) + 900 {
            mode_with_budget(a, g, rgraph, avail)
        } else {
            rules_only
        };
        return Some((format!("{header}\n\n{body}"), gap_due, true, false));
    }

    if agy_syntax_due {
        let cheat = "- 읽기: `CLI scope <질문>` · `CLI find <키워드>` · `CLI show <id>` · 전체 `CLI brief`\n\
             - 쓰기(`&&` 연결): `CLI add <question|claim|work|decision> <id> --title \"…\" --text \"…\" --under <질문>` (Work는 `--need`·`--expect`·`--uses <앞 기록>`) · `CLI outcome <work> \"…\" [--supports C] [--weakens C] [--done]` · `CLI position <질문> \"…\"` (`--hold`, 수정 `--amend <번호> \"…\"`) · `CLI set <id> [--status S] [--rm-ref P]` · 일괄 `CLI apply --schema`";
        let msg = if gap_due {
            format!(
                "연구 모드 켜짐 · CLI 문법 리마인드 ({focus_label}, 대화 {}): 마지막 그래프 기록 이후 {seen_since_write}턴{hrs_str} 경과.{status_line}\n\
                 새 실험·결과·판단·결정이 생겼으면 `CLI={rgraph}`(그래프 `{}`)로 기록하고, 단순 탐색·질문이면 무시하세요.\n{cheat}",
                a.session.key.short(),
                a.graph
            )
        } else {
            format!(
                "연구 CLI 문법 리마인드 ({focus_label}, 대화 {}): `CLI={rgraph}` (그래프 `{}`){status_line}\n{cheat}",
                a.session.key.short(),
                a.graph
            )
        };
        return Some((msg, gap_due, false, true));
    }

    let msg = format!(
        "연구 모드 켜짐 ({focus_label}, 대화 {}): 마지막 그래프 기록 이후 {seen_since_write}턴{hrs_str} 경과.{status_line}\n{gap_action}",
        a.session.key.short()
    );
    Some((msg, true, false, false))
}

/// Results this conversation recorded that no position has taken in. Told on turns 1, 2, 4, 8, …
/// after the last write, so an ignored notice does not pile up in the conversation.
fn upkeep(a: &Active, g: &Graph, rgraph: &str) -> Option<String> {
    if !(a.session.write_gap().seen_since_write + 1).is_power_of_two() {
        return None;
    }
    let written: IndexSet<String> = a.session.ids("write").into_iter().collect();
    let results: HashSet<&str> = a.session.events.iter().filter(|e| !e.maintenance).flat_map(|e| &e.outcomes).map(String::as_str).collect();
    let homes: IndexSet<&str> =
        written.iter().filter(|id| g.get(id).is_some_and(|r| r.kind == "Work")).filter_map(|id| g.home(id)).collect();
    let due: Vec<String> = homes
        .into_iter()
        .filter_map(|qid| g.get(qid).filter(|q| q.status == "open"))
        .filter_map(|q| {
            let mut own = g.unreviewed_direct_outcomes(q);
            own.retain(|(w, i, o)| results.contains(format!("{}@{}", o.qualified_ref(&w.id, *i), graph::outcome_hash(o)).as_str()));
            let notice = where_cmd::unreviewed_notice(q, &own)?;
            let unlinked = own.iter().filter(|(_, _, o)| o.bears.is_empty()).count();
            Some(if unlinked > 0 { format!("{notice} (주장에 연결 안 된 결과 {unlinked}개)") } else { notice })
        })
        .collect();
    if due.is_empty() {
        return None;
    }
    let render = |shown: usize| {
        let mut lines = vec![format!("이 대화가 기록한 결과를 입장에 반영하세요 (사용자에게 묻지 않음, `CLI={rgraph}`):")];
        lines.extend(due.iter().take(shown).map(|d| format!("- {}", d.replace("`rgraph ", "`CLI "))));
        if due.len() > shown {
            lines.push(format!("- … 질문 {}개 더 (처리하면 이어서 알립니다)", due.len() - shown));
        }
        lines.join("\n")
    };
    (1..=due.len().min(UPKEEP_LINES)).rev().map(render).find(|t| size(t) <= UPKEEP_BUDGET).or_else(|| {
        let msg = format!("미검토 결과가 있는 질문 {}개 — rgraph where --json --compact 후 scope로 결과를 확인하고 검토한 항목만 --covers로 반영하세요.", due.len());
        Some(msg)
    })
}

fn prompt(h: &Hook, input: Option<&str>, invocation_num: Option<u64>, rgraph: &str) -> Result<Option<String>> {
    let Some(a) = active(h, false)? else { return Ok(None) };
    let mut hash = None;
    if h.agent == Agent::Antigravity {
        let digest = base::sha1_hex(input.unwrap_or("").as_bytes())[..12].to_string();
        if !a.newcomer && a.session.seen_input() == Some(digest.as_str()) {
            // In autonomous research loops (background task/subagent completions), Antigravity wakes up
            // repeatedly with the same `lastUserInput`. Allow re-evaluation when >= 20 min elapsed
            // or a fresh turn (`invocationNum == 1`) arrives >= 1 min after the previous `seen`.
            let mins = base::minutes_since(a.session.last_seen_t());
            let autonomous_cycle = mins.is_finite()
                && (mins >= AGY_AUTONOMOUS_MINS || (invocation_num == Some(1) && mins >= AGY_NEW_TURN_MINS));
            if !autonomous_cycle {
                return Ok(None);
            }
        }
        hash = Some(digest);
    }

    let g = load(&a.graph)?;
    let cur_hash = Some(g.fingerprint.as_str());
    if let Some(guard) = crate::text::integrity_guard(&g) { return Ok(Some(guard)); }
    let lines = changes(&a, &g, cur_hash);
    let changes_block = (!lines.is_empty()).then(|| format!("지난 턴 이후 이 대화의 범위에서 바뀐 기록:\n{}", lines.join("\n")));
    let upkeep_block = if a.newcomer { None } else { upkeep(&a, &g, rgraph) };
    let pending = crate::workspace::pending_notice(&a.graph).filter(|_|a.newcomer || a.session.last_seen_t().is_none());
    let blocks: Vec<String> = [pending, changes_block, upkeep_block].into_iter().flatten().collect();
    let reserved: usize = blocks.iter().map(|b| size(b) + 2).sum();

    let mut parts = Vec::new();
    let mut nudge_flags: Option<(bool, bool, bool)> = None;
    if a.newcomer {
        parts.push(mode_with_budget(&a, &g, rgraph, HOOK_BUDGET.saturating_sub(reserved)));
    } else {
        if let Some((pulse_msg, is_gap, is_rules, is_syntax)) = maybe_pulse(&a, &g, h.agent, rgraph, HOOK_BUDGET.saturating_sub(reserved)) {
            if size(&pulse_msg) + reserved <= HOOK_BUDGET {
                parts.push(pulse_msg);
                nudge_flags = Some((is_gap, is_rules, is_syntax));
            }
        }
    }
    for block in blocks {
        let cur = parts.iter().map(|p| size(p)).sum::<usize>() + parts.len().saturating_sub(1) * 2;
        if cur + size(&block) + if parts.is_empty() { 0 } else { 2 } <= HOOK_BUDGET {
            parts.push(block);
        }
    }
    let _ = sessions::append(&a.graph, &a.session.key, New::Seen { checkout: crate::workspace::checkout(&a.graph), owner: h.caller.native.as_ref(), input: hash.as_deref(), hash: cur_hash });
    if let Some((is_gap, is_rules, is_syntax)) = nudge_flags {
        let _ = sessions::append(&a.graph, &a.session.key, New::Nudge { gap: is_gap, rules: is_rules, syntax: is_syntax });
    }
    let joined = (!parts.is_empty()).then(|| parts.join("\n\n"));
    Ok(joined.map(|t| {
        if size(&t) <= HOOK_BUDGET {
            t
        } else {
            let bytes = t.as_bytes();
            let end = HOOK_BUDGET.min(bytes.len());
            match std::str::from_utf8(&bytes[..end]) {
                Ok(s) => s.to_string(),
                Err(e) => t[..e.valid_up_to()].to_string(),
            }
        }
    }))
}

fn end(h: &Hook) -> Result<Option<String>> {
    let Some(found) = sessions::find(&h.caller) else { return Ok(None) };
    let s = sessions::load_session(&found.graph, &found.key);
    if s.on() && h.caller.native.is_some() && s.current() == h.caller.native {
        let _ = sessions::append(&found.graph, &found.key, New::Ended);
    }
    Ok(None)
}

pub fn run(name: &str, agent: Option<Agent>, stdin: &str, rgraph: &str) -> Result<Option<String>> {
    let h = parse_hook(name, agent, stdin)?;
    let text = match &h.event {
        Event::Start(source) => start(&h, *source, rgraph)?,
        Event::Prompt { input, invocation_num } => prompt(&h, input.as_deref(), *invocation_num, rgraph)?,
        Event::End => end(&h)?,
    };
    Ok(render(&h, text))
}
