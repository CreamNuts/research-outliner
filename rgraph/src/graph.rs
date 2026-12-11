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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dated {
    pub at: String,
    pub text: String,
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
    pub at: String,
    pub text: String,
    pub bears: Vec<Bear>,
    pub shows: Vec<Show>,
}

/// Short deterministic fingerprint of one outcome's `(at, text)` for optimistic `--amend` checks.
pub fn outcome_hash(o: &Outcome) -> String {
    let raw = format!("{}|{}", o.at, o.text);
    base::sha1_hex(raw.as_bytes())[..8].to_string()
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
    "kind", "id", "title", "text", "status", "at", "under", "in",
    "positions", "need", "expect", "outcomes", "ref", "by", "why", "on",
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

    pub fn latest_date(&self) -> &str {
        let mut best = self.at.as_str();
        for p in &self.positions {
            if p.at.as_str() > best {
                best = &p.at;
            }
        }
        for o in &self.outcomes {
            if o.at.as_str() > best {
                best = &o.at;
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
        if let Some(u) = self.under.as_deref().filter(|s| !s.is_empty()) {
            m.insert("under".into(), json!(u));
        }
        if let Some(i) = self.in_conv.as_deref().filter(|s| !s.is_empty()) {
            m.insert("in".into(), json!(i));
        }
        if !self.positions.is_empty() {
            let ps: Vec<Value> = self.positions.iter().map(|p| json!({"at": p.at, "text": p.text})).collect();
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
                    let mut om = Map::new();
                    om.insert("at".into(), json!(o.at));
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

    fn from_object(o: &Map<String, Value>, line: usize) -> Option<Record> {
        let str_opt = |k: &str| o.get(k).and_then(Value::as_str).map(base::strip).filter(|s| !s.is_empty()).map(str::to_string);
        let str_req = |k: &str| str_opt(k).unwrap_or_default();
        let str_vec = |k: &str| -> Vec<String> {
            match o.get(k) {
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(base::strip).filter(|s| !s.is_empty()).map(str::to_string).collect(),
                Some(Value::String(s)) if !base::strip(s).is_empty() => vec![base::strip(s).to_string()],
                _ => Vec::new(),
            }
        };
        let kind = str_opt("kind")?;
        let id = str_opt("id")?;
        let positions = o
            .get("positions")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| {
                        let m = v.as_object()?;
                        Some(Dated {
                            at: m.get("at").and_then(Value::as_str).map(base::strip).unwrap_or("").to_string(),
                            text: m.get("text").and_then(Value::as_str).map(base::strip).unwrap_or("").to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let outcomes = o
            .get("outcomes")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| {
                        let m = v.as_object()?;
                        let bears = m
                            .get("bears")
                            .and_then(Value::as_array)
                            .map(|ba| {
                                ba.iter()
                                    .filter_map(|bv| {
                                        let bm = bv.as_object()?;
                                        Some(Bear {
                                            dir: bm.get("dir").and_then(Value::as_str).map(base::strip).unwrap_or("").to_string(),
                                            claim: bm.get("claim").and_then(Value::as_str).map(base::strip).unwrap_or("").to_string(),
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let shows = m
                            .get("shows")
                            .and_then(Value::as_array)
                            .map(|sa| {
                                sa.iter()
                                    .filter_map(|sv| {
                                        let sm = sv.as_object()?;
                                        Some(Show {
                                            dir: sm.get("dir").and_then(Value::as_str).map(base::strip).unwrap_or("").to_string(),
                                            path: sm.get("path").and_then(Value::as_str).map(base::strip).unwrap_or("").to_string(),
                                            caption: sm.get("caption").and_then(Value::as_str).map(base::strip).unwrap_or("").to_string(),
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        Some(Outcome {
                            at: m.get("at").and_then(Value::as_str).map(base::strip).unwrap_or("").to_string(),
                            text: m.get("text").and_then(Value::as_str).map(base::strip).unwrap_or("").to_string(),
                            bears,
                            shows,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let replaces = o
            .get("replaces")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| match v {
                        Value::String(s) if !base::strip(s).is_empty() => Some(Replace { id: base::strip(s).to_string(), why: None }),
                        Value::Object(m) => {
                            let rid = m.get("id").and_then(Value::as_str).map(base::strip).filter(|s| !s.is_empty())?.to_string();
                            let why = m.get("why").and_then(Value::as_str).map(base::strip).filter(|s| !s.is_empty()).map(str::to_string);
                            Some(Replace { id: rid, why })
                        }
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut extra = Map::new();
        for (k, v) in o {
            if !KNOWN_KEYS.contains(&k.as_str()) {
                extra.insert(k.clone(), v.clone());
            }
        }

        Some(Record {
            kind,
            id,
            title: str_opt("title"),
            text: str_req("text"),
            status: str_req("status"),
            at: str_req("at"),
            under: str_opt("under"),
            in_conv: str_opt("in"),
            replaces,
            uses: str_vec("uses"),
            was: str_vec("was"),
            body: str_opt("body"),
            detail: str_opt("detail"),
            positions,
            need: str_opt("need"),
            expect: str_opt("expect"),
            refs: str_vec("ref"),
            outcomes,
            by: str_opt("by"),
            why: str_opt("why"),
            on: str_vec("on"),
            extra,
            line,
        })
    }
}

pub struct Graph {
    pub path: String,
    pub schema: String,
    pub project: String,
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
            path: path.to_string(),
            schema,
            project,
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

    /// Latest outcome date across Works directly under `qid` (non-recursive).
    pub fn direct_latest_outcome_date(&self, qid: &str) -> Option<String> {
        self.under(qid)
            .into_iter()
            .filter(|r| r.kind == "Work")
            .flat_map(|r| r.outcomes.iter())
            .map(|o| o.at.as_str())
            .filter(|d| !d.is_empty())
            .max()
            .map(str::to_string)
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
        (latest.as_str() > cur.at.as_str()).then_some(latest)
    }

    /// Actionable staleness for UI/checks: flags immediately when a direct Work under `q` has a
    /// newer outcome, and gives indirect ancestor Questions a 7-day grace window so deep trees
    /// don't trigger daily copy-paste position updates on every leaf run.
    pub fn effective_stale_date(&self, q: &Record) -> Option<String> {
        const ANCESTOR_STALE_GRACE_DAYS: i64 = 7;
        let cur = q.position()?;
        let latest = self.latest_outcome_date(&q.id)?;
        if latest.as_str() <= cur.at.as_str() {
            return None;
        }
        let direct_stale = self
            .direct_latest_outcome_date(&q.id)
            .is_some_and(|d| d.as_str() > cur.at.as_str());
        if direct_stale || base::days_between(&cur.at, &latest).is_none_or(|d| d >= ANCESTOR_STALE_GRACE_DAYS) {
            Some(latest)
        } else {
            None
        }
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
        let mut meta = Map::new();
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

    /// Writes atomically (tmp + rename). Caller should hold `lock_for(path)` across read-modify-write.
    pub fn write_atomic(&self, path: &str) -> Result<()> {
        let p = Path::new(path);
        if let Some(dir) = p.parent() {
            fs::create_dir_all(dir).map_err(|e| Error::os(&e, dir))?;
        }
        let tmp = p.parent().unwrap_or(Path::new(".")).join(format!(".{}.tmp.{}", base::file_name(p), std::process::id()));
        let content = self.to_jsonl();
        fs::write(&tmp, content).map_err(|e| Error::os(&e, &tmp))?;
        fs::rename(&tmp, p).map_err(|e| Error::os(&e, p))
    }
}

pub fn lock_for(graph: &str) -> Result<base::Lock> {
    let p = Path::new(graph).parent().unwrap_or(Path::new(".")).join(".graph").join("lock");
    if let Some(dir) = p.parent() {
        let ignore = dir.join(".gitignore");
        if !dir.is_dir() {
            fs::create_dir_all(dir).map_err(|e| Error::os(&e, dir))?;
        }
        if !ignore.exists() {
            let _ = fs::write(&ignore, "*\n");
        }
    }
    base::lock(&p)
}

pub fn parse(text: &str, path: &str) -> Graph {
    let mut schema = String::new();
    let mut project = String::new();
    let mut records: IndexMap<String, Record> = IndexMap::new();
    let mut duplicates = Vec::new();
    let mut bad_lines = Vec::new();
    for (i, raw) in base::splitlines(text).into_iter().enumerate() {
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
            }
            if let Some(p) = o.get("project").and_then(Value::as_str) {
                project = p.to_string();
            }
            continue;
        }
        match Record::from_object(&o, line_no) {
            Some(r) => {
                if records.contains_key(&r.id) {
                    duplicates.push(r);
                } else {
                    records.insert(r.id.clone(), r);
                }
            }
            None => bad_lines.push((line_no, base::take(trimmed, 80).to_string())),
        }
    }
    Graph::build(path, schema, project, records, duplicates, bad_lines)
}

/// Read a v3 `graph.jsonl`, refusing anything that does not declare `research-graph/v3`.
pub fn load(path: &str) -> Result<Graph> {
    let text = base::read_text(Path::new(path)).map_err(|e| Error::os(&e, Path::new(path)))?;
    let g = parse(&text, path);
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
            if e.file_type().is_ok_and(|t| t.is_dir()) {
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
    }
}
