//! `rgraph where [--json]`: the current session's compass in the project graph.
//!
//! Used directly by the user/agent or as the structured input for `research-where` and
//! `research-explain`. Also provides `session_focus`, the single source of truth shared with
//! `hooks.rs` for determining a conversation's active focus and touched branches.
//!
//! Focus follows the conversation's real timeline (`on` + `write` newest-first), filtering out
//! pure ancestor rollup `position` writes so wrapping up a deep branch never hijacks `focus[0]`
//! to the root. Detailed `focus[]` cards are capped to at most 2 and the serialized JSON obeys
//! `WHERE_JSON_BUDGET` so long-running multi-day threads never overflow tool output limits.

use crate::base;
use crate::conv::Key;
use crate::graph::{Graph, Outcome, Record, KINDS};
use crate::sessions::{self, Session};
use crate::text::{cut, first_sentence, label, size};
use indexmap::IndexSet;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

const WHERE_JSON_BUDGET: usize = 20_000;
const WHERE_COMPACT_BUDGET: usize = 11_000;
const OTHER_SESSION_ACTIVE_HOURS: f64 = 48.0;
const FOCUS_DETAIL_CAP: usize = 2;
const MILESTONE_DONE_CAP: usize = 4;
const MILESTONE_RUNNING_CAP: usize = 4;
const MILESTONE_PLANNED_CAP: usize = 4;
const FOCUS_WORK_CAP: usize = 4;
const FOCUS_OUTCOME_CAP: usize = 3;
const KEY_CLAIMS_CAP: usize = 8;
const PENDING_CAP: usize = 8;
const ROOT_CHILDREN_CAP: usize = 8;
const SIBLINGS_CAP: usize = 6;
const SESSION_WRITES_CAP: usize = 8;

/// Unified focus/touch summary for one conversation, shared by `where` and `hooks`.
pub struct Focus {
    /// Active focus questions (newest real activity first). Open questions only, except when the
    /// very latest event was an explicit `on <non-open-q>`.
    pub active: Vec<String>,
    /// All non-rollup questions touched via `on` or `write` (newest first), including closed ones.
    /// Used for `hooks::changes`, `overlap`, `wrap`, `touched_questions`, and `browsed` exclusion.
    pub touched: Vec<String>,
    /// Every question touched including pure ancestor rollups (for `browsed` exclusion).
    pub all_homes: HashSet<String>,
}

/// Computes a conversation's focus and touched branches from its chronological event log.
///
/// Rules:
/// 1. Walk `on` (with a question/record target, normalized via `g.home`) and `write` events from
///    newest to oldest, keeping each question at its most recent touch.
/// 2. Pure ancestor rollups — a Question that was ONLY ever touched as itself (`r.kind == "Question"`)
///    and has a strict descendant in the touched set — are dropped from `touched`/`active` so
///    wrap-up `position` rollups to parent/root never hijack `focus[0]` or notification scope.
///    Writing a direct Work/Claim/Decision under the root or explicitly calling `on <root>` is
///    NOT a rollup and stays at the front.
/// 3. `active` keeps `open` questions from `touched` (plus an explicitly `on`-targeted non-open
///    question when it is the very newest touch).
pub fn session_focus(g: &Graph, s: &Session) -> Focus {
    // Pass 1: collect every home question touched in this session (needed to detect ancestor rollups).
    let mut all_homes: HashSet<String> = HashSet::new();
    for e in &s.events {
        match e.e.as_str() {
            "write" => {
                for id in e.ids.iter().filter(|i| !i.is_empty()) {
                    if let Some(h) = g.get(id).and_then(|r| g.home(&r.id)) {
                        all_homes.insert(h.to_string());
                    }
                }
            }
            "on" => {
                if let Some(h) = e.question.as_deref().filter(|s| !s.is_empty()).and_then(|q| g.home(q)) {
                    all_homes.insert(h.to_string());
                }
            }
            _ => {}
        }
    }

    // Pass 2: walk newest-first; skip individual self-Question writes on any strict ancestor of
    // another touched question (wrap-up `position` rollups), while keeping real non-Question writes
    // and explicit `on` events at their exact chronological position.
    let mut touched: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut latest_explicit_on: Option<String> = None;
    let mut first_real_event = false;

    for e in s.events.iter().rev() {
        match e.e.as_str() {
            "write" => {
                for id in e.ids.iter().rev().filter(|i| !i.is_empty()) {
                    let Some(r) = g.get(id) else { continue };
                    let Some(h) = g.home(&r.id) else { continue };
                    let is_self_q = r.kind == "Question" && r.id == h;
                    if is_self_q && g.descendants(h).iter().any(|d| all_homes.contains(d)) {
                        continue; // ancestor wrap-up rollup: do not bump above child work
                    }
                    if !first_real_event {
                        first_real_event = true;
                    }
                    if seen.insert(h.to_string()) {
                        touched.push(h.to_string());
                    }
                }
            }
            "on" => {
                if let Some(h) = e.question.as_deref().filter(|s| !s.is_empty()).and_then(|q| g.home(q)) {
                    if !first_real_event {
                        first_real_event = true;
                        latest_explicit_on = Some(h.to_string());
                    }
                    if seen.insert(h.to_string()) {
                        touched.push(h.to_string());
                    }
                }
            }
            _ => {}
        }
    }

    let mut active: Vec<String> = Vec::new();
    for q in &touched {
        let is_open = g.get(q).is_some_and(|r| r.kind == "Question" && r.status == "open");
        let is_explicit_latest = latest_explicit_on.as_deref() == Some(q.as_str());
        if is_open || is_explicit_latest {
            active.push(q.clone());
        }
    }

    Focus { active, touched, all_homes }
}

fn browsed_questions(g: &Graph, s: &Session, focus: &Focus) -> Vec<String> {
    let mut out: IndexSet<String> = IndexSet::new();
    for i in s.ids("read") {
        if let Some(h) = g.home(&i) {
            if !focus.all_homes.contains(h) && !focus.touched.iter().any(|t| t == h) {
                out.insert(h.to_string());
            }
        }
    }
    out.into_iter().collect()
}

/// Whether `r`'s home question (and its ancestor chain) is active (`open`).
fn in_open_branch(g: &Graph, r: &Record) -> bool {
    let Some(home) = r.under.as_deref() else { return r.kind == "Question" && r.status == "open" };
    let path = g.ancestors(home);
    !path.is_empty() && path.iter().all(|q| q.status == "open")
}

/// Question ids belonging to one focus scope: `qid` plus its `open` descendants.
fn focus_scope_questions(g: &Graph, qid: &str) -> HashSet<String> {
    let mut allowed = HashSet::new();
    allowed.insert(qid.to_string());
    for d in g.descendants(qid) {
        if g.get(&d).is_some_and(|q| q.status == "open") {
            allowed.insert(d);
        }
    }
    allowed
}

fn q_brief(g: &Graph, q: &Record) -> Value {
    let pos = q.position().map(|p| json!({"at": p.at, "text": cut(&p.text, 140)}));
    json!({
        "id": q.id,
        "title": q.title,
        "text": cut(&q.text, 120),
        "status": q.status,
        "position": pos,
        "stale": g.stale_date(q),
    })
}

/// Compact sibling / child summary used in grids (`roots[].children`, `focus[].siblings`).
fn q_compact(g: &Graph, q: &Record, written: &HashSet<&str>) -> Value {
    let pos = q.position().map(|p| json!({"at": p.at, "text": first_sentence(&p.text, 100)}));
    let mut m = Map::new();
    m.insert("id".into(), json!(q.id));
    m.insert("title".into(), json!(q.title));
    m.insert("text".into(), json!(cut(&q.text, 100)));
    m.insert("status".into(), json!(q.status));
    m.insert("position".into(), json!(pos));
    m.insert("stale".into(), json!(g.stale_date(q)));
    if written.contains(q.id.as_str()) {
        m.insert("in_session".into(), json!(true));
    }
    Value::Object(m)
}

fn outcome_brief(o: &Outcome) -> Value {
    let bears: Vec<Value> = o.bears.iter().take(4).map(|b| json!({"dir": b.dir, "claim": b.claim})).collect();
    let shows: Vec<Value> = o
        .shows
        .iter()
        .take(2)
        .map(|s| json!({"dir": s.dir, "path": s.path, "caption": cut(&s.caption, 80)}))
        .collect();
    let mut m = Map::new();
    m.insert("at".into(), json!(o.at));
    m.insert("text".into(), json!(cut(&o.text, 160)));
    if !bears.is_empty() {
        m.insert("bears".into(), Value::Array(bears));
    }
    if !shows.is_empty() {
        m.insert("shows".into(), Value::Array(shows));
    }
    Value::Object(m)
}

/// Detailed Work object used ONLY inside `focus[]` (bounded text & outcomes, no duplicate `latest_outcome`).
fn work_brief(g: &Graph, r: &Record, outcome_cap: usize, written: &HashSet<&str>) -> Value {
    let tail_start = r.outcomes.len().saturating_sub(outcome_cap);
    let outcomes: Vec<Value> = r.outcomes[tail_start..].iter().map(outcome_brief).collect();
    let under_title = r.under.as_deref().and_then(|u| g.get(u)).and_then(|q| q.title.clone());
    let refs: Vec<&str> = r.refs.iter().take(3).map(String::as_str).collect();
    let mut m = Map::new();
    m.insert("id".into(), json!(r.id));
    m.insert("title".into(), json!(r.title));
    m.insert("text".into(), json!(cut(&r.text, 140)));
    m.insert("status".into(), json!(r.status));
    m.insert("at".into(), json!(r.at));
    m.insert("latest_date".into(), json!(r.latest_date()));
    m.insert("under".into(), json!(r.under));
    m.insert("under_title".into(), json!(under_title));
    m.insert("need".into(), json!(r.need.as_deref().map(|s| cut(s, 120))));
    m.insert("expect".into(), json!(r.expect.as_deref().map(|s| cut(s, 120))));
    m.insert("ref".into(), json!(refs));
    m.insert("outcomes".into(), Value::Array(outcomes));
    m.insert("outcome_count".into(), json!(r.outcomes.len()));
    if written.contains(r.id.as_str()) {
        m.insert("in_session".into(), json!(true));
    }
    Value::Object(m)
}

/// Compact milestone node for the horizontal stepper (no nested outcomes/bears/shows).
fn milestone_brief(g: &Graph, r: &Record, written: &HashSet<&str>) -> Value {
    let under_title = r.under.as_deref().and_then(|u| g.get(u)).and_then(|q| q.title.clone());
    let summary = r
        .outcomes
        .last()
        .map(|o| cut(&o.text, 120))
        .or_else(|| r.need.as_deref().filter(|s| !s.is_empty()).map(|s| cut(s, 120)))
        .unwrap_or_else(|| cut(&r.text, 120));
    let mut m = Map::new();
    m.insert("id".into(), json!(r.id));
    m.insert("title".into(), json!(r.title));
    m.insert("status".into(), json!(r.status));
    m.insert("latest_date".into(), json!(r.latest_date()));
    m.insert("under".into(), json!(r.under));
    m.insert("under_title".into(), json!(under_title));
    m.insert("summary".into(), json!(summary));
    if written.contains(r.id.as_str()) {
        m.insert("in_session".into(), json!(true));
    }
    Value::Object(m)
}

fn claim_brief(g: &Graph, c: &Record, written: &HashSet<&str>) -> Value {
    let (sup, wk) = g.supports_weakens(&c.id);
    let under_title = c.under.as_deref().and_then(|u| g.get(u)).and_then(|q| q.title.clone());
    let mut m = Map::new();
    m.insert("id".into(), json!(c.id));
    m.insert("title".into(), json!(c.title));
    m.insert("text".into(), json!(cut(&c.text, 140)));
    m.insert("status".into(), json!(c.status));
    m.insert("at".into(), json!(c.at));
    m.insert("under".into(), json!(c.under));
    m.insert("under_title".into(), json!(under_title));
    m.insert("supports".into(), json!(sup));
    m.insert("weakens".into(), json!(wk));
    if written.contains(c.id.as_str()) {
        m.insert("in_session".into(), json!(true));
    }
    Value::Object(m)
}

fn decision_brief(d: &Record) -> Value {
    json!({
        "id": d.id,
        "title": d.title,
        "text": cut(&d.text, 140),
        "under": d.under,
        "by": d.by,
        "on": d.on,
        "at": d.at,
    })
}

fn sort_questions_open_recent<'a>(list: &mut Vec<&'a Record>) {
    list.sort_by(|a, b| {
        (a.status != "open", std::cmp::Reverse(a.latest_date()), a.line)
            .cmp(&(b.status != "open", std::cmp::Reverse(b.latest_date()), b.line))
    });
}

fn branch_detail(g: &Graph, qid: &str, primary: bool, compact: bool, written: &HashSet<&str>) -> Value {
    let work_cap = if primary { if compact { 3 } else { FOCUS_WORK_CAP } } else { 2 };
    let outcome_cap = if primary { if compact { 2 } else { FOCUS_OUTCOME_CAP } } else { 1 };
    let claim_cap = if compact && primary { 0 } else if primary { 6 } else { 3 };
    let sib_cap = if primary { if compact { 4 } else { SIBLINGS_CAP } } else { 0 };

    let path: Vec<Value> = g.ancestors(qid).into_iter().map(|q| q_brief(g, q)).collect();
    let mut sib_recs = g.siblings(qid);
    sort_questions_open_recent(&mut sib_recs);
    let siblings_omitted = sib_recs.len().saturating_sub(sib_cap);
    let siblings: Vec<Value> = sib_recs.into_iter().take(sib_cap).map(|q| q_compact(g, q, written)).collect();

    let mut child_recs = g.children(qid);
    sort_questions_open_recent(&mut child_recs);
    let child_cap = if compact { 4 } else { ROOT_CHILDREN_CAP };
    let children_omitted = child_recs.len().saturating_sub(child_cap);
    let children: Vec<Value> = child_recs.into_iter().take(child_cap).map(|c| q_compact(g, c, written)).collect();

    let rs = g.under(qid);
    let running: Vec<Value> = rs
        .iter()
        .filter(|r| r.kind == "Work" && r.status == "running")
        .take(work_cap)
        .map(|r| work_brief(g, r, outcome_cap, written))
        .collect();
    let planned: Vec<Value> = rs
        .iter()
        .filter(|r| r.kind == "Work" && r.status == "planned")
        .take(work_cap)
        .map(|r| work_brief(g, r, outcome_cap, written))
        .collect();
    let mut recent_done: Vec<&Record> = rs
        .iter()
        .copied()
        .filter(|r| r.kind == "Work" && r.status == "done" && !r.outcomes.is_empty())
        .collect();
    recent_done.sort_by(|a, b| (b.latest_date(), b.line).cmp(&(a.latest_date(), a.line)));
    recent_done.truncate(work_cap);
    recent_done.reverse(); // chronological oldest -> newest, aligned with `milestones`
    let recent_done: Vec<Value> = recent_done.into_iter().map(|r| work_brief(g, r, outcome_cap, written)).collect();
    let claims: Vec<Value> = rs
        .iter()
        .filter(|r| r.kind == "Claim" && r.live() && !g.replaced_by.contains_key(&r.id))
        .take(claim_cap)
        .map(|c| claim_brief(g, c, written))
        .collect();
    let pending: Vec<Value> = rs
        .iter()
        .filter(|r| r.kind == "Decision" && r.status == "pending")
        .take(PENDING_CAP)
        .map(|d| decision_brief(d))
        .collect();

    let mut m = Map::new();
    m.insert("question".into(), json!(qid));
    m.insert("path".into(), Value::Array(path));
    m.insert("siblings".into(), Value::Array(siblings));
    if siblings_omitted > 0 {
        m.insert("siblings_omitted".into(), json!(siblings_omitted));
    }
    m.insert("children".into(), Value::Array(children));
    if children_omitted > 0 {
        m.insert("children_omitted".into(), json!(children_omitted));
    }
    m.insert("running".into(), Value::Array(running));
    m.insert("planned".into(), Value::Array(planned));
    m.insert("recent_done".into(), Value::Array(recent_done));
    if !compact || !primary {
        m.insert("claims".into(), Value::Array(claims));
    }
    m.insert("pending_decisions".into(), Value::Array(pending));
    Value::Object(m)
}

/// Chronological milestones: recent `done` (oldest→newest) → `running` → `planned`.
/// Scoped to the PRIMARY focus subtree when focus is set (so a secondary root never drags the whole
/// project in); otherwise to open branches across the project.
fn build_milestones(g: &Graph, primary_focus: Option<&str>, written: &HashSet<&str>) -> (&'static str, Vec<Value>) {
    let (scope_name, allowed): (&'static str, Option<HashSet<String>>) = match primary_focus {
        Some(qid) => ("focus", Some(focus_scope_questions(g, qid))),
        None => ("project", None),
    };
    let in_scope = |r: &Record| -> bool {
        match &allowed {
            Some(set) => r.under.as_deref().is_some_and(|u| set.contains(u)),
            None => in_open_branch(g, r),
        }
    };

    let mut done: Vec<&Record> = g
        .records
        .values()
        .filter(|r| r.kind == "Work" && r.status == "done" && in_scope(r))
        .collect();
    done.sort_by(|a, b| (b.latest_date(), b.line).cmp(&(a.latest_date(), a.line)));
    done.truncate(MILESTONE_DONE_CAP);
    done.reverse(); // chronological oldest -> newest

    let mut running: Vec<&Record> = g
        .records
        .values()
        .filter(|r| r.kind == "Work" && r.status == "running" && in_scope(r))
        .collect();
    running.sort_by(|a, b| (a.at.as_str(), a.line).cmp(&(b.at.as_str(), b.line)));
    running.truncate(MILESTONE_RUNNING_CAP);

    let mut planned: Vec<&Record> = g
        .records
        .values()
        .filter(|r| r.kind == "Work" && r.status == "planned" && in_scope(r))
        .collect();
    planned.sort_by(|a, b| (a.at.as_str(), a.line).cmp(&(b.at.as_str(), b.line)));
    planned.truncate(MILESTONE_PLANNED_CAP);

    let items = done
        .into_iter()
        .chain(running)
        .chain(planned)
        .map(|r| milestone_brief(g, r, written))
        .collect();
    (scope_name, items)
}

/// Live, non-replaced Claims scoped like `milestones`, favoring direct focus & recency.
fn build_key_claims(g: &Graph, primary_focus: Option<&str>, written: &HashSet<&str>) -> Vec<Value> {
    let allowed = primary_focus.map(|qid| focus_scope_questions(g, qid));
    let in_scope = |r: &Record| -> bool {
        match &allowed {
            Some(set) => r.under.as_deref().is_some_and(|u| set.contains(u)),
            None => in_open_branch(g, r),
        }
    };
    let mut cs: Vec<(&Record, bool, usize, usize)> = g
        .records
        .values()
        .filter(|r| r.kind == "Claim" && r.live() && !g.replaced_by.contains_key(&r.id) && in_scope(r))
        .map(|c| {
            let (s, w) = g.supports_weakens(&c.id);
            let direct = primary_focus.is_some_and(|p| c.under.as_deref() == Some(p));
            (c, direct, s, w)
        })
        .collect();
    cs.sort_by(|a, b| {
        (b.1, b.0.latest_date(), b.2 + b.3, b.0.line).cmp(&(a.1, a.0.latest_date(), a.2 + a.3, a.0.line))
    });
    cs.into_iter().take(KEY_CLAIMS_CAP).map(|(c, _, _, _)| claim_brief(g, c, written)).collect()
}

fn write_summary(r: &Record) -> String {
    r.outcomes
        .last()
        .map(|o| cut(&o.text, 120))
        .or_else(|| r.position().map(|p| cut(&p.text, 120)))
        .unwrap_or_else(|| cut(&r.text, 120))
}

/// Serialized byte length including `omitted` and trailing `\n`.
fn rendered_size(root: &mut Value, omitted: &[String]) -> usize {
    if let Some(obj) = root.as_object_mut() {
        if omitted.is_empty() {
            obj.remove("omitted");
        } else {
            obj.insert("omitted".into(), json!(omitted));
        }
    }
    size(&base::dumps(root, false)) + 1
}

fn enforce_budget(g: &Graph, root: &mut Value, budget: usize) {
    let mut omitted: Vec<String> = Vec::new();
    if rendered_size(root, &omitted) <= budget {
        return;
    }

    // Pass 1: demote secondary focus[1] into touched_questions
    let mut demoted_id: Option<String> = None;
    if let Some(focus) = root.get_mut("focus").and_then(Value::as_array_mut) {
        if focus.len() > 1 {
            let dropped = focus.pop().unwrap();
            if let Some(qid) = dropped.get("question").and_then(Value::as_str) {
                demoted_id = Some(qid.to_string());
                omitted.push(format!("보조 초점 `{qid}` 상세 생략 — rgraph scope {qid}"));
            }
        }
    }
    if let Some(qid) = demoted_id {
        if let Some(q) = g.get(&qid) {
            if let Some(tq) = root.get_mut("touched_questions").and_then(Value::as_array_mut) {
                tq.insert(0, json!({"id": q.id, "title": q.title, "status": q.status}));
            }
        }
    }

    // Pass 2: trim secondary lists inside focus[0] (recent_done keeps the NEWEST entries!)
    if rendered_size(root, &omitted) > budget {
        if let Some(f0) = root.get_mut("focus").and_then(Value::as_array_mut).and_then(|a| a.first_mut()) {
            if let Some(arr) = f0.get_mut("recent_done").and_then(Value::as_array_mut) {
                if arr.len() > 2 {
                    let extra = arr.len() - 2;
                    arr.drain(..extra); // chronological oldest->newest: drop oldest so newest 2 survive
                    omitted.push(format!("focus[0].recent_done {extra}건 생략"));
                }
            }
            for (field, cap) in [("claims", 4usize), ("siblings", 4), ("children", 4)] {
                if let Some(arr) = f0.get_mut(field).and_then(Value::as_array_mut) {
                    if arr.len() > cap {
                        let extra = arr.len() - cap;
                        arr.truncate(cap);
                        omitted.push(format!("focus[0].{field} {extra}건 생략"));
                    }
                }
            }
        }
    }

    // Pass 3: trim session_writes, key_claims, and roots[].children
    if rendered_size(root, &omitted) > budget {
        if let Some(sw) = root.get_mut("session_writes").and_then(Value::as_array_mut) {
            if sw.len() > 4 {
                let extra = sw.len() - 4;
                sw.truncate(4);
                omitted.push(format!("session_writes {extra}건 생략"));
            }
        }
        if let Some(kc) = root.get_mut("key_claims").and_then(Value::as_array_mut) {
            if kc.len() > 4 {
                let extra = kc.len() - 4;
                kc.truncate(4);
                omitted.push(format!("key_claims {extra}건 생략"));
            }
        }
        if let Some(roots) = root.get_mut("roots").and_then(Value::as_array_mut) {
            for r in roots.iter_mut() {
                if let Some(kids) = r.get_mut("children").and_then(Value::as_array_mut) {
                    if kids.len() > 5 {
                        let extra = kids.len() - 5;
                        kids.truncate(5);
                        omitted.push(format!("roots.children {extra}건 생략"));
                    }
                }
            }
        }
    }

    // Pass 4: slim nested outcomes inside focus[0] (recording omission!) and strip root children text
    if rendered_size(root, &omitted) > budget {
        let mut trimmed_outs = 0usize;
        if let Some(f0) = root.get_mut("focus").and_then(Value::as_array_mut).and_then(|a| a.first_mut()) {
            for field in ["running", "planned", "recent_done"] {
                if let Some(works) = f0.get_mut(field).and_then(Value::as_array_mut) {
                    for w in works.iter_mut() {
                        if let Some(outs) = w.get_mut("outcomes").and_then(Value::as_array_mut) {
                            if outs.len() > 1 {
                                trimmed_outs += outs.len() - 1;
                                let last = outs.pop().unwrap();
                                outs.clear();
                                outs.push(last);
                            }
                        }
                    }
                }
            }
        }
        if trimmed_outs > 0 {
            omitted.push(format!("focus[0] 이전 outcome {trimmed_outs}건 생략"));
        }
        if rendered_size(root, &omitted) > budget {
            if let Some(roots) = root.get_mut("roots").and_then(Value::as_array_mut) {
                for r in roots.iter_mut() {
                    if let Some(kids) = r.get_mut("children").and_then(Value::as_array_mut) {
                        for c in kids.iter_mut() {
                            if let Some(obj) = c.as_object_mut() {
                                obj.remove("text");
                            }
                        }
                    }
                }
            }
        }
    }

    // Pass 5: hard cap on multi-root graphs, focus work fields, and secondary lists
    if rendered_size(root, &omitted) > budget {
        if let Some(roots) = root.get_mut("roots").and_then(Value::as_array_mut) {
            if roots.len() > 4 {
                let extra = roots.len() - 4;
                roots.truncate(4);
                omitted.push(format!("roots {extra}건 생략 — rgraph outline"));
            }
        }
        if let Some(f0) = root.get_mut("focus").and_then(Value::as_array_mut).and_then(|a| a.first_mut()) {
            for field in ["running", "planned"] {
                if let Some(works) = f0.get_mut(field).and_then(Value::as_array_mut) {
                    if works.len() > 2 {
                        let extra = works.len() - 2;
                        works.truncate(2);
                        omitted.push(format!("focus[0].{field} {extra}건 생략"));
                    }
                }
            }
            if let Some(works) = f0.get_mut("recent_done").and_then(Value::as_array_mut) {
                for w in works.iter_mut() {
                    if let Some(obj) = w.as_object_mut() {
                        obj.remove("need");
                        obj.remove("expect");
                        obj.remove("ref");
                    }
                }
            }
        }
        for (field, cap) in [("touched_questions", 5usize), ("browsed", 4), ("session_writes", 2), ("project_pending", 4)] {
            if let Some(arr) = root.get_mut(field).and_then(Value::as_array_mut) {
                if arr.len() > cap {
                    let extra = arr.len() - cap;
                    arr.truncate(cap);
                    omitted.push(format!("{field} {extra}건 생략"));
                }
            }
        }
    }

    // Pass 6: guaranteed hard-cap loop so worst-case Korean / multi-root graphs NEVER exceed `budget`
    let mut hard_trimmed = false;
    while rendered_size(root, &omitted) > budget {
        let mut shrunk = false;
        // 6a: drop non-essential arrays element by element
        for (field, keep) in [
            ("browsed", 0usize),
            ("session_writes", 0),
            ("touched_questions", 0),
            ("project_pending", 1),
            ("wrap", 2),
            ("key_claims", 2),
            ("milestones", 3),
        ] {
            if let Some(arr) = root.get_mut(field).and_then(Value::as_array_mut) {
                if arr.len() > keep {
                    arr.pop();
                    shrunk = true;
                    break;
                }
            }
        }
        if shrunk {
            hard_trimmed = true;
            continue;
        }
        // 6b: shrink focus[0] lists (recent_done drops oldest first!)
        if let Some(f0) = root.get_mut("focus").and_then(Value::as_array_mut).and_then(|a| a.first_mut()) {
            if let Some(arr) = f0.get_mut("recent_done").and_then(Value::as_array_mut) {
                if arr.len() > 1 {
                    arr.remove(0);
                    hard_trimmed = true;
                    continue;
                }
            }
            for (field, keep) in [("claims", 0usize), ("siblings", 0), ("children", 0), ("planned", 0), ("running", 1), ("recent_done", 0)] {
                if let Some(arr) = f0.get_mut(field).and_then(Value::as_array_mut) {
                    if arr.len() > keep {
                        arr.pop();
                        shrunk = true;
                        break;
                    }
                }
            }
            if shrunk {
                hard_trimmed = true;
                continue;
            }
        }
        // 6c: shrink roots & root children
        if let Some(roots) = root.get_mut("roots").and_then(Value::as_array_mut) {
            if roots.len() > 1 {
                roots.pop();
                hard_trimmed = true;
                continue;
            }
            if let Some(kids) = roots.first_mut().and_then(|r| r.get_mut("children")).and_then(Value::as_array_mut) {
                if !kids.is_empty() {
                    kids.pop();
                    hard_trimmed = true;
                    continue;
                }
            }
        }
        // 6d: shrink remaining lists (`session_written_ids`, `key_claims`, `milestones`)
        for field in ["session_written_ids", "key_claims", "milestones", "wrap", "project_pending"] {
            if let Some(arr) = root.get_mut(field).and_then(Value::as_array_mut) {
                if !arr.is_empty() {
                    arr.pop();
                    shrunk = true;
                    break;
                }
            }
        }
        if shrunk {
            hard_trimmed = true;
            continue;
        }
        // 6e: collapse omitted itself if it is the reason we exceed budget
        if omitted.len() > 1 {
            omitted = vec!["예산 초과로 일부 항목 생략 — rgraph scope/show로 조회".to_string()];
            continue;
        }
        break;
    }
    if hard_trimmed && !omitted.iter().any(|s| s.contains("예산 한도")) {
        omitted.push("예산 한도 맞춤을 위해 추가 항목 생략 — rgraph scope/show로 조회".to_string());
        if rendered_size(root, &omitted) > budget {
            omitted.pop();
            if omitted.len() > 1 {
                omitted = vec!["예산 한도 맞춤을 위해 일부 항목 생략 — rgraph scope/show로 조회".to_string()];
            }
        }
    }
    let _ = rendered_size(root, &omitted);
}

fn is_recent_session(s: &Session) -> bool {
    let mins = base::minutes_since(s.events.last().map(|e| e.t.as_str()));
    mins.is_finite() && mins <= OTHER_SESSION_ACTIVE_HOURS * 60.0
}

pub fn build_opts(g: &Graph, current: Option<&Session>, compact: bool) -> Value {
    let counts: Map<String, Value> = KINDS
        .iter()
        .map(|k| (k.name.to_string(), json!(g.records.values().filter(|r| r.kind == k.name).count())))
        .collect();

    let all_written_ids: Vec<String> = current.map(|s| s.ids("write")).unwrap_or_default();
    let written_set: HashSet<&str> = all_written_ids.iter().map(String::as_str).collect();

    let focus_info = current.map(|s| session_focus(g, s));
    let active_ids: Vec<String> = focus_info.as_ref().map(|f| f.active.clone()).unwrap_or_default();
    let touched_ids: Vec<String> = focus_info.as_ref().map(|f| f.touched.clone()).unwrap_or_default();

    let focus_cap = if compact { 1 } else { FOCUS_DETAIL_CAP };
    let detail_ids: Vec<&String> = active_ids
        .iter()
        .filter(|id| g.get(id).is_some_and(|r| r.kind == "Question"))
        .take(focus_cap)
        .collect();
    let detail_set: HashSet<&str> = detail_ids.iter().map(|s| s.as_str()).collect();
    let has_focus = !detail_ids.is_empty();

    let roots: Vec<Value> = g.roots().into_iter().map(|q| {
        let mut kids = g.children(&q.id);
        sort_questions_open_recent(&mut kids);
        let child_cap = if compact && has_focus { 4 } else { ROOT_CHILDREN_CAP };
        let children_omitted = kids.len().saturating_sub(child_cap);
        let shown: Vec<Value> = kids.into_iter().take(child_cap).map(|c| {
            if compact && has_focus {
                let mut cm = Map::new();
                cm.insert("id".into(), json!(c.id));
                cm.insert("title".into(), json!(c.title));
                cm.insert("status".into(), json!(c.status));
                cm.insert("stale".into(), json!(g.stale_date(c)));
                if written_set.contains(c.id.as_str()) {
                    cm.insert("in_session".into(), json!(true));
                }
                Value::Object(cm)
            } else {
                q_compact(g, c, &written_set)
            }
        }).collect();
        let mut m = Map::new();
        m.insert("id".into(), json!(q.id));
        m.insert("title".into(), json!(q.title));
        m.insert("text".into(), json!(cut(&q.text, 120)));
        m.insert("status".into(), json!(q.status));
        m.insert("position".into(), json!(q.position().map(|p| json!({"at": p.at, "text": cut(&p.text, 140)}))));
        m.insert("stale".into(), json!(g.stale_date(q)));
        m.insert("children".into(), Value::Array(shown));
        if children_omitted > 0 {
            m.insert("children_omitted".into(), json!(children_omitted));
        }
        Value::Object(m)
    }).collect();

    let focus: Vec<Value> = detail_ids
        .iter()
        .enumerate()
        .map(|(idx, id)| branch_detail(g, id, idx == 0, compact, &written_set))
        .collect();

    // Remaining non-rollup touched questions (including closed ones or active branches beyond focus cap)
    let touched_questions: Vec<Value> = touched_ids
        .iter()
        .filter(|id| !detail_set.contains(id.as_str()))
        .filter_map(|id| g.get(id))
        .map(|q| json!({"id": q.id, "title": q.title, "status": q.status}))
        .collect();

    let browsed: Vec<Value> = match (current, focus_info.as_ref()) {
        (Some(s), Some(fi)) => browsed_questions(g, s, fi)
            .into_iter()
            .filter_map(|id| g.get(&id))
            .map(|q| json!({"id": q.id, "title": q.title, "status": q.status}))
            .collect(),
        _ => Vec::new(),
    };

    let writes_cap = if compact { 4 } else { SESSION_WRITES_CAP };
    let session_writes: Vec<Value> = all_written_ids
        .iter()
        .filter_map(|id| g.get(id))
        .take(writes_cap)
        .map(|r| json!({
            "id": r.id,
            "title": r.title,
            "kind": r.kind,
            "status": r.status,
            "under": r.under,
            "summary": write_summary(r),
        }))
        .collect();

    // Overlap checks ALL non-rollup touched questions (not just the capped `focus[]` cards),
    // filtering out stale abandoned sessions inactive for >48h.
    let my_touched_set: HashSet<&str> = touched_ids.iter().map(String::as_str).collect();
    let other_sessions: Vec<Value> = sessions::all_sessions(&g.path)
        .into_iter()
        .filter(|s| s.on() && is_recent_session(s) && current.is_none_or(|c| c.key != s.key))
        .map(|s| {
            let of = session_focus(g, &s);
            let overlap = of.touched.iter().any(|q| my_touched_set.contains(q.as_str()));
            json!({
                "short": s.key.short(),
                "agent": s.current().map(|n| n.agent.name()),
                "where": of.active.iter().take(3).cloned().collect::<Vec<_>>(),
                "overlap": overlap,
            })
        })
        .collect();

    // Wrap reminders inspect ALL touched open questions & written running works (never dropped by focus cap).
    let mut wrap = Vec::new();
    if let Some(s) = current {
        for qid in &touched_ids {
            if let Some(q) = g.get(qid).filter(|r| r.kind == "Question" && r.status == "open") {
                if q.positions.is_empty() {
                    wrap.push(format!("질문 `{}`에 현재 입장(position)이 없습니다", q.id));
                } else if let Some(newer) = g.stale_date(q) {
                    wrap.push(format!("질문 `{}`의 입장이 최신 결과({newer})보다 오래되었습니다", q.id));
                }
            }
        }
        for wid in s.ids("write") {
            if let Some(w) = g.get(&wid).filter(|r| r.kind == "Work" && r.status == "running" && r.outcomes.is_empty()) {
                wrap.push(format!("진행 중인 작업 `{}`에 아직 outcome이 없습니다", w.id));
            }
        }
    }

    let primary = detail_ids.first().map(|s| s.as_str());
    let (milestones_scope, milestones) = build_milestones(g, primary, &written_set);
    let key_claims = build_key_claims(g, primary, &written_set);
    let project_pending: Vec<Value> = g
        .records
        .values()
        .filter(|r| r.kind == "Decision" && r.status == "pending" && in_open_branch(g, r))
        .take(PENDING_CAP)
        .map(decision_brief)
        .collect();

    // Put lightweight compass fields first and heavier `roots`/`focus` last.
    let mut m = Map::new();
    m.insert("graph".into(), json!({
        "path": g.path,
        "project": g.project,
        "counts": counts,
        "latest_date": g.latest_date(),
    }));
    m.insert("session".into(), json!(current.map(|s| json!({
        "mode": "on",
        "short": s.key.short(),
        "agent": s.current().map(|n| n.agent.name()),
        "question": s.question(),
        "primary_focus": primary,
    }))));
    m.insert("wrap".into(), Value::Array(wrap.into_iter().map(Value::String).collect()));
    m.insert("milestones_scope".into(), json!(milestones_scope));
    m.insert("milestones".into(), Value::Array(milestones));
    m.insert("key_claims".into(), Value::Array(key_claims));
    m.insert("project_pending".into(), Value::Array(project_pending));
    m.insert("other_sessions".into(), Value::Array(other_sessions));
    if !compact {
        m.insert("session_written_ids".into(), json!(all_written_ids));
    }
    m.insert("touched_questions".into(), Value::Array(touched_questions));
    m.insert("browsed".into(), Value::Array(browsed));
    m.insert("roots".into(), Value::Array(roots));
    m.insert("session_writes".into(), Value::Array(session_writes));
    m.insert("focus".into(), Value::Array(focus));
    let mut root = Value::Object(m);
    enforce_budget(g, &mut root, if compact { WHERE_COMPACT_BUDGET } else { WHERE_JSON_BUDGET });
    root
}

pub fn build(g: &Graph, current: Option<&Session>) -> Value {
    build_opts(g, current, false)
}

pub fn render_text(g: &Graph, current: Option<&Session>) -> String {
    let mut out = Vec::new();
    let proj = if g.project.is_empty() { &g.path } else { &g.project };
    match current {
        Some(s) => out.push(format!("현재 위치 — {proj} (연구 모드 {}, 대화 {})", s.state(), s.key.short())),
        None => out.push(format!("현재 위치 — {proj} (연구 모드 꺼짐)")),
    }

    let focus_info = current.map(|s| session_focus(g, s));
    let active_ids: Vec<String> = focus_info.as_ref().map(|f| f.active.clone()).unwrap_or_default();
    if active_ids.is_empty() {
        out.push("이 대화의 초점 질문이 아직 지정되지 않았습니다.".to_string());
        for r in g.roots() {
            let pos = r.position().map_or_else(|| "입장 없음".to_string(), |p| format!("{} {}", p.at, first_sentence(&p.text, 90)));
            out.push(format!("- 루트 {} [{}] {} — {pos}", label(r), r.status, cut(&r.text, 80)));
            for c in g.children(&r.id) {
                let cp = c.position().map_or_else(|| "입장 없음".to_string(), |p| format!("{} {}", p.at, first_sentence(&p.text, 80)));
                let stale = if g.stale_date(c).is_some() { " [낡음]" } else { "" };
                out.push(format!("  - {} [{}]{stale} {cp}", label(c), c.status));
            }
        }
    } else {
        for qid in active_ids.iter().take(FOCUS_DETAIL_CAP) {
            let path = g.ancestors(qid);
            if path.is_empty() {
                continue;
            }
            let crumbs: Vec<String> = path.iter().map(|q| label(q)).collect();
            out.push(format!("\n### 경로: {}", crumbs.join(" › ")));
            for q in &path {
                let stale = if g.stale_date(q).is_some() { " [낡음]" } else { "" };
                let pos = q.position().map_or_else(|| "입장 없음".to_string(), |p| format!("{} 입장{stale}: {}", p.at, first_sentence(&p.text, 100)));
                out.push(format!("- {} [{}] {} ({pos})", label(q), q.status, cut(&q.text, 90)));
            }
            let sibs = g.siblings(qid);
            if !sibs.is_empty() {
                let s_line: Vec<String> = sibs.iter().take(SIBLINGS_CAP).map(|q| format!("{} [{}]", label(q), q.status)).collect();
                out.push(format!("형제 갈래: {}", s_line.join(" · ")));
            }
            let rs = g.under(qid);
            for w in rs.iter().filter(|r| r.kind == "Work" && matches!(r.status.as_str(), "running" | "planned")).take(FOCUS_WORK_CAP) {
                out.push(format!("- 작업 {} [{}] {}", label(w), w.status, w.text));
                if let Some(n) = &w.need {
                    out.push(format!("  need: {n}"));
                }
                if let Some(e) = &w.expect {
                    out.push(format!("  expect: {e}"));
                }
            }
            for d in rs.iter().filter(|r| r.kind == "Decision" && r.status == "pending") {
                out.push(format!("- 결정 대기 {}: {}", label(d), d.text));
            }
        }
    }

    if let (Some(s), Some(fi)) = (current, focus_info.as_ref()) {
        let shown: HashSet<&str> = active_ids.iter().take(FOCUS_DETAIL_CAP).map(String::as_str).collect();
        let rest: Vec<String> = fi.touched.iter().filter(|q| !shown.contains(q.as_str())).map(|q| format!("`{q}`")).collect();
        if !rest.is_empty() {
            out.push(format!("\n이전에 다룬 질문: {}", rest.join(", ")));
        }
        let browsed = browsed_questions(g, s, fi);
        if !browsed.is_empty() {
            out.push(format!("\n훑어본 곳(read): {}", browsed.iter().map(|q| format!("`{q}`")).collect::<Vec<_>>().join(", ")));
        }
    }

    let others: Vec<Session> = sessions::all_sessions(&g.path)
        .into_iter()
        .filter(|s| s.on() && is_recent_session(s) && current.is_none_or(|c| c.key != s.key))
        .collect();
    if !others.is_empty() {
        out.push("\n함께 켜진 다른 대화:".to_string());
        for o in others {
            let qs = session_focus(g, &o).active;
            let where_str = if qs.is_empty() { "질문 미지정".to_string() } else { qs.iter().take(3).map(|q| format!("`{q}`")).collect::<Vec<_>>().join(", ") };
            out.push(format!("- 대화 {} ({}) — {where_str}", o.key.short(), o.current().map_or("?", |n| n.agent.name())));
        }
    }

    let v = build(g, current);
    if let Some(wraps) = v["wrap"].as_array().filter(|a| !a.is_empty()) {
        out.push("\n마무리 확인(wrap):".to_string());
        for w in wraps.iter().filter_map(Value::as_str) {
            out.push(format!("- {w}"));
        }
    }
    out.join("\n")
}

/// Concise lines describing other active (<=48h) research sessions on the same graph, sorted with
/// overlapping peers first and marking `[겹침]` whenever a peer touches any non-root branch in
/// `focus_qs` (or its ancestors/descendants).
pub fn active_other_sessions(g: &Graph, current_key: Option<&Key>, focus_qs: &[String]) -> Vec<String> {
    let has_non_root = focus_qs.iter().any(|q| g.get(q).is_some_and(|r| r.under.is_some()));
    let mut scope: HashSet<String> = HashSet::new();
    for q in focus_qs {
        if has_non_root && g.get(q).is_some_and(|r| r.under.is_none()) {
            continue;
        }
        scope.insert(q.clone());
        scope.extend(g.descendants(q));
        for anc in g.ancestors(q) {
            if anc.under.is_some() {
                scope.insert(anc.id.clone());
            }
        }
    }
    let mut rows: Vec<(bool, String)> = sessions::all_sessions(&g.path)
        .into_iter()
        .filter(|s| s.on() && is_recent_session(s) && current_key.is_none_or(|k| *k != s.key))
        .map(|o| {
            let of = session_focus(g, &o);
            let overlap = !scope.is_empty() && of.touched.iter().any(|q| scope.contains(q));
            let display_qs = if !of.active.is_empty() { &of.active } else { &of.touched };
            let where_str = if display_qs.is_empty() {
                "질문 미지정".to_string()
            } else {
                display_qs
                    .iter()
                    .take(3)
                    .map(|q| g.get(q).map(label).unwrap_or_else(|| format!("`{q}`")))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let tag = if overlap { " [겹침]" } else { "" };
            (overlap, format!("- 대화 {} ({}){tag} — {where_str}", o.key.short(), o.current().map_or("?", |n| n.agent.name())))
        })
        .collect();
    rows.sort_by_key(|(overlap, _)| !*overlap);
    rows.into_iter().map(|(_, line)| line).collect()
}

pub fn render_json(g: &Graph, current: Option<&Session>) -> String {
    base::dumps(&build_opts(g, current, false), false)
}

pub fn render_json_compact(g: &Graph, current: Option<&Session>) -> String {
    base::dumps(&build_opts(g, current, true), false)
}
