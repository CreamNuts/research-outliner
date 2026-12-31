//! The research graph (`graph.jsonl`, schema `research-graph/v3`): one JSON object per line.
//!
//! Line 1 is the meta header `{"schema": "research-graph/v3", "project": "…"}`.
//! Every following non-blank line is one record (`Question`, `Claim`, `Work` or `Decision`).
//! Writes take an exclusive advisory lock (`<graph dir>/.graph/lock`) and atomically rename a
//! temporary file into place, so concurrent sessions never clobber one another.

use crate::base::{self, Error, Result};
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const SCHEMA: &str = "research-graph/v3";

/// One record kind: its name, valid statuses, and the statuses that count as live.
pub struct Kind {
    pub name: &'static str,
    pub statuses: &'static [&'static str],
    pub live: &'static [&'static str],
    pub default_status: &'static str,
}

pub const KINDS: [Kind; 4] = [
    Kind { name: "Question", statuses: &["open", "parked", "settled", "dropped"], live: &["open"], default_status: "open" },
    Kind { name: "Claim", statuses: &["open", "supported", "weakened", "refuted"], live: &["open", "supported", "weakened"], default_status: "open" },
    Kind { name: "Work", statuses: &["planned", "running", "done", "parked", "dropped"], live: &["planned", "running", "done"], default_status: "planned" },
    Kind { name: "Decision", statuses: &["made", "pending", "declined", "reversed"], live: &["made", "pending"], default_status: "made" },
];

pub const BEARS_DIRECTIONS: [&str; 2] = ["supports", "weakens"];
pub const SHOWS_DIRECTIONS: [&str; 3] = ["supports", "weakens", "context"];

pub fn kind(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.name.eq_ignore_ascii_case(name))
}

pub fn status_summary() -> String {
    KINDS.iter().map(|k| format!("{}: {}", k.name, k.statuses.join("|"))).collect::<Vec<_>>().join(" · ")
}

static DATE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap());
static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9._-]*$").unwrap());

pub fn valid_date(s: &str) -> bool {
    DATE_RE.is_match(s)
}

pub fn valid_id(s: &str) -> bool {
    ID_RE.is_match(s)
}

/// Valid stable outcome ID: kebab-case, never purely numeric (avoids colliding with 1-based `#N`
/// indices in `--amend`) and never the reserved keyword `latest`.
pub fn valid_outcome_id(s: &str) -> bool {
    valid_id(s) && !s.bytes().all(|b| b.is_ascii_digit()) && !s.eq_ignore_ascii_case("latest")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dated {
    pub extra: Map<String, Value>,
    pub at: String,
    pub ts: Option<String>,
    pub text: String,
    pub reviewed_at: Option<String>,
    pub reviewed_ts: Option<String>,
    pub covers: Vec<String>,
    pub partial: bool,
}

impl Dated {
    pub fn new(at: String, ts: Option<String>, text: String, covers: Vec<String>) -> Dated {
        Dated { extra: Map::new(), at, ts, text, reviewed_at: None, reviewed_ts: None, covers, partial: false }
    }

    pub fn cover(&self, work_id: &str, idx: usize, o: &Outcome) -> Cover {
        let qref = o.qualified_ref(work_id, idx);
        let num_ref = format!("{work_id}#{}", idx + 1);
        let hash = outcome_hash(o);
        let mut found = Cover::Absent;
        for c in &self.covers {
            let (target, reviewed) = c.split_once('@').map_or((c.as_str(), None), |(t, h)| (t, Some(h)));
            if target != qref && target != num_ref {
                continue;
            }
            if reviewed.is_none_or(|h| h == hash) {
                return Cover::Current;
            }
            found = Cover::Amended;
        }
        found
    }

    pub fn effective_at(&self) -> &str {
        match self.reviewed_at.as_deref() {
            Some(r) if r > self.at.as_str() => r,
            _ => &self.at,
        }
    }

    pub fn effective_ts(&self) -> Option<&str> {
        match (self.ts.as_deref(), self.reviewed_ts.as_deref()) {
            (Some(a), Some(b)) => Some(if b >= a { b } else { a }),
            (None, Some(b)) => Some(b),
            (Some(a), None) => Some(a),
            (None, None) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replace {
    pub id: String,
    pub why: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bear {
    pub dir: String,
    pub claim: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Show {
    pub dir: String,
    pub path: String,
    pub caption: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub extra: Map<String, Value>,
    pub id: Option<String>,
    pub at: String,
    pub ts: Option<String>,
    pub text: String,
    pub bears: Vec<Bear>,
    pub shows: Vec<Show>,
}

impl Outcome {
    /// Canonical Work+outcome reference string (e.g. `w1#o2` or `w1#2`).
    pub fn qualified_ref(&self, work_id: &str, idx: usize) -> String {
        match self.id.as_deref() {
            Some(oid) => format!("{work_id}#{oid}"),
            None => format!("{work_id}#{}", idx + 1),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StaleReason {
    Direct(String),
    Amended(String),
    Ancestor(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cover {
    Absent,
    Current,
    Amended,
}

impl StaleReason {
    pub fn date(&self) -> &str {
        match self {
            StaleReason::Direct(d) | StaleReason::Amended(d) | StaleReason::Ancestor(d) => d,
        }
    }

    pub fn is_direct(&self) -> bool {
        matches!(self, StaleReason::Direct(_) | StaleReason::Amended(_))
    }
}

fn dated_hash(at: &str, text: &str) -> String {
    base::sha1_hex(format!("{at}|{text}").as_bytes())[..8].to_string()
}

/// Short deterministic fingerprint of one outcome's `(at, text)` for optimistic `--amend` checks.
pub fn outcome_hash(o: &Outcome) -> String {
    dated_hash(&o.at, &o.text)
}

/// Short deterministic fingerprint of one position's `(at, text)` (`position --amend --expect-hash`).
pub fn position_hash(p: &Dated) -> String {
    dated_hash(&p.at, &p.text)
}

/// What one `covers` entry points at: a resolved `(Work id, outcome index)`, or the raw
/// `work#outcome` text when it no longer resolves (so aliases `w#o2`, `w#2` and `was` names agree).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CoverKey {
    Outcome(String, usize),
    Raw(String),
}

/// Short SHA-1 fingerprint of a `graph.jsonl` file on disk (detects external / git / draft edits).
pub fn file_fingerprint(path: &str) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(base::sha1_hex(&bytes)[..12].to_string())
}

#[derive(Clone, Debug)]
pub struct Record {
    pub kind: String,
    pub id: String,
    pub title: Option<String>,
    pub text: String,
    pub status: String,
    pub at: String,
    pub ts: Option<String>,
    pub under: Option<String>,
    pub in_conv: Option<String>,
    pub replaces: Vec<Replace>,
    pub uses: Vec<String>,
    pub was: Vec<String>,
    pub body: Option<String>,
    pub detail: Option<String>,
    // Question
    pub positions: Vec<Dated>,
    // Work
    pub need: Option<String>,
    pub expect: Option<String>,
    pub refs: Vec<String>,
    pub outcomes: Vec<Outcome>,
    // Decision
    pub by: Option<String>,
    pub why: Option<String>,
    pub on: Vec<String>,
    // Forward-compat: preserve unknown top-level JSON keys across read-modify-write
    pub extra: Map<String, Value>,
    // 1-based line number in graph.jsonl (0 if synthetic)
    pub line: usize,
}

const KNOWN_KEYS: &[&str] = &[
    "kind", "id", "title", "text", "status", "at", "ts", "under", "in",
    "partial_position_ts", "positions", "need", "expect", "outcomes", "ref", "by", "why", "on",
    "replaces", "uses", "was", "body", "detail",
];

impl Record {
    pub fn empty(kind: &str, id: &str) -> Record {
        Record {
            kind: kind.to_string(),
            id: id.to_string(),
            title: None,
            text: String::new(),
            status: String::new(),
            at: String::new(),
            ts: None,
            under: None,
            in_conv: None,
            replaces: Vec::new(),
            uses: Vec::new(),
            was: Vec::new(),
            body: None,
            detail: None,
            positions: Vec::new(),
            need: None,
            expect: None,
            refs: Vec::new(),
            outcomes: Vec::new(),
            by: None,
            why: None,
            on: Vec::new(),
            extra: Map::new(),
            line: 0,
        }
    }

    pub fn live(&self) -> bool {
        kind(&self.kind).is_some_and(|k| k.live.contains(&self.status.as_str()))
    }

    pub fn position(&self) -> Option<&Dated> {
        self.positions.last()
    }

    pub fn next_outcome_id(&self) -> String {
        let mut n = self.outcomes.len() + 1;
        loop {
            let cand = format!("o{n}");
            if !self.outcomes.iter().any(|o| o.id.as_deref() == Some(cand.as_str())) {
                return cand;
            }
            n += 1;
        }
    }

    pub fn find_outcome_index(&self, spec: &str) -> Option<usize> {
        let s = base::strip(spec);
        if s.is_empty() {
            return None;
        }
        let trimmed = s.strip_prefix('#').unwrap_or(s);
        // Purely numeric specs always resolve as 1-based indices so `--amend 1` is unambiguous.
        if trimmed.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(n) = trimmed.parse::<usize>() {
                if n >= 1 && n <= self.outcomes.len() {
                    return Some(n - 1);
                }
            }
            return None;
        }
        if let Some(i) = self.outcomes.iter().position(|o| o.id.as_deref() == Some(s)) {
            return Some(i);
        }
        self.outcomes.iter().position(|o| o.id.as_deref() == Some(trimmed))
    }

    pub fn latest_date(&self) -> &str {
        let mut best = self.at.as_str();
        for p in &self.positions {
            let eff = p.effective_at();
            if eff > best {
                best = eff;
            }
        }
        for o in &self.outcomes {
            if o.at.as_str() > best {
                best = &o.at;
            }
        }
        best
    }

    pub fn latest_ts(&self) -> &str {
        let mut best = self.ts.as_deref().unwrap_or("");
        for p in &self.positions {
            if let Some(t) = p.effective_ts() {
                if t > best {
                    best = t;
                }
            }
        }
        for o in &self.outcomes {
            if let Some(t) = o.ts.as_deref() {
                if t > best {
                    best = t;
                }
            }
        }
        best
    }

    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("kind".into(), json!(self.kind));
        m.insert("id".into(), json!(self.id));
        if let Some(t) = self.title.as_deref().filter(|s| !s.is_empty()) {
            m.insert("title".into(), json!(t));
        }
        m.insert("text".into(), json!(self.text));
        m.insert("status".into(), json!(self.status));
        m.insert("at".into(), json!(self.at));
        if let Some(ts) = self.ts.as_deref().filter(|s| !s.is_empty()) {
            m.insert("ts".into(), json!(ts));
        }
        if let Some(u) = self.under.as_deref().filter(|s| !s.is_empty()) {
            m.insert("under".into(), json!(u));
        }
        if let Some(i) = self.in_conv.as_deref().filter(|s| !s.is_empty()) {
            m.insert("in".into(), json!(i));
        }
        if !self.positions.is_empty() {
            let ps: Vec<Value> = self
                .positions
                .iter()
                .map(|p| {
                    let mut pm = p.extra.clone();
                    pm.insert("at".into(), json!(p.at));
                    if let Some(ts) = p.ts.as_deref().filter(|s| !s.is_empty()) {
                        pm.insert("ts".into(), json!(ts));
                    }
                    pm.insert("text".into(), json!(p.text));
                    if let Some(ra) = p.reviewed_at.as_deref().filter(|s| !s.is_empty()) {
                        pm.insert("reviewed_at".into(), json!(ra));
                    }
                    if let Some(rt) = p.reviewed_ts.as_deref().filter(|s| !s.is_empty()) {
                        pm.insert("reviewed_ts".into(), json!(rt));
                    }
                    if p.partial { pm.insert("partial".into(), json!(true)); }
                    if !p.covers.is_empty() {
                        pm.insert("covers".into(), json!(p.covers));
                    }
                    Value::Object(pm)
                })
                .collect();
            // Older writers preserve unknown record fields but discard new nested keys.
            if let Some(ts) = self.position().filter(|p| p.partial).and_then(|p| p.ts.as_ref()) {
                m.insert("partial_position_ts".into(), json!(ts));
            }
            m.insert("positions".into(), Value::Array(ps));
        }
        if let Some(n) = self.need.as_deref().filter(|s| !s.is_empty()) {
            m.insert("need".into(), json!(n));
        }
        if let Some(e) = self.expect.as_deref().filter(|s| !s.is_empty()) {
            m.insert("expect".into(), json!(e));
        }
        if !self.outcomes.is_empty() {
            let os: Vec<Value> = self
                .outcomes
                .iter()
                .map(|o| {
                    let mut om = o.extra.clone();
                    if let Some(oid) = o.id.as_deref().filter(|s| !s.is_empty()) {
                        om.insert("id".into(), json!(oid));
                    }
                    om.insert("at".into(), json!(o.at));
                    if let Some(ts) = o.ts.as_deref().filter(|s| !s.is_empty()) {
                        om.insert("ts".into(), json!(ts));
                    }
                    om.insert("text".into(), json!(o.text));
                    if !o.bears.is_empty() {
                        om.insert("bears".into(), Value::Array(o.bears.iter().map(|b| json!({"dir": b.dir, "claim": b.claim})).collect()));
                    }
                    if !o.shows.is_empty() {
                        om.insert("shows".into(), Value::Array(o.shows.iter().map(|s| json!({"dir": s.dir, "path": s.path, "caption": s.caption})).collect()));
                    }
                    Value::Object(om)
                })
                .collect();
            m.insert("outcomes".into(), Value::Array(os));
        }
        if !self.refs.is_empty() {
            m.insert("ref".into(), json!(self.refs));
        }
        if let Some(b) = self.by.as_deref().filter(|s| !s.is_empty()) {
            m.insert("by".into(), json!(b));
        }
        if let Some(w) = self.why.as_deref().filter(|s| !s.is_empty()) {
            m.insert("why".into(), json!(w));
        }
        if !self.on.is_empty() {
            m.insert("on".into(), json!(self.on));
        }
        if !self.replaces.is_empty() {
            let reps: Vec<Value> = self
                .replaces
                .iter()
                .map(|r| match &r.why {
                    Some(w) if !w.is_empty() => json!({"id": r.id, "why": w}),
                    _ => json!({"id": r.id}),
                })
                .collect();
            m.insert("replaces".into(), Value::Array(reps));
        }
        if !self.uses.is_empty() {
            m.insert("uses".into(), json!(self.uses));
        }
        if !self.was.is_empty() {
            m.insert("was".into(), json!(self.was));
        }
        if let Some(b) = self.body.as_deref().filter(|s| !s.is_empty()) {
            m.insert("body".into(), json!(b));
        }
        if let Some(d) = self.detail.as_deref().filter(|s| !s.is_empty()) {
            m.insert("detail".into(), json!(d));
        }
        for (k, v) in &self.extra {
            if !KNOWN_KEYS.contains(&k.as_str()) {
                m.insert(k.clone(), v.clone());
            }
        }
        Value::Object(m)
    }

    pub fn to_jsonl_line(&self) -> String {
        base::dumps(&self.to_value(), false)
    }

    fn from_object(o: &Map<String, Value>, line: usize) -> std::result::Result<Record, String> {
        let opt_str = |m: &Map<String, Value>, k: &str| -> std::result::Result<Option<String>, String> {
            match m.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(base::strip(s).to_string()).filter(|x| !x.is_empty())),
                Some(_) => Err(format!("`{k}`는 문자열이어야 함")),
            }
        };
        let req_str_or_empty = |m: &Map<String, Value>, k: &str| -> std::result::Result<String, String> {
            Ok(opt_str(m, k)?.unwrap_or_default())
        };
        let opt_str_vec = |m: &Map<String, Value>, k: &str| -> std::result::Result<Vec<String>, String> {
            match m.get(k) {
                None | Some(Value::Null) => Ok(Vec::new()),
                Some(Value::String(s)) => {
                    let t = base::strip(s);
                    Ok(if t.is_empty() { Vec::new() } else { vec![t.to_string()] })
                }
                Some(Value::Array(a)) => {
                    let mut out = Vec::with_capacity(a.len());
                    for (idx, item) in a.iter().enumerate() {
                        let Some(s) = item.as_str() else {
                            return Err(format!("`{k}[{idx}]`는 문자열이어야 함"));
                        };
                        let t = base::strip(s);
                        if !t.is_empty() {
                            out.push(t.to_string());
                        }
                    }
                    Ok(out)
                }
                Some(_) => Err(format!("`{k}`는 문자열 배열이어야 함")),
            }
        };

        let kind = opt_str(o, "kind")?.ok_or_else(|| "`kind` 없음".to_string())?;
        let id = opt_str(o, "id")?.ok_or_else(|| "`id` 없음".to_string())?;

        let mut positions = Vec::new();
        match o.get("positions") {
            None | Some(Value::Null) => {}
            Some(Value::Array(a)) => {
                for (idx, v) in a.iter().enumerate() {
                    let Some(m) = v.as_object() else {
                        return Err(format!("`positions[{idx}]`는 객체여야 함"));
                    };
                    positions.push(Dated {
                        extra: extensions(m, &["at","ts","text","reviewed_at","reviewed_ts","partial","covers"]),
                        at: req_str_or_empty(m, "at").map_err(|e| format!("positions[{idx}].{e}"))?,
                        ts: opt_str(m, "ts").map_err(|e| format!("positions[{idx}].{e}"))?,
                        text: req_str_or_empty(m, "text").map_err(|e| format!("positions[{idx}].{e}"))?,
                        reviewed_at: opt_str(m, "reviewed_at").map_err(|e| format!("positions[{idx}].{e}"))?,
                        reviewed_ts: opt_str(m, "reviewed_ts").map_err(|e| format!("positions[{idx}].{e}"))?,
                        partial: match m.get("partial") {
                            None => false, Some(Value::Bool(b)) => *b,
                            _ => return Err(format!("positions[{idx}].partial must be boolean")),
                        },
                        covers: opt_str_vec(m, "covers").map_err(|e| format!("positions[{idx}].{e}"))?,
                    });
                }
            }
            Some(_) => return Err("`positions`는 배열이어야 함".to_string()),
        }

        let mut outcomes = Vec::new();
        match o.get("outcomes") {
            None | Some(Value::Null) => {}
            Some(Value::Array(a)) => {
                for (idx, v) in a.iter().enumerate() {
                    let Some(m) = v.as_object() else {
                        return Err(format!("`outcomes[{idx}]`는 객체여야 함"));
                    };
                    let mut bears = Vec::new();
                    match m.get("bears") {
                        None | Some(Value::Null) => {}
                        Some(Value::Array(ba)) => {
                            for (bi, bv) in ba.iter().enumerate() {
                                let Some(bm) = bv.as_object() else {
                                    return Err(format!("`outcomes[{idx}].bears[{bi}]`는 객체여야 함"));
                                };
                                bears.push(Bear {
                                    dir: req_str_or_empty(bm, "dir").map_err(|e| format!("outcomes[{idx}].bears[{bi}].{e}"))?,
                                    claim: req_str_or_empty(bm, "claim").map_err(|e| format!("outcomes[{idx}].bears[{bi}].{e}"))?,
                                });
                            }
                        }
                        Some(_) => return Err(format!("`outcomes[{idx}].bears`는 배열이어야 함")),
                    }
                    let mut shows = Vec::new();
                    match m.get("shows") {
                        None | Some(Value::Null) => {}
                        Some(Value::Array(sa)) => {
                            for (si, sv) in sa.iter().enumerate() {
                                let Some(sm) = sv.as_object() else {
                                    return Err(format!("`outcomes[{idx}].shows[{si}]`는 객체여야 함"));
                                };
                                shows.push(Show {
                                    dir: req_str_or_empty(sm, "dir").map_err(|e| format!("outcomes[{idx}].shows[{si}].{e}"))?,
                                    path: req_str_or_empty(sm, "path").map_err(|e| format!("outcomes[{idx}].shows[{si}].{e}"))?,
                                    caption: req_str_or_empty(sm, "caption").map_err(|e| format!("outcomes[{idx}].shows[{si}].{e}"))?,
                                });
                            }
                        }
                        Some(_) => return Err(format!("`outcomes[{idx}].shows`는 배열이어야 함")),
                    }
                    outcomes.push(Outcome {
                        extra: extensions(m, &["id","at","ts","text","bears","shows"]),
                        id: opt_str(m, "id").map_err(|e| format!("outcomes[{idx}].{e}"))?,
                        at: req_str_or_empty(m, "at").map_err(|e| format!("outcomes[{idx}].{e}"))?,
                        ts: opt_str(m, "ts").map_err(|e| format!("outcomes[{idx}].{e}"))?,
                        text: req_str_or_empty(m, "text").map_err(|e| format!("outcomes[{idx}].{e}"))?,
                        bears,
                        shows,
                    });
                }
            }
            Some(_) => return Err("`outcomes`는 배열이어야 함".to_string()),
        }

        let mut replaces = Vec::new();
        match o.get("replaces") {
            None | Some(Value::Null) => {}
            Some(Value::Array(a)) => {
                for (idx, v) in a.iter().enumerate() {
                    match v {
                        Value::String(s) if !base::strip(s).is_empty() => {
                            replaces.push(Replace { id: base::strip(s).to_string(), why: None });
                        }
                        Value::Object(m) => {
                            let rid = opt_str(m, "id")
                                .map_err(|e| format!("replaces[{idx}].{e}"))?
                                .ok_or_else(|| format!("`replaces[{idx}].id` 없음"))?;
                            let why = opt_str(m, "why").map_err(|e| format!("replaces[{idx}].{e}"))?;
                            replaces.push(Replace { id: rid, why });
                        }
                        _ => return Err(format!("`replaces[{idx}]`는 문자열 또는 {{\"id\":…}} 객체여야 함")),
                    }
                }
            }
            Some(_) => return Err("`replaces`는 배열이어야 함".to_string()),
        }

        if let Some(last) = positions.last_mut() {
            if last.ts.is_some() && last.ts.as_deref() == o.get("partial_position_ts").and_then(Value::as_str) {
                last.partial = true;
            }
        }
        let mut extra = Map::new();
        for (k, v) in o {
            if !KNOWN_KEYS.contains(&k.as_str()) {
                extra.insert(k.clone(), v.clone());
            }
        }

        Ok(Record {
            kind,
            id,
            title: opt_str(o, "title")?,
            text: req_str_or_empty(o, "text")?,
            status: req_str_or_empty(o, "status")?,
            at: req_str_or_empty(o, "at")?,
            ts: opt_str(o, "ts")?,
            under: opt_str(o, "under")?,
            in_conv: opt_str(o, "in")?,
            replaces,
            uses: opt_str_vec(o, "uses")?,
            was: opt_str_vec(o, "was")?,
            body: opt_str(o, "body")?,
            detail: opt_str(o, "detail")?,
            positions,
            need: opt_str(o, "need")?,
            expect: opt_str(o, "expect")?,
            refs: opt_str_vec(o, "ref")?,
            outcomes,
            by: opt_str(o, "by")?,
            why: opt_str(o, "why")?,
            on: opt_str_vec(o, "on")?,
            extra,
            line,
        })
    }
}

pub struct Graph {
    header: Map<String, Value>,
    pub path: String,
    pub schema: String,
    pub project: String,
    /// 12-hex SHA-1 of the exact bytes `load` parsed (empty for graphs built in memory).
    pub fingerprint: String,
    pub records: IndexMap<String, Record>,
    pub duplicates: Vec<Record>,
    pub bad_lines: Vec<(usize, String)>,
    pub aliases: IndexMap<String, String>,     // old id (`was`) -> absorbing record id
    pub replaced_by: IndexMap<String, String>, // replaced id -> replacement record id
    under: HashMap<String, Vec<usize>>,        // question id -> indices of direct children
    used_by: HashMap<String, Vec<String>>,     // target id -> ids of records that `uses` it
}

impl Graph {
    pub fn build(path: &str, schema: String, project: String, records: IndexMap<String, Record>,
                 duplicates: Vec<Record>, bad_lines: Vec<(usize, String)>) -> Graph {
        let mut g = Graph {
            header: Map::new(),
            path: path.to_string(),
            schema,
            project,
            fingerprint: String::new(),
            records,
            duplicates,
            bad_lines,
            aliases: IndexMap::new(),
            replaced_by: IndexMap::new(),
            under: HashMap::new(),
            used_by: HashMap::new(),
        };
        g.reindex();
        g
    }

    pub fn reindex(&mut self) {
        self.aliases.clear();
        self.replaced_by.clear();
        self.under.clear();
        self.used_by.clear();
        for r in self.records.values() {
            for old in &r.was {
                if !self.records.contains_key(old) {
                    self.aliases.insert(old.clone(), r.id.clone());
                }
            }
        }
        let mut replaced_by = IndexMap::new();
        let mut under: HashMap<String, Vec<usize>> = HashMap::new();
        let mut used_by: HashMap<String, Vec<String>> = HashMap::new();
        for (n, r) in self.records.values().enumerate() {
            for rep in &r.replaces {
                let key = self.resolve(&rep.id).unwrap_or(&rep.id).to_string();
                replaced_by.entry(key).or_insert_with(|| r.id.clone());
            }
            if let Some(u) = r.under.as_deref() {
                under.entry(self.resolve(u).unwrap_or(u).to_string()).or_default().push(n);
            }
            for u in &r.uses {
                let key = self.resolve(u).unwrap_or(u).to_string();
                used_by.entry(key).or_default().push(r.id.clone());
            }
        }
        self.replaced_by = replaced_by;
        self.under = under;
        self.used_by = used_by;
    }

    pub fn resolve<'a>(&'a self, rid: &str) -> Option<&'a str> {
        if let Some((k, _)) = self.records.get_key_value(rid) {
            return Some(k);
        }
        self.aliases.get(rid).map(String::as_str)
    }

    pub fn get(&self, rid: &str) -> Option<&Record> {
        self.resolve(rid).and_then(|r| self.records.get(r))
    }

    pub fn under(&self, qid: &str) -> Vec<&Record> {
        self.under.get(qid).map_or_else(Vec::new, |ns| ns.iter().map(|&n| &self.records[n]).collect())
    }

    pub fn used_by(&self, rid: &str) -> Vec<&Record> {
        self.used_by
            .get(rid)
            .map_or_else(Vec::new, |ids| ids.iter().filter_map(|i| self.records.get(i)).collect())
    }

    pub fn children(&self, qid: &str) -> Vec<&Record> {
        self.under(qid).into_iter().filter(|r| r.kind == "Question" && r.id != qid).collect()
    }

    pub fn roots(&self) -> Vec<&Record> {
        let is_root = |r: &Record| match r.under.as_deref().and_then(|u| self.get(u)) {
            None => true,
            Some(p) => p.kind != "Question" || p.id == r.id,
        };
        self.records.values().filter(|r| r.kind == "Question" && is_root(r)).collect()
    }

    /// The question a record belongs to: itself for a Question, else its `under`.
    pub fn home(&self, rid: &str) -> Option<&str> {
        let r = self.get(rid)?;
        if r.kind == "Question" {
            return Some(&r.id);
        }
        r.under.as_deref().and_then(|u| self.resolve(u))
    }

    pub fn descendants(&self, qid: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![qid.to_string()];
        let mut seen: HashSet<String> = HashSet::from([qid.to_string()]);
        while let Some(q) = stack.pop() {
            for c in self.children(&q) {
                if seen.insert(c.id.clone()) {
                    out.push(c.id.clone());
                    stack.push(c.id.clone());
                }
            }
        }
        out
    }

    /// Path from root Question down to `qid` (inclusive), cycle-safe.
    pub fn ancestors(&self, qid: &str) -> Vec<&Record> {
        let mut rev = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = self.get(qid).filter(|r| r.kind == "Question");
        while let Some(q) = cur {
            if !seen.insert(q.id.as_str()) {
                break;
            }
            rev.push(q);
            cur = q.under.as_deref().and_then(|u| self.get(u)).filter(|p| p.kind == "Question");
        }
        rev.reverse();
        rev
    }

    /// Sibling Questions of `qid` (excluding `qid` itself).
    pub fn siblings(&self, qid: &str) -> Vec<&Record> {
        let Some(q) = self.get(qid).filter(|r| r.kind == "Question") else { return Vec::new() };
        let list = match q.under.as_deref().and_then(|u| self.get(u)).filter(|p| p.kind == "Question" && p.id != q.id) {
            Some(p) => self.children(&p.id),
            None => self.roots(),
        };
        list.into_iter().filter(|c| c.id != q.id).collect()
    }

    /// Latest outcome date across this Question and all its descendant Questions.
    pub fn latest_outcome_date(&self, qid: &str) -> Option<String> {
        let desc = self.descendants(qid);
        std::iter::once(qid)
            .chain(desc.iter().map(String::as_str))
            .flat_map(|q| self.under(q))
            .filter(|r| r.kind == "Work")
            .flat_map(|r| r.outcomes.iter())
            .map(|o| o.at.as_str())
            .filter(|d| !d.is_empty())
            .max()
            .map(str::to_string)
    }

    /// Whether a Question has a `position` that is older than a Work outcome anywhere in its subtree.
    #[cfg(test)]
    pub fn stale_date(&self, q: &Record) -> Option<String> {
        let cur = q.position()?;
        let latest = self.latest_outcome_date(&q.id)?;
        (latest.as_str() > cur.effective_at()).then_some(latest)
    }

    /// Actionable staleness with explicit cause: flags immediately when a direct Work under `q`
    /// has an unreviewed outcome or one reworded after its review (returning the DIRECT
    /// outcome date so it is never wrongly folded onto a child's newer date, and preserving
    /// partial `--hold --covers` isolation),
    /// while giving indirect ancestor Questions a 7-day grace window.
    pub fn effective_stale(&self, q: &Record) -> Option<StaleReason> {
        const ANCESTOR_STALE_GRACE_DAYS: i64 = 7;
        let cur = q.position()?;
        let (amended, fresh): (Vec<_>, Vec<_>) =
            self.unreviewed_direct_outcomes(q).into_iter().partition(|(w, idx, o)| cur.cover(&w.id, *idx, o) == Cover::Amended);
        let newest = |found: Vec<(&Record, usize, &Outcome)>| found.into_iter().map(|(_, _, o)| o.at.clone()).max();
        if let Some(date) = newest(fresh) {
            return Some(StaleReason::Direct(date));
        }
        if let Some(date) = newest(amended) {
            return Some(StaleReason::Amended(date));
        }
        let cur_at = cur.effective_at();
        let latest = self.latest_outcome_date(&q.id)?;
        if latest.as_str() > cur_at && base::days_between(cur_at, &latest).is_none_or(|d| d >= ANCESTOR_STALE_GRACE_DAYS) {
            return Some(StaleReason::Ancestor(latest));
        }
        None
    }

    pub fn effective_stale_date(&self, q: &Record) -> Option<String> {
        self.effective_stale(q).map(|r| r.date().to_string())
    }

    pub fn review_refs(&self, q: &Record) -> String {
        let refs: Vec<_> = self.unreviewed_direct_outcomes(q).into_iter().take(5)
            .map(|(w,i,o)| format!("{}@{}", o.qualified_ref(&w.id,i), outcome_hash(o))).collect();
        if refs.is_empty() { "none".to_string() } else { refs.join(",") }
    }

    pub fn finish_hold(&mut self, id: &str) {
        if self.records[id].position().is_some_and(|p| p.partial)
            && self.unreviewed_direct_outcomes(&self.records[id]).is_empty() {
            self.records.get_mut(id).unwrap().positions.last_mut().unwrap().partial = false;
        }
    }

    pub fn add_position(&mut self, id: &str, mut next: Dated, explicit: bool) {
        if explicit {
            // Preserve previously reviewed results without crediting unseen ones to the new prose.
            let waiting = self.unreviewed_direct_outcomes(&self.records[id]);
            next.partial = waiting.iter().any(|(w,i,o)| next.cover(&w.id,*i,o) != Cover::Current);
            let pending: HashSet<_> = waiting.iter().map(|(w,i,o)| o.qualified_ref(&w.id,*i)).collect();
            let prior = self.direct_outcome_refs(id).into_iter().filter(|r| !pending.contains(r.split('@').next().unwrap())).collect();
            crate::apply::merge_covers(&mut next.covers, prior);
        }
        self.records.get_mut(id).unwrap().positions.push(next);
    }

    /// Current direct Work outcome refs stamped with their content hash (`work#oN@hash8`) for
    /// auto-recording position coverage so subsequent amendments re-surface for review.
    pub fn direct_outcome_refs(&self, qid: &str) -> Vec<String> {
        let mut out = Vec::new();
        for w in self.under(qid).into_iter().filter(|r| r.kind == "Work") {
            for (idx, o) in w.outcomes.iter().enumerate() {
                out.push(format!("{}@{}", o.qualified_ref(&w.id, idx), outcome_hash(o)));
            }
        }
        out
    }

    /// Splits one `covers` entry into the outcome it points at ([`CoverKey`]) and its stored
    /// `@hash8` (empty when unhashed). The hash is the one written, never recomputed.
    pub fn cover_key(&self, entry: &str) -> (CoverKey, String) {
        let (target, hash) = entry.split_once('@').unwrap_or((entry, ""));
        let key = target
            .split_once('#')
            .and_then(|(w, o)| {
                let wid = self.resolve(base::strip(w))?;
                let idx = self.records.get(wid).filter(|r| r.kind == "Work")?.find_outcome_index(o)?;
                Some(CoverKey::Outcome(wid.to_string(), idx))
            })
            .unwrap_or_else(|| CoverKey::Raw(target.to_string()));
        (key, hash.to_string())
    }

    /// The Work outcome a [`CoverKey`] points at, while it still resolves.
    pub fn cover_outcome(&self, key: &CoverKey) -> Option<(&Record, usize, &Outcome)> {
        match key {
            CoverKey::Outcome(wid, idx) => {
                let w = self.records.get(wid)?;
                w.outcomes.get(*idx).map(|o| (w, *idx, o))
            }
            CoverKey::Raw(_) => None,
        }
    }

    /// Each position's `covers` delta, oldest first: the entries whose `(target, @hash8)` differs
    /// from what the positions before it (and the entries before it) last recorded for that target.
    /// Compared and recorded entry by entry, so a delta's delta is itself and the running record
    /// of what is covered ends the same whether `covers` hold full snapshots or deltas.
    pub fn covers_deltas(&self, positions: &[Dated]) -> Vec<Vec<(String, CoverKey)>> {
        let mut seen: HashMap<CoverKey, String> = HashMap::new();
        positions
            .iter()
            .map(|p| {
                let mut delta = Vec::new();
                for c in &p.covers {
                    let (k, h) = self.cover_key(c);
                    if seen.get(&k) != Some(&h) {
                        delta.push((c.clone(), k.clone()));
                    }
                    seen.insert(k, h);
                }
                delta
            })
            .collect()
    }

    /// Writer-side compaction: every position of Question `qid` but the last keeps only its
    /// `covers` delta; the last keeps its full snapshot (the only one `unreviewed_direct_outcomes`
    /// reads). Idempotent.
    pub fn compact_position_covers(&mut self, qid: &str) {
        let Some(rec) = self.records.get(qid) else { return };
        let len = rec.positions.len();
        if len < 2 {
            return;
        }
        let deltas = self.covers_deltas(&rec.positions);
        let rec = self.records.get_mut(qid).expect("record looked up above");
        for (p, d) in rec.positions.iter_mut().zip(deltas).take(len - 1) {
            p.covers = d.into_iter().map(|(c, _)| c).collect();
        }
    }

    /// Direct Work outcomes under `q` that are unreviewed: either newer than `q`'s latest position
    /// (by date, or recorded after it by `ts`) without a matching `covers` hash, OR previously covered by ref
    /// whose content hash has since changed via `--amend`.
    pub fn unreviewed_direct_outcomes<'a>(&'a self, q: &Record) -> Vec<(&'a Record, usize, &'a Outcome)> {
        let mut out = Vec::new();
        let cur = q.position();
        for w in self.under(&q.id).into_iter().filter(|r| r.kind == "Work") {
            for (idx, o) in w.outcomes.iter().enumerate() {
                let cover = cur.map_or(Cover::Absent, |p| p.cover(&w.id, idx, o));
                if cover == Cover::Current {
                    continue;
                }
                let newer = cover == Cover::Amended
                    || match cur {
                        None => true,
                        Some(p) => {
                            // Compare uncovered outcomes against when the position prose itself was
                            // written `(p.at, p.ts)` rather than `reviewed_at`/`reviewed_ts`, so a
                            // partial `--hold --covers w#o2` never hides an uncovered `w#o3`.
                            // `at` can be backdated or come from another time zone; `ts` cannot.
                            p.partial || o.at > p.at || matches!((&o.ts, &p.ts), (Some(recorded), Some(written)) if recorded > written)
                        }
                    };
                if newer {
                    out.push((w, idx, o));
                }
            }
        }
        out.sort_by(|a, b| {
            (b.2.at.as_str(), b.2.ts.as_deref().unwrap_or(""), b.0.line, b.1)
                .cmp(&(a.2.at.as_str(), a.2.ts.as_deref().unwrap_or(""), a.0.line, a.1))
        });
        out
    }

    /// Detailed evidence links bearing on `claim`: `(work_record, outcome_idx, outcome, dir)`.
    pub fn claim_evidence<'a>(&'a self, claim: &str) -> Vec<(&'a Record, usize, &'a Outcome, &'a str)> {
        let mut out = Vec::new();
        for r in self.records.values().filter(|r| r.kind == "Work") {
            for (idx, o) in r.outcomes.iter().enumerate() {
                for b in &o.bears {
                    if self.resolve(&b.claim) == Some(claim) {
                        out.push((r, idx, o, b.dir.as_str()));
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            (b.2.at.as_str(), b.2.ts.as_deref().unwrap_or(""), b.0.line, b.1)
                .cmp(&(a.2.at.as_str(), a.2.ts.as_deref().unwrap_or(""), a.0.line, a.1))
        });
        out
    }

    pub fn leads_from(&self, work: &Record) -> Option<&Record> {
        fn when(r: &Record) -> (&str, &str, usize) {
            (r.at.as_str(), r.ts.as_deref().unwrap_or(""), r.line)
        }
        let behind = |claim: &Record| self.claim_evidence(&claim.id).into_iter().map(|e| e.0).collect::<Vec<_>>();
        let used: Vec<&Record> = work.uses.iter().filter_map(|id| self.get(id)).filter(|r| r.id != work.id).collect();
        let named = used.iter().copied().filter(|r| r.kind == "Work");
        named.max_by_key(|r| (self.home(&r.id) == self.home(&work.id), when(r))).or_else(|| {
            let on = used.iter().flat_map(|r| &r.on).filter_map(|id| self.get(id));
            used.iter()
                .copied()
                .chain(on)
                .flat_map(|r| match r.kind.as_str() {
                    "Work" => vec![r],
                    "Claim" => behind(r),
                    _ => Vec::new(),
                })
                .filter(|r| when(r) < when(work))
                .max_by_key(|r| when(r))
        })
    }

    /// Counts of `(supports, weakens)` bears pointing at `claim` across all Work outcomes.
    pub fn supports_weakens(&self, claim: &str) -> (usize, usize) {
        let (mut sup, mut wk) = (0usize, 0usize);
        for r in self.records.values().filter(|r| r.kind == "Work") {
            for o in &r.outcomes {
                for b in &o.bears {
                    if self.resolve(&b.claim) == Some(claim) {
                        if b.dir == "supports" {
                            sup += 1;
                        } else if b.dir == "weakens" {
                            wk += 1;
                        }
                    }
                }
            }
        }
        (sup, wk)
    }

    /// Latest date anywhere in the graph.
    pub fn latest_date(&self) -> String {
        self.records.values().map(Record::latest_date).max().unwrap_or("").to_string()
    }

    /// Serializes the whole graph to canonical UTF-8 JSONL (meta header + one record per line).
    pub fn to_jsonl(&self) -> String {
        let mut meta = self.header.clone();
        meta.insert("schema".into(), json!(if self.schema.is_empty() { SCHEMA } else { &self.schema }));
        if !self.project.is_empty() {
            meta.insert("project".into(), json!(self.project));
        }
        let mut lines = vec![base::dumps(&Value::Object(meta), false)];
        for r in self.records.values() {
            lines.push(r.to_jsonl_line());
        }
        format!("{}\n", lines.join("\n"))
    }

    /// Refuses mutation when the loaded graph already has corrupt lines or duplicate IDs, so an
    /// unrelated write command never silently drops broken rows during serialization.
    pub fn ensure_clean(&self) -> Result<()> {
        if let Some((line, raw)) = self.bad_lines.first() {
            return Err(Error::graph(format!(
                "{}의 {line}행이 손상되어 쓰기를 중단했습니다 (`{raw}`). 먼저 `rgraph check`로 확인하고 복구하세요.",
                self.path
            )));
        }
        if let Some(dup) = self.duplicates.first() {
            return Err(Error::graph(format!(
                "{}에 중복 id `{}`({}행)가 있어 쓰기를 중단했습니다. 먼저 `rgraph check`로 확인하고 복구하세요.",
                self.path, dup.id, dup.line
            )));
        }
        Ok(())
    }

    /// Stages serialized JSONL to a sibling temporary file and returns `(tmp_path, sha1_12)`.
    /// Used by `write_atomic` and transactional `apply` (which logs idempotency BEFORE rename).
    pub fn stage_atomic(&self, path: &str) -> Result<(PathBuf, String)> {
        let p = Path::new(path);
        if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir).map_err(|e| Error::os(&e, dir))?;
        }
        let tmp = p
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .join(format!(".{}.tmp.{}", base::file_name(p), std::process::id()));
        let content = self.to_jsonl();
        let hash = base::sha1_hex(content.as_bytes())[..12].to_string();
        use std::io::Write;
        let mut file=fs::File::create_new(&tmp).map_err(|e|Error::os(&e,&tmp))?;
        if let Err(e) = file.write_all(content.as_bytes()).and_then(|_|file.sync_all()) {
            let _ = fs::remove_file(&tmp);
            return Err(Error::os(&e, &tmp));
        }
        Ok((tmp, hash))
    }

    /// Writes atomically (tmp + rename). Caller should hold `lock_for(path)` across read-modify-write.
    pub fn write_atomic(&self, path: &str) -> Result<()> {
        let p = Path::new(path);
        let (tmp, _) = self.stage_atomic(path)?;
        if let Err(e) = fs::rename(&tmp, p) {
            let _ = fs::remove_file(&tmp);
            return Err(Error::os(&e, p));
        }
        Ok(())
    }
}

/// Canonical lock file path for `graph`, following even dangling `.graph` symlinks so callers
/// create the target directory rather than failing with `EEXIST` on a dangling symlink.
pub fn lock_path(graph: &str) -> Result<PathBuf> {
    let real_graph = base::realpath(Path::new(graph));
    let raw = real_graph.parent().unwrap_or(Path::new(".")).join(".graph").join("lock");
    base::resolve_path_following_dangling(&raw)
}

pub fn lock_for(graph: &str) -> Result<base::Lock> {
    let p = lock_path(graph)?;
    if let Some(dir) = p.parent() {
        let ignore = dir.join(".gitignore");
        if !dir.is_dir() {
            fs::create_dir_all(dir).map_err(|e| Error::os(&e, dir))?;
        }
        if !ignore.exists() {
            let _ = fs::write(&ignore, "*\n");
        }
    }
    let guard = base::lock(&p)?;
    crate::workspace::check_target(&base::realpath(Path::new(graph)))?;
    Ok(guard)
}

fn extensions(m: &Map<String, Value>, known: &[&str]) -> Map<String, Value> {
    m.iter().filter(|(k,_)| !known.contains(&k.as_str())).map(|(k,v)| (k.clone(),v.clone())).collect()
}

pub fn parse(text: &str, path: &str) -> Graph {
    let mut header = Map::new();
    let mut schema = String::new();
    let mut project = String::new();
    let mut records: IndexMap<String, Record> = IndexMap::new();
    let mut duplicates = Vec::new();
    let mut bad_lines = Vec::new();
    for (i, raw) in base::split_jsonl_lines(text).into_iter().enumerate() {
        let line_no = i + 1;
        let trimmed = base::strip(raw);
        if trimmed.is_empty() {
            continue;
        }
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(trimmed) else {
            bad_lines.push((line_no, base::take(trimmed, 80).to_string()));
            continue;
        };
        if let Some(s) = o.get("schema").and_then(Value::as_str) {
            if schema.is_empty() {
                schema = s.to_string();
                header = extensions(&o, &["schema","project"]);
            }
            if let Some(p) = o.get("project").and_then(Value::as_str) {
                project = p.to_string();
            }
            continue;
        }
        match Record::from_object(&o, line_no) {
            Ok(r) => {
                if records.contains_key(&r.id) {
                    duplicates.push(r);
                } else {
                    records.insert(r.id.clone(), r);
                }
            }
            Err(why) => bad_lines.push((line_no, format!("{} ({why})", base::take(trimmed, 80)))),
        }
    }
    let mut g = Graph::build(path, schema, project, records, duplicates, bad_lines);
    g.header = header;
    g
}

/// Read a v3 `graph.jsonl`, refusing anything that does not declare `research-graph/v3`.
pub fn load(path: &str) -> Result<Graph> {
    crate::workspace::check_target(Path::new(path))?;
    load_snapshot(path)
}

/// Only snapshot exchange may read a registered checkout's inactive copy.
pub(crate) fn load_snapshot(path: &str) -> Result<Graph> {
    let p = Path::new(path);
    let bytes = fs::read(p).map_err(|e| Error::os(&e, p))?;
    let fingerprint = base::sha1_hex(&bytes)[..12].to_string();
    let text = base::decode_text(bytes).map_err(|e| Error::os(&e, p))?;
    let mut g = parse(&text, path);
    g.fingerprint = fingerprint;
    if g.schema != SCHEMA {
        let got = if g.schema.is_empty() { "없음" } else { &g.schema };
        return Err(Error::graph(format!("{path}의 schema가 `{SCHEMA}`가 아닙니다 ({got}). 새 그래프는 `rgraph init`으로 만듭니다.")));
    }
    Ok(g)
}

// --- finding graph.jsonl under a folder -------------------------------------------------

const SKIP_DIRS: [&str; 10] = ["node_modules", "__pycache__", "venv", ".venv", "site-packages", "target", "dist", "build", "data", "runs"];
const MAX_DEPTH: usize = 3;
const MAX_ENTRIES: usize = 1000;
const MAX_DIRS: usize = 300;

fn is_graph_jsonl(p: &Path) -> bool {
    let Ok(bytes) = fs::read(p) else { return false };
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]);
    head.contains(SCHEMA)
}

/// Every v3 `graph.jsonl` up to three folders under `dir`, bounded for fast hook lookup.
pub fn find_under(dir: &Path) -> Vec<PathBuf> {
    let start = base::realpath(dir);
    let mut found=scan(&start);
    for p in &mut found { *p=crate::workspace::resolve(p); }
    if let Some(p)=crate::workspace::active(&start) {
        if !found.contains(&p){found.push(p);}
    }
    if !found.is_empty(){return found}
    let Some(tree)=start.ancestors().find(|p|p.join(".git").exists()) else{return found};
    for parent in start.ancestors(){
        if let Some(active)=crate::workspace::active(parent){return vec![active]}
        let p=parent.join("research/graph.jsonl");
        if p.is_file() && is_graph_jsonl(&p){return vec![p]}
        if parent==tree {break}
    }
    found
}

fn scan(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut visited = 0usize;
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((cur, depth)) = stack.pop() {
        let cand = cur.join("graph.jsonl");
        if cand.is_file() && is_graph_jsonl(&cand) {
            found.push(cand);
        }
        if depth >= MAX_DEPTH || visited >= MAX_DIRS {
            continue;
        }
        let Ok(rd) = fs::read_dir(&cur) else { continue };
        let mut subdirs = Vec::new();
        for (i, e) in rd.flatten().enumerate() {
            if i >= MAX_ENTRIES {
                break;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) && !e.path().join(".git").exists() {
                subdirs.push(e.path());
            }
        }
        subdirs.sort();
        for s in subdirs.into_iter().rev() {
            if visited >= MAX_DIRS {
                break;
            }
            visited += 1;
            stack.push((s, depth + 1));
        }
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_indexes() {
        let text = concat!(
            "{\"schema\": \"research-graph/v3\", \"project\": \"demo\"}\n",
            "{\"kind\": \"Question\", \"id\": \"root-q\", \"text\": \"Root?\", \"status\": \"open\", \"at\": \"2026-11-01\", \"positions\": [{\"at\": \"2026-11-10\", \"text\": \"Initial\"}]}\n",
            "{\"kind\": \"Question\", \"id\": \"child-q\", \"text\": \"Child?\", \"status\": \"open\", \"at\": \"2026-11-02\", \"under\": \"root-q\"}\n",
            "{\"kind\": \"Claim\", \"id\": \"c-old\", \"text\": \"Old claim.\", \"status\": \"supported\", \"at\": \"2026-11-03\", \"under\": \"child-q\"}\n",
            "{\"kind\": \"Claim\", \"id\": \"c-new\", \"text\": \"New claim.\", \"status\": \"supported\", \"at\": \"2026-11-12\", \"under\": \"child-q\", \"replaces\": [{\"id\": \"c-old\", \"why\": \"measured against c-other\"}]}\n",
            "{\"kind\": \"Work\", \"id\": \"w1\", \"text\": \"Run test.\", \"status\": \"done\", \"at\": \"2026-11-11\", \"under\": \"child-q\", \"outcomes\": [{\"at\": \"2026-11-12\", \"text\": \"Passed 95%.\", \"bears\": [{\"dir\": \"supports\", \"claim\": \"c-new\"}]}]}\n",
        );
        let g = parse(text, "graph.jsonl");
        assert_eq!(g.schema, SCHEMA);
        assert_eq!(g.project, "demo");
        assert!(g.bad_lines.is_empty());
        assert_eq!(g.replaced_by.get("c-old").map(String::as_str), Some("c-new"));
        assert!(!g.replaced_by.contains_key("c-other")); // reason text never parsed as replaced id
        assert_eq!(g.supports_weakens("c-new"), (1, 0));
        assert_eq!(g.stale_date(&g.records["root-q"]).as_deref(), Some("2026-11-12")); // descendant outcome!
        // Indirect ancestor gets 7-day grace (2 days < 7 -> None), while direct parent flags at 1 day
        assert_eq!(g.effective_stale_date(&g.records["root-q"]), None);
        let again = parse(&g.to_jsonl(), "graph.jsonl");
        assert_eq!(again.records.len(), g.records.len());
    }

    #[test]
    fn effective_stale_date_distinguishes_direct_and_ancestor_grace() {
        let text = concat!(
            "{\"schema\": \"research-graph/v3\", \"project\": \"grace\"}\n",
            "{\"kind\": \"Question\", \"id\": \"root-q\", \"text\": \"Root?\", \"status\": \"open\", \"at\": \"2026-11-01\", \"positions\": [{\"at\": \"2026-11-10\", \"text\": \"Root pos\"}]}\n",
            "{\"kind\": \"Question\", \"id\": \"mid-q\", \"text\": \"Mid?\", \"status\": \"open\", \"at\": \"2026-11-01\", \"under\": \"root-q\", \"positions\": [{\"at\": \"2026-11-16\", \"text\": \"Mid pos\"}]}\n",
            "{\"kind\": \"Question\", \"id\": \"leaf-q\", \"text\": \"Leaf?\", \"status\": \"open\", \"at\": \"2026-11-01\", \"under\": \"mid-q\", \"positions\": [{\"at\": \"2026-11-16\", \"text\": \"Leaf pos\"}]}\n",
            "{\"kind\": \"Work\", \"id\": \"w1\", \"text\": \"Run.\", \"status\": \"done\", \"at\": \"2026-11-17\", \"under\": \"leaf-q\", \"outcomes\": [{\"at\": \"2026-11-17\", \"text\": \"Done.\"}]}\n",
        );
        let g = parse(text, "graph.jsonl");
        // Direct parent `leaf-q` is 1 day behind -> stale immediately
        assert_eq!(g.effective_stale_date(&g.records["leaf-q"]).as_deref(), Some("2026-11-17"));
        // Indirect parent `mid-q` is 1 day behind (< 7) -> within grace
        assert_eq!(g.effective_stale_date(&g.records["mid-q"]), None);
        // Indirect ancestor `root-q` is 7 days behind (>= 7) -> stale
        assert_eq!(g.effective_stale_date(&g.records["root-q"]).as_deref(), Some("2026-11-17"));
        assert_eq!(g.effective_stale(&g.records["leaf-q"]), Some(StaleReason::Direct("2026-11-17".into())));
        assert_eq!(g.effective_stale(&g.records["root-q"]), Some(StaleReason::Ancestor("2026-11-17".into())));
    }

    #[test]
    fn unicode_separators_and_malformed_nested_fields() {
        let valid = concat!(
            "{\"schema\": \"research-graph/v3\", \"project\": \"uni\"}\n",
            "{\"kind\": \"Question\", \"id\": \"q1\", \"text\": \"Line\u{2028}sep\u{2029}next\u{0085}ok\", \"status\": \"open\", \"at\": \"2026-11-01\"}\n",
        );
        let g = parse(valid, "graph.jsonl");
        assert!(g.bad_lines.is_empty());
        assert!(g.ensure_clean().is_ok());
        let serialized = g.to_jsonl();
        assert_eq!(serialized.lines().count(), 2);
        let g2 = parse(&serialized, "graph.jsonl");
        assert!(g2.bad_lines.is_empty());
        assert_eq!(g2.records["q1"].text, "Line\u{2028}sep\u{2029}next\u{0085}ok");

        let broken = concat!(
            "{\"schema\": \"research-graph/v3\", \"project\": \"bad\"}\n",
            "{\"kind\": \"Question\", \"id\": \"q1\", \"text\": \"Root?\", \"status\": \"open\", \"at\": \"2026-11-01\"}\n",
            "{\"kind\": \"Work\", \"id\": \"w1\", \"text\": \"Run.\", \"status\": \"planned\", \"at\": \"2026-11-01\", \"under\": \"q1\", \"outcomes\": [\"lost\"]}\n",
        );
        let gb = parse(broken, "graph.jsonl");
        assert_eq!(gb.bad_lines.len(), 1);
        assert!(gb.ensure_clean().is_err());
    }

    fn unreviewed_refs(g: &Graph, qid: &str) -> Vec<(String, usize)> {
        g.unreviewed_direct_outcomes(&g.records[qid]).into_iter().map(|(w, i, _)| (w.id.clone(), i)).collect()
    }

    #[test]
    fn covers_compaction_is_idempotent_and_never_moves_the_unreviewed_set() {
        // Full snapshots, a `#N` spelling of an `oN` outcome with another hash, a `was` alias and an
        // unresolvable ref: the hard cases for "compare then record, entry by entry".
        let text = concat!(
            "{\"schema\": \"research-graph/v3\", \"project\": \"cov\"}\n",
            "{\"kind\": \"Question\", \"id\": \"q1\", \"text\": \"Q?\", \"status\": \"open\", \"at\": \"2026-11-01\", \"positions\": [",
            "{\"at\": \"2026-11-02\", \"text\": \"P1\", \"covers\": [\"w1#o1@aaaa1111\"]},",
            "{\"at\": \"2026-11-03\", \"text\": \"P2\", \"covers\": [\"w1#o1@aaaa1111\", \"w1#1@bbbb2222\", \"w1#o2@cccc3333\", \"gone#o9@dddd4444\"]},",
            "{\"at\": \"2026-11-04\", \"text\": \"P3\", \"covers\": [\"w1#1@bbbb2222\", \"old-w#o2@cccc3333\", \"gone#o9@dddd4444\"]},",
            "{\"at\": \"2026-11-05\", \"text\": \"P4\", \"covers\": [\"w1#o1@aaaa1111\", \"w1#o2@cccc3333\"]}]}\n",
            "{\"kind\": \"Work\", \"id\": \"w1\", \"text\": \"Run.\", \"status\": \"done\", \"at\": \"2026-11-01\", \"under\": \"q1\", \"was\": [\"old-w\"], \"outcomes\": [",
            "{\"id\": \"o1\", \"at\": \"2026-11-02\", \"text\": \"A.\"}, {\"id\": \"o2\", \"at\": \"2026-11-06\", \"text\": \"B.\"}]}\n",
        );
        let mut g = parse(text, "graph.jsonl");
        let original = g.records["q1"].positions.clone();
        let before = unreviewed_refs(&g, "q1");
        let shown_before = g.covers_deltas(&original);

        g.compact_position_covers("q1");
        let once = g.records["q1"].positions.clone();
        assert_eq!(once[0].covers, vec!["w1#o1@aaaa1111"]);
        assert_eq!(once[1].covers, vec!["w1#1@bbbb2222", "w1#o2@cccc3333", "gone#o9@dddd4444"]);
        assert!(once[2].covers.is_empty(), "{:?}", once[2].covers);
        assert_eq!(once[3].covers, original[3].covers, "the latest position keeps its full snapshot");
        assert_eq!(unreviewed_refs(&g, "q1"), before);
        assert_eq!(g.covers_deltas(&once), shown_before, "show renders the same deltas from either form");

        g.compact_position_covers("q1");
        assert_eq!(g.records["q1"].positions, once, "compaction is idempotent");
    }

    #[test]
    fn position_hash_is_sha1_of_at_and_text() {
        let p = Dated::new("2026-12-01".into(), None, "입장.".into(), Vec::new());
        assert_eq!(position_hash(&p), base::sha1_hex("2026-12-01|입장.".as_bytes())[..8]);
    }

    #[test]
    fn direct_stale_returns_direct_date_not_child_date() {
        let text = concat!(
            "{\"schema\": \"research-graph/v3\", \"project\": \"direct\"}\n",
            "{\"kind\": \"Question\", \"id\": \"parent\", \"text\": \"P?\", \"status\": \"open\", \"at\": \"2026-11-01\", \"positions\": [{\"at\": \"2026-11-01\", \"text\": \"P1\"}]}\n",
            "{\"kind\": \"Question\", \"id\": \"child\", \"text\": \"C?\", \"status\": \"open\", \"at\": \"2026-11-01\", \"under\": \"parent\", \"positions\": [{\"at\": \"2026-11-01\", \"text\": \"C1\"}]}\n",
            "{\"kind\": \"Work\", \"id\": \"wp\", \"text\": \"WP\", \"status\": \"done\", \"at\": \"2026-11-02\", \"under\": \"parent\", \"outcomes\": [{\"at\": \"2026-11-02\", \"text\": \"D2\"}]}\n",
            "{\"kind\": \"Work\", \"id\": \"wc\", \"text\": \"WC\", \"status\": \"done\", \"at\": \"2026-11-03\", \"under\": \"child\", \"outcomes\": [{\"at\": \"2026-11-03\", \"text\": \"D3\"}]}\n",
        );
        let g = parse(text, "graph.jsonl");
        assert_eq!(g.effective_stale(&g.records["parent"]), Some(StaleReason::Direct("2026-11-02".into())));
        assert_eq!(g.effective_stale(&g.records["child"]), Some(StaleReason::Direct("2026-11-03".into())));
    }
}
