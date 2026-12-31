use crate::base;
use crate::conv::Key;
use crate::graph::{Graph, Outcome, Record, StaleReason, KINDS};
use crate::sessions::{self, Session};
use crate::text::{cut, first_sentence, label, size};
use indexmap::IndexSet;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};

const WHERE_JSON_BUDGET: usize = 20_000;
const WHERE_COMPACT_BUDGET: usize = 9_000;
const OTHER_SESSION_ACTIVE_HOURS: f64 = 48.0;
const FOCUS_DETAIL_CAP: usize = 2;
const MILESTONE_DONE_CAP: usize = 4;
const MILESTONE_RUNNING_CAP: usize = 4;
const MILESTONE_PLANNED_CAP: usize = 4;
const COMPACT_MILESTONE_DONE_CAP: usize = 3;
const COMPACT_MILESTONE_RUNNING_CAP: usize = 3;
const COMPACT_MILESTONE_PLANNED_CAP: usize = 2;
const MILESTONE_FLOOR_DONE: usize = 1;
const MILESTONE_FLOOR_RUNNING: usize = 2;
const MILESTONE_FLOOR_PLANNED: usize = 1;
const FOCUS_WORK_CAP: usize = 4;
const FOCUS_OUTCOME_CAP: usize = 3;
const KEY_CLAIMS_CAP: usize = 8;
const COMPACT_KEY_CLAIMS_CAP: usize = 4;
const REFUTED_CLAIMS_CAP: usize = 2;
const RECENT_DECISIONS_CAP: usize = 2;
const PENDING_CAP: usize = 8;
const ROOT_CHILDREN_CAP: usize = 8;
const SIBLINGS_CAP: usize = 6;
const SESSION_WRITES_CAP: usize = 8;
const OTHER_SESSIONS_CAP: usize = 6;

pub struct Focus {
    pub active: Vec<String>,
    pub touched: Vec<String>,
    pub all_homes: HashSet<String>,
}

fn is_ancestor_rollup_write(g: &Graph, r: &Record, home: &str, all_homes: &HashSet<String>) -> bool {
    r.kind == "Question" && g.descendants(home).iter().any(|d| all_homes.contains(d))
}

pub fn session_focus(g: &Graph, s: &Session) -> Focus {
    let mut all_homes: HashSet<String> = HashSet::new();
    for e in &s.events {
        match e.e.as_str() {
            "write" if !e.maintenance && !e.deferred => {
                if let Some(p) = e.primary.as_deref().filter(|s| !s.is_empty()) {
                    if let Some(h) = g.get(p).and_then(|r| g.home(&r.id)) {
                        all_homes.insert(h.to_string());
                    }
                } else {
                    for id in e.ids.iter().filter(|i| !i.is_empty()) {
                        if let Some(h) = g.get(id).and_then(|r| g.home(&r.id)) {
                            all_homes.insert(h.to_string());
                        }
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

    let mut touched: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut latest_explicit_on: Option<String> = None;
    let mut first_real_event = false;

    for e in s.events.iter().rev() {
        match e.e.as_str() {
            "write" if !e.maintenance && !e.deferred => {
                let target_ids: Vec<&str> = match e.primary.as_deref().filter(|s| !s.is_empty()) {
                    Some(p) => vec![p],
                    // Forward order so legacy multi-ID `[primary, linked_work]` logs put primary first.
                    None => e.ids.iter().map(String::as_str).filter(|i| !i.is_empty()).collect(),
                };
                for id in target_ids {
                    let Some(r) = g.get(id) else { continue };
                    let Some(h) = g.home(&r.id) else { continue };
                    if is_ancestor_rollup_write(g, r, h, &all_homes) {
                        continue;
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

fn in_open_branch(g: &Graph, r: &Record) -> bool {
    let Some(home) = r.under.as_deref() else { return r.kind == "Question" && r.status == "open" };
    let path = g.ancestors(home);
    !path.is_empty() && path.iter().all(|q| q.status == "open")
}

fn open_subtree_questions(g: &Graph, qid: &str) -> HashSet<String> {
    let mut allowed = HashSet::new();
    allowed.insert(qid.to_string());
    let mut queue = VecDeque::from([qid.to_string()]);
    while let Some(cur) = queue.pop_front() {
        for child in g.children(&cur) {
            if child.status == "open" && allowed.insert(child.id.clone()) {
                queue.push_back(child.id.clone());
            }
        }
    }
    allowed
}

fn select_active_works<'a>(
    iter: impl Iterator<Item = &'a Record>,
    cap: usize,
    written: &HashSet<&str>,
) -> Vec<&'a Record> {
    let mut list: Vec<&Record> = iter.collect();
    list.sort_by(|a, b| {
        (written.contains(b.id.as_str()), b.latest_date(), b.latest_ts(), b.line)
            .cmp(&(written.contains(a.id.as_str()), a.latest_date(), a.latest_ts(), a.line))
    });
    list.truncate(cap);
    list.sort_by(|a, b| (a.at.as_str(), a.ts.as_deref().unwrap_or(""), a.line).cmp(&(b.at.as_str(), b.ts.as_deref().unwrap_or(""), b.line)));
    list
}

fn q_brief(g: &Graph, q: &Record) -> Value {
    let pos = q.position().map(|p| {
        let mut pm = Map::new();
        pm.insert("at".into(), json!(p.at));
        if let Some(ra) = p.reviewed_at.as_deref() {
            pm.insert("reviewed_at".into(), json!(ra));
        }
        pm.insert("text".into(), json!(cut(&p.text, 140)));
        Value::Object(pm)
    });
    json!({
        "id": q.id,
        "title": q.title,
        "text": cut(&q.text, 120),
        "status": q.status,
        "position": pos,
        "partial": q.position().is_some_and(|p| p.partial),
        "stale": g.effective_stale_date(q),
    })
}

fn q_stub(g: &Graph, q: &Record, written: Option<&HashSet<&str>>) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(q.id));
    m.insert("title".into(), json!(q.title));
    if q.title.is_none() {
        m.insert("text".into(), json!(cut(&q.text, 80)));
    }
    m.insert("status".into(), json!(q.status));
    m.insert("stale".into(), json!(g.effective_stale_date(q)));
    if written.is_some_and(|w| w.contains(q.id.as_str())) {
        m.insert("in_session".into(), json!(true));
    }
    Value::Object(m)
}

fn q_compact(g: &Graph, q: &Record, written: &HashSet<&str>, slim_text: bool) -> Value {
    let pos = q.position().map(|p| json!({"at": p.at, "text": first_sentence(&p.text, 100)}));
    let mut m = Map::new();
    m.insert("id".into(), json!(q.id));
    m.insert("title".into(), json!(q.title));
    if !slim_text || q.title.is_none() || pos.is_none() {
        m.insert("text".into(), json!(cut(&q.text, if slim_text { 80 } else { 100 })));
    }
    m.insert("status".into(), json!(q.status));
    m.insert("position".into(), json!(pos));
    m.insert("partial".into(), json!(q.position().is_some_and(|p| p.partial)));
    m.insert("stale".into(), json!(g.effective_stale_date(q)));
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
    for key in ["origin", "uid", "amended"] {
        if let Some(v) = o.extra.get(key) { m.insert(key.into(), v.clone()); }
    }
    if let Some(oid) = o.id.as_deref().filter(|s| !s.is_empty()) {
        m.insert("id".into(), json!(oid));
    }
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

fn work_brief(
    g: &Graph,
    r: &Record,
    outcome_cap: usize,
    written: &HashSet<&str>,
    compact: bool,
    is_done: bool,
) -> Value {
    let tail_start = r.outcomes.len().saturating_sub(outcome_cap);
    let outcomes: Vec<Value> = r.outcomes[tail_start..].iter().map(outcome_brief).collect();
    let refs: Vec<&str> = r.refs.iter().take(3).map(String::as_str).collect();
    let mut m = Map::new();
    m.insert("id".into(), json!(r.id));
    m.insert("title".into(), json!(r.title));
    if !(compact && is_done && r.title.is_some()) {
        m.insert("text".into(), json!(cut(&r.text, 140)));
    }
    m.insert("status".into(), json!(r.status));
    if !compact {
        let under_title = r.under.as_deref().and_then(|u| g.get(u)).and_then(|q| q.title.clone());
        m.insert("at".into(), json!(r.at));
        m.insert("under".into(), json!(r.under));
        m.insert("under_title".into(), json!(under_title));
    }
    if !r.uses.is_empty() { m.insert("uses".into(), json!(r.uses.iter().take(3).collect::<Vec<_>>())); }
    if let Some(old) = r.replaces.first() {
        m.insert("replaces".into(), json!([{"id":old.id, "why":old.why.as_ref().map(|s| cut(s,100))}]));
    }
    m.insert("latest_date".into(), json!(r.latest_date()));
    if compact && is_done {
        if let Some(goal) = &r.expect { m.insert("expect".into(), json!(cut(goal,80))); }
    } else {
        m.insert("need".into(), json!(r.need.as_deref().map(|s| cut(s, 120))));
        m.insert("expect".into(), json!(r.expect.as_deref().map(|s| cut(s, 120))));
    }
    m.insert("ref".into(), json!(refs));
    m.insert("outcomes".into(), Value::Array(outcomes));
    m.insert("outcome_count".into(), json!(r.outcomes.len()));
    if written.contains(r.id.as_str()) {
        m.insert("in_session".into(), json!(true));
    }
    Value::Object(m)
}

fn milestone_brief(
    g: &Graph,
    r: &Record,
    written: &HashSet<&str>,
    compact: bool,
    primary_focus: Option<&str>,
) -> Value {
    let under_title = r.under.as_deref().and_then(|u| g.get(u)).and_then(|q| q.title.clone());
    let summary_limit = if compact { 80 } else { 120 };
    let fmt = |s: &str| if compact { first_sentence(s, summary_limit) } else { cut(s, summary_limit) };
    let summary = r
        .outcomes
        .last()
        .map(|o| fmt(&o.text))
        .or_else(|| r.need.as_deref().filter(|s| !s.is_empty()).map(fmt))
        .unwrap_or_else(|| fmt(&r.text));
    let same_focus = primary_focus.is_some() && g.home(&r.id) == primary_focus;

    let mut m = Map::new();
    m.insert("id".into(), json!(r.id));
    m.insert("title".into(), json!(r.title));
    m.insert("status".into(), json!(r.status));
    if !(compact && primary_focus.is_some()) {
        m.insert("latest_date".into(), json!(r.latest_date()));
    }
    if !compact {
        m.insert("under".into(), json!(r.under));
        m.insert("under_title".into(), json!(under_title));
    } else if !same_focus {
        if let Some(ut) = under_title {
            m.insert("under_title".into(), json!(ut));
        } else {
            m.insert("under".into(), json!(r.under));
        }
    }
    m.insert("summary".into(), json!(summary));
    if written.contains(r.id.as_str()) {
        m.insert("in_session".into(), json!(true));
    }
    Value::Object(m)
}

fn claim_brief(
    g: &Graph,
    c: &Record,
    written: &HashSet<&str>,
    compact: bool,
    primary_focus: Option<&str>,
) -> Value {
    let (sup, wk) = g.supports_weakens(&c.id);
    let same_focus = compact && primary_focus.is_some() && g.home(&c.id) == primary_focus;
    let mut m = Map::new();
    m.insert("id".into(), json!(c.id));
    m.insert("title".into(), json!(c.title));
    m.insert("text".into(), json!(cut(&c.text, if compact { 120 } else { 140 })));
    m.insert("status".into(), json!(c.status));
    m.insert("at".into(), json!(c.at));
    if !same_focus {
        let under_title = c.under.as_deref().and_then(|u| g.get(u)).and_then(|q| q.title.clone());
        m.insert("under".into(), json!(c.under));
        m.insert("under_title".into(), json!(under_title));
    }
    m.insert("supports".into(), json!(sup));
    m.insert("weakens".into(), json!(wk));
    if written.contains(c.id.as_str()) {
        m.insert("in_session".into(), json!(true));
    }
    Value::Object(m)
}

fn refuted_claim_brief(
    g: &Graph,
    c: &Record,
    written: &HashSet<&str>,
    compact: bool,
    primary_focus: Option<&str>,
) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(c.id));
    m.insert("title".into(), json!(c.title));
    m.insert("text".into(), json!(cut(&c.text, if compact { 100 } else { 140 })));
    m.insert("at".into(), json!(c.at));
    if !compact || g.home(&c.id) != primary_focus {
        m.insert("under".into(), json!(c.under));
    }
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
        "status": d.status,
        "why": d.why.as_deref().map(|s| cut(s, 100)),
        "on": d.on,
        "at": d.at,
    })
}

fn made_decision_brief(g: &Graph, d: &Record, compact: bool, primary_focus: Option<&str>) -> Value {
    let limit = if compact { 90 } else { 140 };
    let mut m = Map::new();
    m.insert("id".into(), json!(d.id));
    m.insert("title".into(), json!(d.title));
    if !compact || d.title.is_none() {
        m.insert("text".into(), json!(cut(&d.text, limit)));
    }
    if let Some(why) = d.why.as_deref().filter(|s| !s.is_empty()) {
        m.insert("why".into(), json!(cut(why, limit)));
    }
    m.insert("by".into(), json!(d.by));
    m.insert("status".into(), json!(d.status));
    m.insert("on".into(), json!(d.on));
    m.insert("at".into(), json!(d.at));
    if !compact || g.home(&d.id) != primary_focus {
        m.insert("under".into(), json!(d.under));
    }
    Value::Object(m)
}

fn sort_questions_open_recent<'a>(list: &mut Vec<&'a Record>) {
    list.sort_by(|a, b| {
        (a.status != "open", std::cmp::Reverse(a.latest_date()), std::cmp::Reverse(a.latest_ts()), a.line)
            .cmp(&(b.status != "open", std::cmp::Reverse(b.latest_date()), std::cmp::Reverse(b.latest_ts()), b.line))
    });
}

struct BranchDetailResult {
    value: Value,
    siblings_total: usize,
    children_total: usize,
    pending_total: usize,
    path_total: usize,
    pending_ids: HashSet<String>,
}

fn branch_detail(
    g: &Graph,
    qid: &str,
    primary: bool,
    compact: bool,
    written: &HashSet<&str>,
) -> BranchDetailResult {
    let running_cap = if primary { if compact { 2 } else { FOCUS_WORK_CAP } } else { 2 };
    let planned_cap = if primary { if compact { 2 } else { FOCUS_WORK_CAP } } else { 2 };
    let done_cap = if primary { if compact { 2 } else { FOCUS_WORK_CAP } } else { 2 };
    let active_outcome_cap = if primary { if compact { 2 } else { FOCUS_OUTCOME_CAP } } else { 1 };
    let done_outcome_cap = if primary { if compact { 1 } else { FOCUS_OUTCOME_CAP } } else { 1 };
    let claim_cap = if compact && primary { 0 } else if primary { 6 } else { 3 };
    let sib_cap = if primary { if compact { 4 } else { SIBLINGS_CAP } } else { 0 };

    let anc = g.ancestors(qid);
    let path_total = anc.len();
    let path: Vec<Value> = anc
        .iter()
        .enumerate()
        .map(|(idx, q)| {
            if compact && idx + 1 < path_total {
                q_stub(g, q, None)
            } else {
                q_brief(g, q)
            }
        })
        .collect();

    let mut sib_recs = g.siblings(qid);
    sort_questions_open_recent(&mut sib_recs);
    let siblings_total = sib_recs.len();
    let siblings_omitted = siblings_total.saturating_sub(sib_cap);
    let siblings: Vec<Value> = sib_recs
        .into_iter()
        .take(sib_cap)
        .map(|q| q_compact(g, q, written, compact))
        .collect();

    let mut child_recs = g.children(qid);
    sort_questions_open_recent(&mut child_recs);
    let children_total = child_recs.len();
    let child_cap = if compact { 4 } else { ROOT_CHILDREN_CAP };
    let children_omitted = children_total.saturating_sub(child_cap);
    let children: Vec<Value> = child_recs
        .into_iter()
        .take(child_cap)
        .map(|c| {
            if compact {
                q_stub(g, c, Some(written))
            } else {
                q_compact(g, c, written, false)
            }
        })
        .collect();

    let rs = g.under(qid);
    let running: Vec<Value> = select_active_works(
        rs.iter().copied().filter(|r| r.kind == "Work" && r.status == "running"),
        running_cap,
        written,
    )
    .into_iter()
    .map(|r| work_brief(g, r, active_outcome_cap, written, compact, false))
    .collect();

    let planned: Vec<Value> = select_active_works(
        rs.iter().copied().filter(|r| r.kind == "Work" && r.status == "planned"),
        planned_cap,
        written,
    )
    .into_iter()
    .map(|r| work_brief(g, r, active_outcome_cap, written, compact, false))
    .collect();

    let mut recent_done: Vec<&Record> = rs
        .iter()
        .copied()
        .filter(|r| r.kind == "Work" && r.status == "done" && !r.outcomes.is_empty())
        .collect();
    recent_done.sort_by(|a, b| (b.latest_date(), b.latest_ts(), b.line).cmp(&(a.latest_date(), a.latest_ts(), a.line)));
    recent_done.truncate(done_cap);
    recent_done.reverse();
    let recent_done: Vec<Value> = recent_done
        .into_iter()
        .map(|r| work_brief(g, r, done_outcome_cap, written, compact, true))
        .collect();

    let claims: Vec<Value> = rs
        .iter()
        .filter(|r| r.kind == "Claim" && r.live() && !g.replaced_by.contains_key(&r.id))
        .take(claim_cap)
        .map(|c| claim_brief(g, c, written, compact, Some(qid)))
        .collect();

    let mut pending_recs: Vec<&Record> = rs
        .iter()
        .copied()
        .filter(|r| r.kind == "Decision" && r.status == "pending")
        .collect();
    pending_recs.sort_by(|a, b| (b.latest_date(), b.latest_ts(), b.line).cmp(&(a.latest_date(), a.latest_ts(), a.line)));
    let pending_total = pending_recs.len();
    let pending_omitted = pending_total.saturating_sub(PENDING_CAP);
    let pending_ids: HashSet<String> = pending_recs.iter().take(PENDING_CAP).map(|d| d.id.clone()).collect();
    let pending: Vec<Value> = pending_recs.into_iter().take(PENDING_CAP).map(decision_brief).collect();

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
    if pending_omitted > 0 {
        m.insert("pending_omitted".into(), json!(pending_omitted));
    }

    BranchDetailResult {
        value: Value::Object(m),
        siblings_total,
        children_total,
        pending_total,
        path_total,
        pending_ids,
    }
}

fn scope_filter(g: &Graph, primary_focus: Option<&str>) -> (&'static str, Option<HashSet<String>>) {
    match primary_focus {
        Some(qid) => ("focus", Some(open_subtree_questions(g, qid))),
        None => ("project", None),
    }
}

fn record_in_scope(g: &Graph, r: &Record, allowed: &Option<HashSet<String>>) -> bool {
    match allowed {
        Some(set) => g.home(&r.id).is_some_and(|h| set.contains(h)),
        None => in_open_branch(g, r),
    }
}

fn build_milestones(
    g: &Graph,
    primary_focus: Option<&str>,
    written: &HashSet<&str>,
    compact: bool,
) -> (&'static str, Vec<Value>) {
    let (scope_name, allowed) = scope_filter(g, primary_focus);
    let done_cap = if compact { COMPACT_MILESTONE_DONE_CAP } else { MILESTONE_DONE_CAP };
    let run_cap = if compact { COMPACT_MILESTONE_RUNNING_CAP } else { MILESTONE_RUNNING_CAP };
    let plan_cap = if compact { COMPACT_MILESTONE_PLANNED_CAP } else { MILESTONE_PLANNED_CAP };

    let mut done: Vec<&Record> = g
        .records
        .values()
        .filter(|r| r.kind == "Work" && r.status == "done" && record_in_scope(g, r, &allowed))
        .collect();
    done.sort_by(|a, b| (b.latest_date(), b.latest_ts(), b.line).cmp(&(a.latest_date(), a.latest_ts(), a.line)));
    done.truncate(done_cap);
    done.reverse();

    let running = select_active_works(
        g.records
            .values()
            .filter(|r| r.kind == "Work" && r.status == "running" && record_in_scope(g, r, &allowed)),
        run_cap,
        written,
    );

    let planned = select_active_works(
        g.records
            .values()
            .filter(|r| r.kind == "Work" && r.status == "planned" && record_in_scope(g, r, &allowed)),
        plan_cap,
        written,
    );

    let items = done
        .into_iter()
        .chain(running)
        .chain(planned)
        .map(|r| milestone_brief(g, r, written, compact, primary_focus))
        .collect();
    (scope_name, items)
}

fn build_key_claims(
    g: &Graph,
    primary_focus: Option<&str>,
    written: &HashSet<&str>,
    compact: bool,
) -> Vec<Value> {
    let (_, allowed) = scope_filter(g, primary_focus);
    let cap = if compact { COMPACT_KEY_CLAIMS_CAP } else { KEY_CLAIMS_CAP };
    let mut cs: Vec<(&Record, bool, usize, usize)> = g
        .records
        .values()
        .filter(|r| {
            r.kind == "Claim"
                && r.live()
                && !g.replaced_by.contains_key(&r.id)
                && record_in_scope(g, r, &allowed)
        })
        .map(|c| {
            let (s, w) = g.supports_weakens(&c.id);
            let direct = primary_focus.is_some_and(|p| g.home(&c.id) == Some(p));
            (c, direct, s, w)
        })
        .collect();
    cs.sort_by(|a, b| {
        (b.1, b.0.latest_date(), b.0.latest_ts(), b.2 + b.3, b.0.line)
            .cmp(&(a.1, a.0.latest_date(), a.0.latest_ts(), a.2 + a.3, a.0.line))
    });
    cs.into_iter()
        .take(cap)
        .map(|(c, _, _, _)| claim_brief(g, c, written, compact, primary_focus))
        .collect()
}

fn build_refuted_claims(
    g: &Graph,
    primary_focus: Option<&str>,
    written: &HashSet<&str>,
    compact: bool,
) -> Vec<Value> {
    let (_, allowed) = scope_filter(g, primary_focus);
    let mut cs: Vec<(&Record, bool)> = g
        .records
        .values()
        .filter(|r| {
            r.kind == "Claim"
                && r.status == "refuted"
                && !g.replaced_by.contains_key(&r.id)
                && record_in_scope(g, r, &allowed)
        })
        .map(|c| (c, primary_focus.is_some_and(|p| g.home(&c.id) == Some(p))))
        .collect();
    cs.sort_by(|a, b| (b.1, b.0.latest_date(), b.0.latest_ts(), b.0.line).cmp(&(a.1, a.0.latest_date(), a.0.latest_ts(), a.0.line)));
    cs.into_iter()
        .take(REFUTED_CLAIMS_CAP)
        .map(|(c, _)| refuted_claim_brief(g, c, written, compact, primary_focus))
        .collect()
}

fn build_recent_decisions(g: &Graph, primary_focus: Option<&str>, compact: bool) -> Vec<Value> {
    let (_, allowed) = scope_filter(g, primary_focus);
    let mut ds: Vec<(&Record, bool)> = g
        .records
        .values()
        .filter(|r| r.kind == "Decision" && r.status == "made" && record_in_scope(g, r, &allowed))
        .map(|d| (d, primary_focus.is_some_and(|p| g.home(&d.id) == Some(p))))
        .collect();
    ds.sort_by(|a, b| (b.1, b.0.latest_date(), b.0.latest_ts(), b.0.line).cmp(&(a.1, a.0.latest_date(), a.0.latest_ts(), a.0.line)));
    if let Some(i) = ds.iter().position(|(d,_)| d.by.as_deref()==Some("user")) {
        ds[..=i].rotate_right(1);
    }
    ds.into_iter()
        .take(RECENT_DECISIONS_CAP)
        .map(|(d, _)| made_decision_brief(g, d, compact, primary_focus))
        .collect()
}

fn missing_position(id: &str, refs: &str) -> String {
    format!("질문 `{id}`에 결과가 있는데 현재 입장(position)이 없습니다 — `rgraph position {id} \"…\" --covers {refs}`")
}

/// Names the results in `waiting` that `q`'s position has not taken in. The `--hold` it offers
/// covers only those, so results recorded since stay unreviewed.
pub fn unreviewed_notice(q: &Record, waiting: &[(&Record, usize, &Outcome)]) -> Option<String> {
    const NAMED: usize = 5;
    if waiting.is_empty() {
        return None;
    }
    let id = &q.id;
    let named: Vec<String> = waiting.iter().take(NAMED).map(|(w, idx, o)| format!("{}@{}",o.qualified_ref(&w.id, *idx),crate::graph::outcome_hash(o))).collect();
    if q.positions.is_empty() {
        return Some(missing_position(id,&named.join(",")));
    }
    let more = if waiting.len() > NAMED { format!(" (먼저 {NAMED}개)") } else { String::new() };
    Some(format!(
        "질문 `{id}`의 입장에 아직 반영하지 않은 결과 {}개{more} — 그대로면 `rgraph position {id} --hold --covers {}`, 바뀌었으면 같은 범위에서 --hold를 새 입장 문장으로 교체",
        waiting.len(),
        named.join(",")
    ))
}

/// What the position of an open Question still owes its results, with the command that settles it.
fn position_due(g: &Graph, q: &Record) -> Option<String> {
    if q.kind != "Question" || q.status != "open" {
        return None;
    }
    let id = &q.id;
    if q.positions.is_empty() {
        return g.latest_outcome_date(id).map(|_| missing_position(id,&g.review_refs(q)));
    }
    let settle = format!("검토 후 `rgraph position {id} --hold --covers {}` 또는 같은 범위로 새 입장",g.review_refs(q));
    match g.effective_stale(q)? {
        StaleReason::Direct(_) => unreviewed_notice(q, &g.unreviewed_direct_outcomes(q)),
        StaleReason::Amended(date) => Some(format!("질문 `{id}`에서 확인한 결과({date})가 그 뒤 수정되었습니다 — {settle}")),
        StaleReason::Ancestor(date) => Some(format!("질문 `{id}`의 입장이 하위 질문의 최신 결과({date})보다 오래되었습니다 — {settle}")),
    }
}

fn build_wrap(g: &Graph, current: Option<&Session>, touched_ids: &[String]) -> Vec<String> {
    let Some(s) = current else { return Vec::new() };
    let mut wrap = Vec::new();
    wrap.extend(touched_ids.iter().filter_map(|qid| position_due(g, g.get(qid)?)));
    for wid in s.ids("write") {
        if let Some(w) = g.get(&wid).filter(|r| r.kind == "Work" && r.status == "running" && r.outcomes.is_empty()) {
            wrap.push(format!("진행 중인 작업 `{}`에 아직 outcome이 없습니다", w.id));
        }
    }
    wrap
}

fn write_summary(r: &Record) -> String {
    r.outcomes
        .last()
        .map(|o| cut(&o.text, 120))
        .or_else(|| r.position().map(|p| cut(&p.text, 120)))
        .unwrap_or_else(|| cut(&r.text, 120))
}

struct TrimContext {
    focus_siblings_total: usize,
    focus_children_total: usize,
    focus_pending_total: usize,
    focus_path_total: usize,
    project_pending_total: usize,
    root_children_totals: HashMap<String, usize>,
    has_focus: bool,
    compact: bool,
}

fn set_omitted_count(obj: &mut Map<String, Value>, key: &str, total: usize, current_len: usize) {
    let missing = total.saturating_sub(current_len);
    if missing > 0 {
        obj.insert(key.into(), json!(missing));
    } else {
        obj.remove(key);
    }
}

fn sync_omitted_counts(root: &mut Value, ctx: &TrimContext) {
    if let Some(f0) = root
        .get_mut("focus")
        .and_then(Value::as_array_mut)
        .and_then(|a| a.first_mut())
        .and_then(Value::as_object_mut)
    {
        if let Some(n) = f0.get("siblings").and_then(Value::as_array).map(Vec::len) {
            set_omitted_count(f0, "siblings_omitted", ctx.focus_siblings_total, n);
        }
        if let Some(n) = f0.get("children").and_then(Value::as_array).map(Vec::len) {
            set_omitted_count(f0, "children_omitted", ctx.focus_children_total, n);
        }
        if let Some(n) = f0.get("pending_decisions").and_then(Value::as_array).map(Vec::len) {
            set_omitted_count(f0, "pending_omitted", ctx.focus_pending_total, n);
        }
        if let Some(n) = f0.get("path").and_then(Value::as_array).map(Vec::len) {
            set_omitted_count(f0, "path_omitted", ctx.focus_path_total, n);
        }
    }
    if let Some(obj) = root.as_object_mut() {
        if let Some(n) = obj.get("project_pending").and_then(Value::as_array).map(Vec::len) {
            set_omitted_count(obj, "project_pending_omitted", ctx.project_pending_total, n);
        }
    }
    if let Some(roots) = root.get_mut("roots").and_then(Value::as_array_mut) {
        for r in roots.iter_mut() {
            let Some(obj) = r.as_object_mut() else { continue };
            let Some(id) = obj.get("id").and_then(Value::as_str).map(str::to_string) else { continue };
            let Some(kids_len) = obj.get("children").and_then(Value::as_array).map(Vec::len) else { continue };
            if let Some(&total) = ctx.root_children_totals.get(&id) {
                set_omitted_count(obj, "children_omitted", total, kids_len);
            }
        }
    }
}

fn rendered_size(root: &mut Value, ctx: &TrimContext, omitted: &[String]) -> usize {
    sync_omitted_counts(root, ctx);
    if let Some(obj) = root.as_object_mut() {
        if omitted.is_empty() {
            obj.remove("omitted");
        } else {
            obj.insert("omitted".into(), json!(omitted));
        }
    }
    size(&base::dumps(root, false)) + 1
}

fn is_in_session(v: &Value) -> bool {
    v.get("in_session").and_then(Value::as_bool).unwrap_or(false)
}

fn active_work_rank<'a>(g: &'a Graph, v: &Value) -> (bool, &'a str, usize) {
    let in_s = is_in_session(v);
    let Some(id) = v.get("id").and_then(Value::as_str) else { return (in_s, "", 0) };
    match g.get(id) {
        Some(r) => (in_s, r.latest_date(), r.line),
        None => (in_s, "", 0),
    }
}

fn drop_lowest_priority_work(
    g: &Graph,
    arr: &mut Vec<Value>,
    keep: usize,
    status_filter: Option<&str>,
) -> bool {
    let matches = |v: &Value| status_filter.is_none_or(|s| v.get("status").and_then(Value::as_str) == Some(s));
    if arr.iter().filter(|v| matches(v)).count() <= keep {
        return false;
    }
    let idx = arr
        .iter()
        .enumerate()
        .filter(|(_, v)| matches(v))
        .min_by(|(_, a), (_, b)| active_work_rank(g, a).cmp(&active_work_rank(g, b)))
        .map(|(i, _)| i);
    if let Some(i) = idx {
        arr.remove(i);
        return true;
    }
    false
}

fn drop_only_non_overlap_peer(arr: &mut Vec<Value>, keep: usize) -> bool {
    if arr.len() <= keep {
        return false;
    }
    let idx = arr
        .iter()
        .rposition(|v| !v.get("overlap").and_then(Value::as_bool).unwrap_or(false));
    if let Some(i) = idx {
        arr.remove(i);
        return true;
    }
    false
}

fn pop_top(root: &mut Value, field: &str, keep: usize, remove_empty: bool) -> bool {
    let shrunk = if let Some(arr) = root.get_mut(field).and_then(Value::as_array_mut) {
        if arr.len() > keep {
            arr.pop();
            true
        } else {
            false
        }
    } else {
        false
    };
    if shrunk && remove_empty {
        let empty = root.get(field).and_then(Value::as_array).is_some_and(Vec::is_empty);
        if empty {
            if let Some(obj) = root.as_object_mut() {
                obj.remove(field);
            }
        }
    }
    shrunk
}

fn focus0_arr<'a>(root: &'a mut Value, field: &str) -> Option<&'a mut Vec<Value>> {
    root.get_mut("focus")?
        .as_array_mut()?
        .first_mut()?
        .get_mut(field)?
        .as_array_mut()
}

fn root0_children(root: &mut Value) -> Option<&mut Vec<Value>> {
    root.get_mut("roots")?
        .as_array_mut()?
        .first_mut()?
        .get_mut("children")?
        .as_array_mut()
}

fn pop_focus0(root: &mut Value, field: &str, keep: usize) -> bool {
    if let Some(arr) = focus0_arr(root, field) {
        if arr.len() > keep {
            arr.pop();
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MilestoneTrim {
    AboveFloor,
    Emergency,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrimOutcome {
    None,
    DemotedSecondaryFocus,
    Trimmed,
}

fn trim_milestone_one(g: &Graph, arr: &mut Vec<Value>, mode: MilestoneTrim) -> bool {
    if drop_lowest_priority_work(g, arr, MILESTONE_FLOOR_DONE, Some("done"))
        || drop_lowest_priority_work(g, arr, MILESTONE_FLOOR_PLANNED, Some("planned"))
        || drop_lowest_priority_work(g, arr, MILESTONE_FLOOR_RUNNING, Some("running"))
    {
        return true;
    }
    if mode == MilestoneTrim::AboveFloor {
        return false;
    }
    if drop_lowest_priority_work(g, arr, 1, Some("running"))
        || drop_lowest_priority_work(g, arr, 0, Some("done"))
        || drop_lowest_priority_work(g, arr, 0, Some("planned"))
    {
        return true;
    }
    if !arr.is_empty() {
        arr.remove(0);
        return true;
    }
    false
}

fn shrink_prose_field(obj: &mut Map<String, Value>, key: &str, keep_short: bool) -> bool {
    let Some(s) = obj.get(key).and_then(Value::as_str) else { return false };
    let chars = base::len(s);
    if chars <= 24 {
        if keep_short {
            return false;
        }
        obj.remove(key);
        return true;
    }
    obj.insert(key.into(), json!(cut(s, chars / 2)));
    true
}

fn shrink_question_prose(q: &mut Value) -> bool {
    let Some(obj) = q.as_object_mut() else { return false };
    if let Some(pos) = obj.get_mut("position").and_then(Value::as_object_mut) {
        if shrink_prose_field(pos, "text", false) {
            if !pos.contains_key("text") {
                obj.insert("position".into(), Value::Null);
            }
            return true;
        }
        obj.insert("position".into(), Value::Null);
        return true;
    }
    if shrink_prose_field(obj, "text", false) {
        return true;
    }
    shrink_prose_field(obj, "title", true)
}

fn demote_secondary_focus(g: &Graph, root: &mut Value, omitted: &mut Vec<String>) -> bool {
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
    let Some(qid) = demoted_id else { return false };
    if let Some(q) = g.get(&qid) {
        if let Some(tq) = root.get_mut("touched_questions").and_then(Value::as_array_mut) {
            tq.insert(0, json!({"id": q.id, "title": q.title, "status": q.status}));
        }
    }
    true
}

fn trim_peripheral_session(root: &mut Value) -> bool {
    for (field, keep) in [("browsed", 0), ("touched_questions", 0), ("session_writes", 0)] {
        if pop_top(root, field, keep, false) {
            return true;
        }
    }
    root.get_mut("other_sessions")
        .and_then(Value::as_array_mut)
        .is_some_and(|peers| drop_only_non_overlap_peer(peers, 2))
}

fn trim_secondary_map(root: &mut Value, ctx: &TrimContext) -> bool {
    if pop_focus0(root, "children", 0) {
        return true;
    }
    if let Some(obj) = root.as_object_mut() {
        if let Some(n) = obj.get("project_pending").and_then(Value::as_array).map(Vec::len) {
            set_omitted_count(obj, "project_pending_omitted", ctx.project_pending_total, n);
        }
    }
    if let Some(roots) = root.get_mut("roots").and_then(Value::as_array_mut) {
        if roots.len() > 8 {
            roots.truncate(1 + (roots.len() - 1) / 2);
            return true;
        }
        if roots.len() > 1 {
            roots.pop();
            return true;
        }
    }
    let root_kids_keep = if ctx.has_focus { 0 } else { 4 };
    if let Some(kids) = root0_children(root) {
        if kids.len() > root_kids_keep {
            kids.pop();
            return true;
        }
    }
    if pop_top(root, "frontier", 1, false) {
        return true;
    }
    pop_top(root, "project_pending", if ctx.has_focus { 0 } else { 2 }, false)
}

fn trim_secondary_evidence(root: &mut Value) -> bool {
    if let Some(path) = focus0_arr(root, "path") {
        if path.len() > 3 {
            path.remove(1);
            return true;
        }
    }
    for field in ["recent_done", "planned", "running"] {
        if let Some(works) = focus0_arr(root, field) {
            for w in works.iter_mut() {
                if let Some(outs) = w.get_mut("outcomes").and_then(Value::as_array_mut) {
                    if outs.len() > 1 {
                        outs.remove(0);
                        return true;
                    }
                }
            }
        }
    }
    if pop_focus0(root, "claims", 0) {
        return true;
    }
    for (field, keep, rm_empty) in [
        ("refuted_claims", 1, true),
        ("recent_decisions", 1, true),
        ("key_claims", 2, false),
    ] {
        if pop_top(root, field, keep, rm_empty) {
            return true;
        }
    }
    false
}

fn trim_siblings_and_pending(root: &mut Value) -> bool {
    if pop_focus0(root, "siblings", 2) {
        return true;
    }
    for field in ["refuted_claims", "recent_decisions"] {
        if pop_top(root, field, 0, true) {
            return true;
        }
    }
    if let Some(path) = focus0_arr(root, "path") {
        if path.len() > 2 {
            path.remove(1);
            return true;
        }
    }
    if pop_focus0(root, "pending_decisions", 2) || pop_top(root, "wrap", 2, false) {
        return true;
    }
    if root
        .get_mut("other_sessions")
        .and_then(Value::as_array_mut)
        .is_some_and(|peers| drop_only_non_overlap_peer(peers, 0))
    {
        return true;
    }
    pop_focus0(root, "siblings", 0) || pop_focus0(root, "pending_decisions", 1)
}

fn trim_focus_works(g: &Graph, root: &mut Value) -> bool {
    if let Some(arr) = focus0_arr(root, "recent_done") {
        if drop_lowest_priority_work(g, arr, 1, None) {
            return true;
        }
        for w in arr.iter_mut() {
            if let Some(obj) = w.as_object_mut() {
                if obj.remove("need").is_some() || obj.remove("expect").is_some() {
                    return true;
                }
            }
        }
    }
    focus0_arr(root, "planned").is_some_and(|arr| drop_lowest_priority_work(g, arr, 1, None))
        || focus0_arr(root, "running").is_some_and(|arr| drop_lowest_priority_work(g, arr, 1, None))
}

fn trim_milestones(g: &Graph, root: &mut Value, mode: MilestoneTrim) -> bool {
    root.get_mut("milestones")
        .and_then(Value::as_array_mut)
        .is_some_and(|ms| trim_milestone_one(g, ms, mode))
}

fn strip_compact_done_milestone_summary(root: &mut Value, ctx: &TrimContext) -> bool {
    if !ctx.compact {
        return false;
    }
    if let Some(ms) = root.get_mut("milestones").and_then(Value::as_array_mut) {
        for m in ms.iter_mut() {
            let is_done = m.get("status").and_then(Value::as_str) == Some("done");
            let has_title = m.get("title").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
            if is_done && has_title {
                if let Some(obj) = m.as_object_mut() {
                    if obj.remove("summary").is_some() {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn trim_emergency(g: &Graph, root: &mut Value, ctx: &TrimContext, omitted: &mut Vec<String>) -> bool {
    if omitted.len() > 1 {
        *omitted = vec!["예산 초과로 일부 항목 생략 — rgraph scope/show로 조회".to_string()];
        return true;
    }
    if strip_compact_done_milestone_summary(root, ctx) {
        return true;
    }
    if let Some(path) = focus0_arr(root, "path") {
        if path.len() > 1 {
            path.remove(0);
            return true;
        }
    }
    for field in ["session_written_ids", "key_claims", "wrap", "project_pending", "other_sessions", "frontier"] {
        if pop_top(root, field, 0, field == "frontier") {
            return true;
        }
    }
    if let Some(kids) = root0_children(root) {
        if !kids.is_empty() {
            kids.pop();
            return true;
        }
    }
    if trim_milestones(g, root, MilestoneTrim::Emergency) {
        return true;
    }
    for field in ["recent_done", "planned", "running", "pending_decisions"] {
        if pop_focus0(root, field, 0) {
            return true;
        }
    }
    if let Some(leaf) = focus0_arr(root, "path").and_then(|p| p.first_mut()) {
        if shrink_question_prose(leaf) {
            return true;
        }
    }
    if let Some(r0) = root.get_mut("roots").and_then(Value::as_array_mut).and_then(|r| r.first_mut()) {
        if shrink_question_prose(r0) {
            return true;
        }
    }
    if pop_top(root, "roots", 0, false) {
        return true;
    }
    if !omitted.is_empty() {
        omitted.clear();
        return true;
    }
    false
}

fn trim_one_step(g: &Graph, root: &mut Value, ctx: &TrimContext, omitted: &mut Vec<String>) -> TrimOutcome {
    if demote_secondary_focus(g, root, omitted) {
        return TrimOutcome::DemotedSecondaryFocus;
    }
    if trim_peripheral_session(root) || trim_secondary_map(root, ctx) || trim_secondary_evidence(root)
        || trim_milestones(g, root, MilestoneTrim::AboveFloor) || trim_siblings_and_pending(root) {
        return TrimOutcome::Trimmed;
    }
    if pop_top(root,"changed_since_previous_prompt",1,false) || pop_top(root,"continuity",7,false) {
        if !omitted.iter().any(|s| s=="일부 변경·맥락 생략") { omitted.push("일부 변경·맥락 생략".into()); }
        return TrimOutcome::Trimmed;
    }
    if trim_focus_works(g,root) { return TrimOutcome::Trimmed; }
    for key in ["continuity","changed_since_previous_prompt"] {
        if pop_top(root,key,1,false) {
            if !omitted.iter().any(|k| k==key) { omitted.push(key.into()); }
            return TrimOutcome::Trimmed;
        }
    }
    let trimmed = trim_emergency(g, root, ctx, omitted);
    if trimmed { TrimOutcome::Trimmed } else { TrimOutcome::None }
}

fn bounded_fallback_session(session: &Value) -> Value {
    let Some(obj) = session.as_object() else { return Value::Null };
    let mut out = Map::new();
    for key in ["mode", "short", "agent"] {
        if let Some(v) = obj.get(key) {
            out.insert(key.into(), v.clone());
        }
    }
    for key in ["question", "primary_focus"] {
        match obj.get(key).and_then(Value::as_str) {
            Some(s) if s.len() <= 120 => {
                out.insert(key.into(), json!(s));
            }
            _ => {
                out.insert(key.into(), Value::Null);
            }
        }
    }
    Value::Object(out)
}

fn enforce_budget(g: &Graph, root: &mut Value, ctx: &TrimContext, budget: usize) {
    let mut omitted: Vec<String> = Vec::new();
    if rendered_size(root, ctx, &omitted) <= budget {
        return;
    }

    let mut trimmed_after_focus = false;
    while rendered_size(root, ctx, &omitted) > budget {
        match trim_one_step(g, root, ctx, &mut omitted) {
            TrimOutcome::None => break,
            TrimOutcome::DemotedSecondaryFocus => {}
            TrimOutcome::Trimmed => trimmed_after_focus = true,
        }
    }

    if trimmed_after_focus && !omitted.iter().any(|s| s.contains("예산")) {
        let note = "예산 한도 맞춤을 위해 일부 항목 생략 — rgraph scope/show로 조회".to_string();
        omitted.push(note);
        while rendered_size(root, ctx, &omitted) > budget {
            if trim_one_step(g, root, ctx, &mut omitted) == TrimOutcome::None {
                omitted.clear();
                break;
            }
        }
    }

    if rendered_size(root, ctx, &omitted) > budget {
        let proj = root
            .get("graph")
            .and_then(|x| x.get("project"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let session = bounded_fallback_session(root.get("session").unwrap_or(&Value::Null));
        *root = json!({
            "graph": {"project": cut(proj, 60)},
            "session": session,
            "wrap": [],
            "milestones": [],
            "roots": [],
            "focus": [],
            "omitted": ["예산 초과 — rgraph scope/show"],
        });
        for key in ["omitted", "wrap", "milestones", "roots", "focus"] {
            if size(&base::dumps(root, false)) + 1 <= budget {
                break;
            }
            if let Some(obj) = root.as_object_mut() {
                obj.remove(key);
            }
        }
    }
}

fn pin_focused_root_first<'a>(g: &Graph, root_recs: &mut Vec<&'a Record>, primary: Option<&str>) {
    let focused_root_id = primary.and_then(|qid| g.ancestors(qid).first().map(|q| q.id.as_str()));
    if let Some(frid) = focused_root_id {
        if let Some(pos) = root_recs.iter().position(|r| r.id == frid) {
            let focused = root_recs.remove(pos);
            root_recs.insert(0, focused);
        }
    }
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
    let primary = detail_ids.first().map(|s| s.as_str());

    let mut focus_results: Vec<BranchDetailResult> = detail_ids
        .iter()
        .enumerate()
        .map(|(idx, id)| branch_detail(g, id, idx == 0, compact, &written_set))
        .collect();

    let focus_pending_ids: HashSet<String> = focus_results
        .first()
        .map(|r| r.pending_ids.clone())
        .unwrap_or_default();

    let (focus_siblings_total, focus_children_total, focus_pending_total, focus_path_total) =
        focus_results
            .first()
            .map(|r| (r.siblings_total, r.children_total, r.pending_total, r.path_total))
            .unwrap_or((0, 0, 0, 0));
    let focus: Vec<Value> = focus_results.drain(..).map(|r| r.value).collect();

    let mut root_recs = g.roots();
    pin_focused_root_first(g, &mut root_recs, primary);

    let mut root_children_totals: HashMap<String, usize> = HashMap::new();
    let roots: Vec<Value> = root_recs
        .into_iter()
        .enumerate()
        .map(|(idx, q)| {
            let is_unrelated_compact = compact && has_focus && idx > 0;
            if is_unrelated_compact {
                return q_stub(g, q, None);
            }
            let mut kids = g.children(&q.id);
            sort_questions_open_recent(&mut kids);
            let total_kids = kids.len();
            root_children_totals.insert(q.id.clone(), total_kids);
            let child_cap = if compact && has_focus { 4 } else { ROOT_CHILDREN_CAP };
            let children_omitted = total_kids.saturating_sub(child_cap);
            let shown: Vec<Value> = kids
                .into_iter()
                .take(child_cap)
                .map(|c| {
                    if compact && has_focus {
                        q_stub(g, c, Some(&written_set))
                    } else {
                        q_compact(g, c, &written_set, false)
                    }
                })
                .collect();
            let mut m = Map::new();
            m.insert("id".into(), json!(q.id));
            m.insert("title".into(), json!(q.title));
            m.insert("text".into(), json!(cut(&q.text, 120)));
            m.insert("status".into(), json!(q.status));
            if !(compact && has_focus) {
                m.insert(
                    "position".into(),
                    json!(q.position().map(|p| json!({"at": p.at, "text": cut(&p.text, 140)}))),
                );
            }
            m.insert("stale".into(), json!(g.effective_stale_date(q)));
            m.insert("children".into(), Value::Array(shown));
            if children_omitted > 0 {
                m.insert("children_omitted".into(), json!(children_omitted));
            }
            Value::Object(m)
        })
        .collect();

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
        .map(|r| {
            json!({
                "id": r.id,
                "title": r.title,
                "kind": r.kind,
                "status": r.status,
                "under": r.under,
                "summary": write_summary(r),
            })
        })
        .collect();

    let my_touched_set: HashSet<&str> = touched_ids.iter().map(String::as_str).collect();
    let sessions = sessions::all_sessions(&g.path);
    // A bounded delta relative to the previous prompt, never a fabricated visual-view checkpoint.
    let mut changed = Vec::new();
    if let (Some(s),Some(id)) = (current,primary) {
        let mut prompts = s.events.iter().rev().filter(|e| matches!(e.e.as_str(),"seen"|"on"|"joined"|"write"));
        let since = match prompts.next() {
            Some(e) if e.e=="on" => Some(e),
            _ => prompts.find(|e| e.e=="seen" || e.e=="on"),
        };
        if let Some(since) = since {
            let mut updates: Vec<_> = sessions.iter().flat_map(|peer| peer.events.iter())
                .filter(|e| e.e=="write" && e.t>since.t && !e.maintenance).collect();
            updates.sort_by(|a,b| b.t.cmp(&a.t));
            let mut seen = HashSet::new();
            for r in updates.iter().flat_map(|e| &e.ids).filter_map(|i| g.get(i))
                .filter(|r| g.home(&r.id)==Some(id) && seen.insert(&r.id)).take(4) {
                changed.push(json!({"id":r.id,"status":r.status,"summary":write_summary(r)}));
            }
        }
    }
    let mut peer_rows: Vec<(bool, String, Value)> = sessions
        .into_iter()
        .filter(|s| s.on() && is_recent_session(s) && current.is_none_or(|c| c.key != s.key))
        .map(|s| {
            let of = session_focus(g, &s);
            let overlap = of.touched.iter().any(|q| my_touched_set.contains(q.as_str()));
            let last_t = s.events.last().map(|e| e.t.clone()).unwrap_or_default();
            let v = json!({
                "short": s.key.short(),
                "agent": s.current().map(|n| n.agent.name()),
                "where": of.active.iter().take(3).cloned().collect::<Vec<_>>(),
                "overlap": overlap,
            });
            (overlap, last_t, v)
        })
        .collect();
    peer_rows.sort_by(|a, b| (b.0, b.1.as_str()).cmp(&(a.0, a.1.as_str())));
    let other_sessions: Vec<Value> = peer_rows
        .into_iter()
        .take(OTHER_SESSIONS_CAP)
        .map(|(_, _, v)| v)
        .collect();

    let wrap = build_wrap(g, current, &touched_ids);
    let (milestones_scope, milestones) = build_milestones(g, primary, &written_set, compact);
    let key_claims = build_key_claims(g, primary, &written_set, compact);
    let refuted_claims = build_refuted_claims(g, primary, &written_set, compact);
    let recent_decisions = build_recent_decisions(g, primary, compact);
    let project_pending_cap = if compact && has_focus { 4 } else { PENDING_CAP };
    let mut project_pending_recs: Vec<&Record> = g
        .records
        .values()
        .filter(|r| {
            r.kind == "Decision"
                && r.status == "pending"
                && in_open_branch(g, r)
                && !(compact && has_focus && focus_pending_ids.contains(&r.id))
        })
        .collect();
    project_pending_recs.sort_by(|a, b| (b.latest_date(), b.latest_ts(), b.line).cmp(&(a.latest_date(), a.latest_ts(), a.line)));
    let project_pending_total = project_pending_recs.len();
    let project_pending_omitted = project_pending_total.saturating_sub(project_pending_cap);
    let project_pending: Vec<Value> = project_pending_recs
        .into_iter()
        .take(project_pending_cap)
        .map(decision_brief)
        .collect();

    // When this conversation has no explicit session focus (`focus: []`), surface the active open
    // project frontier separately so read-only / sessionless callers still see live leaf branches
    // without breaking the semantic guarantee that `focus` belongs to this conversation.
    let frontier: Vec<Value> = if !has_focus {
        let cap = if compact { 1 } else { 2 };
        crate::text::frontier_questions(g)
            .into_iter()
            .filter(|q| g.under(&q.id).iter().any(|c| c.kind != "Question"))
            .take(cap)
            .map(|q| {
                let anc: Vec<Value> = g.ancestors(&q.id).into_iter().map(|a| q_stub(g, a, None)).collect();
                let rs = g.under(&q.id);
                let running_n = rs.iter().filter(|r| r.kind == "Work" && r.status == "running").count();
                let planned_n = rs.iter().filter(|r| r.kind == "Work" && r.status == "planned").count();
                let pending_n = rs.iter().filter(|r| r.kind == "Decision" && r.status == "pending").count();
                let unreviewed_n = g.unreviewed_direct_outcomes(q).len();
                let mut fm = Map::new();
                fm.insert("question".into(), json!(q.id));
                fm.insert("title".into(), json!(q.title));
                fm.insert("status".into(), json!(q.status));
                fm.insert("path".into(), Value::Array(anc));
                fm.insert(
                    "position".into(),
                    json!(q.position().map(|p| json!({"at": p.effective_at(), "text": first_sentence(&p.text, 120)}))),
                );
                fm.insert("stale".into(), json!(g.effective_stale_date(q)));
                if unreviewed_n > 0 {
                    fm.insert("unreviewed_outcomes".into(), json!(unreviewed_n));
                }
                fm.insert("counts".into(), json!({"running": running_n, "planned": planned_n, "pending": pending_n}));
                Value::Object(fm)
            })
            .collect()
    } else {
        Vec::new()
    };

    let mut m = Map::new();
    m.insert(
        "graph".into(),
        json!({
            "path": g.path,
            "project": cut(&g.project, 120),
            "counts": counts,
            "latest_date": g.latest_date(),
        }),
    );
    m.insert(
        "session".into(),
        json!(current.map(|s| json!({
            "mode": "on",
            "short": s.key.short(),
            "agent": s.current().map(|n| n.agent.name()),
            "question": s.question(),
            "primary_focus": primary,
        }))),
    );
    if !changed.is_empty() { m.insert("changed_since_previous_prompt".into(),json!(changed)); }
    if current.is_some_and(Session::hook_unconfirmed) { m.insert("prompt_hook_unconfirmed".into(), json!(true)); }
    if let Some(id) = primary {
        m.insert("continuity".into(), json!(crate::text::continuity(g,id)));
    }
    m.insert("wrap".into(), Value::Array(wrap.into_iter().map(Value::String).collect()));
    m.insert("milestones_scope".into(), json!(milestones_scope));
    m.insert("milestones".into(), Value::Array(milestones));
    m.insert("key_claims".into(), Value::Array(key_claims));
    if !refuted_claims.is_empty() {
        m.insert("refuted_claims".into(), Value::Array(refuted_claims));
    }
    if !recent_decisions.is_empty() {
        m.insert("recent_decisions".into(), Value::Array(recent_decisions));
    }
    m.insert("project_pending".into(), Value::Array(project_pending));
    if project_pending_omitted > 0 {
        m.insert("project_pending_omitted".into(), json!(project_pending_omitted));
    }
    if !frontier.is_empty() {
        m.insert("frontier".into(), Value::Array(frontier));
    }
    m.insert("other_sessions".into(), Value::Array(other_sessions));
    if !compact {
        m.insert("session_written_ids".into(), json!(all_written_ids));
    }
    m.insert("touched_questions".into(), Value::Array(touched_questions));
    m.insert("browsed".into(), Value::Array(browsed));
    m.insert("roots".into(), Value::Array(roots));
    m.insert("session_writes".into(), Value::Array(session_writes));
    m.insert("focus".into(), Value::Array(focus));

    let ctx = TrimContext {
        focus_siblings_total,
        focus_children_total,
        focus_pending_total,
        focus_path_total,
        project_pending_total,
        root_children_totals,
        has_focus,
        compact,
    };
    if let Some(status) = crate::workspace::status(&g.path) { m.insert("workspace".into(), status); }
    let mut root = Value::Object(m);
    enforce_budget(
        g,
        &mut root,
        &ctx,
        if compact { WHERE_COMPACT_BUDGET } else { WHERE_JSON_BUDGET },
    );
    root
}

pub fn render_text(g: &Graph, current: Option<&Session>) -> String {
    let mut out = Vec::new();
    let proj = if g.project.is_empty() { &g.path } else { &g.project };
    match current {
        Some(s) => out.push(format!("현재 위치 — {proj} (연구 모드 {}, 대화 {})", s.state(), s.key.short())),
        None => out.push(format!("현재 위치 — {proj} (연구 모드 꺼짐)")),
    }

    let written_ids: Vec<String> = current.map(|s| s.ids("write")).unwrap_or_default();
    let written_set: HashSet<&str> = written_ids.iter().map(String::as_str).collect();
    let focus_info = current.map(|s| session_focus(g, s));
    let active_ids: Vec<String> = focus_info.as_ref().map(|f| f.active.clone()).unwrap_or_default();
    let touched_ids: Vec<String> = focus_info.as_ref().map(|f| f.touched.clone()).unwrap_or_default();

    if active_ids.is_empty() {
        out.push("이 대화의 초점 질문이 아직 지정되지 않았습니다.".to_string());
        for r in g.roots() {
            let pos = r
                .position()
                .map_or_else(|| "입장 없음".to_string(), |p| format!("{} {}", p.at, first_sentence(&p.text, 90)));
            out.push(format!("- 루트 {} [{}] {} — {pos}", label(r), r.status, cut(&r.text, 80)));
            for c in g.children(&r.id) {
                let cp = c
                    .position()
                    .map_or_else(|| "입장 없음".to_string(), |p| format!("{} {}", p.at, first_sentence(&p.text, 80)));
                let stale = if g.effective_stale_date(c).is_some() { " [낡음]" } else { "" };
                out.push(format!("  - {} [{}]{stale} {cp}", label(c), c.status));
            }
        }
        if let Some(top) = crate::text::frontier_questions(g)
            .into_iter()
            .find(|q| g.under(&q.id).iter().any(|c| c.kind != "Question"))
        {
            let crumbs: Vec<String> = g.ancestors(&top.id).iter().map(|q| label(q)).collect();
            let pos = top
                .position()
                .map_or_else(|| "입장 없음".to_string(), |p| format!("{} {}", p.effective_at(), first_sentence(&p.text, 90)));
            out.push(format!("\n활성 최전선(프로젝트 기준): {} — {pos}", crumbs.join(" › ")));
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
                let stale = if g.effective_stale_date(q).is_some() { " [낡음]" } else { "" };
                let pos = q
                    .position()
                    .map_or_else(|| "입장 없음".to_string(), |p| format!("{} 입장{stale}: {}", p.at, first_sentence(&p.text, 100)));
                out.push(format!("- {} [{}] {} ({pos})", label(q), q.status, cut(&q.text, 90)));
            }
            let sibs = g.siblings(qid);
            if !sibs.is_empty() {
                let s_line: Vec<String> = sibs
                    .iter()
                    .take(SIBLINGS_CAP)
                    .map(|q| format!("{} [{}]", label(q), q.status))
                    .collect();
                out.push(format!("형제 갈래: {}", s_line.join(" · ")));
            }
            let rs = g.under(qid);
            let running_works = select_active_works(
                rs.iter().copied().filter(|r| r.kind == "Work" && r.status == "running"),
                FOCUS_WORK_CAP,
                &written_set,
            );
            let planned_works = select_active_works(
                rs.iter().copied().filter(|r| r.kind == "Work" && r.status == "planned"),
                FOCUS_WORK_CAP,
                &written_set,
            );
            for w in running_works.into_iter().chain(planned_works) {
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
        let rest: Vec<String> = fi
            .touched
            .iter()
            .filter(|q| !shown.contains(q.as_str()))
            .map(|q| format!("`{q}`"))
            .collect();
        if !rest.is_empty() {
            out.push(format!("\n이전에 다룬 질문: {}", rest.join(", ")));
        }
        let browsed = browsed_questions(g, s, fi);
        if !browsed.is_empty() {
            out.push(format!(
                "\n훑어본 곳(read): {}",
                browsed.iter().map(|q| format!("`{q}`")).collect::<Vec<_>>().join(", ")
            ));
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
            let where_str = if qs.is_empty() {
                "질문 미지정".to_string()
            } else {
                qs.iter().take(3).map(|q| format!("`{q}`")).collect::<Vec<_>>().join(", ")
            };
            out.push(format!(
                "- 대화 {} ({}) — {where_str}",
                o.key.short(),
                o.current().map_or("?", |n| n.agent.name())
            ));
        }
    }

    let wraps = build_wrap(g, current, &touched_ids);
    if !wraps.is_empty() {
        out.push("\n마무리 확인(wrap):".to_string());
        for w in wraps {
            out.push(format!("- {w}"));
        }
    }
    out.join("\n")
}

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
            (
                overlap,
                format!("- 대화 {} ({}){tag} — {where_str}", o.key.short(), o.current().map_or("?", |n| n.agent.name())),
            )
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
