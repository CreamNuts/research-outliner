//! Per-conversation logs and the global pointers that find them.
//!
//! Each conversation appends only to its own log, so no two writers share a file and nothing
//! needs a lock:
//!
//! ```text
//! <graph dir>/.graph/sessions/<conversation key as a file name>.jsonl
//! ```
//!
//! One JSON object per line, `{"t": iso, "e": kind, ...fields}`, where kind and its fields are
//! exactly one variant of `New`. `on` and `joined` name the agent and the native session that
//! acted; the session of the latest of them is the conversation's current one.
//!
//! Global pointers let a hook or a command find the conversation in one read, from either the
//! T3 thread it runs in or its own session id:
//!
//! ```text
//! ~/.research-graph/threads/<conversation key as a file name>   graph path, then the key
//! ~/.research-graph/sessions/<native session id>                graph path, then the key
//! ```
//!
//! Where the home cannot be written (e.g. a sandboxed agent) pointers are skipped, and a caller
//! finds its log beside a graph under the folders it works in, or via `.graph/natives/<key>.key`.

use crate::base::{self, Error, Result};
use crate::conv::{Agent, Caller, Key, Native};
use crate::graph;
use indexmap::IndexSet;
use serde_json::{json, Map, Value};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The session-log event union.
pub enum New<'a> {
    /// research mode switched on; `question` may be null, `graph` is absolute
    On { question: Option<&'a str>, graph: &'a str, native: Option<&'a Native> },
    /// a session other than the current one acted, and took the conversation over
    Joined { native: &'a Native },
    Off,
    /// the current session ended
    Ended,
    Read(&'a [String]),
    Write { deferred: bool, maintenance: bool, outcomes: &'a [String], ids: &'a [String], primary: Option<&'a str>, hash: Option<&'a str> },
    /// the last prompt the hooks handled ("changed since" starts here); `input` is a hash of the
    /// user's input where the agent asks before every model call (Antigravity); `hash` is the
    /// graph file fingerprint observed at this prompt.
    Seen { checkout: Option<String>, owner: Option<&'a Native>, input: Option<&'a str>, hash: Option<&'a str> },
    /// a write-gap reminder pulse (or periodic rules/syntax refresh); separate from `seen` so it
    /// never advances `since()` or masks external changes.
    Nudge { gap: bool, rules: bool, syntax: bool },
}

const KINDS: [&str; 8] = ["on", "joined", "off", "ended", "read", "write", "seen", "nudge"];
const MODE_EVENTS: [&str; 4] = ["on", "joined", "off", "ended"];

impl New<'_> {
    fn line(&self) -> String {
        let kind = match self {
            New::On { .. } => "on",
            New::Joined { .. } => "joined",
            New::Off => "off",
            New::Ended => "ended",
            New::Read(_) => "read",
            New::Write { .. } => "write",
            New::Seen { .. } => "seen",
            New::Nudge { .. } => "nudge",
        };
        let mut m = Map::new();
        m.insert("t".into(), json!(base::now_iso()));
        m.insert("e".into(), json!(kind));
        let native = |m: &mut Map<String, Value>, n: Option<&Native>| {
            m.insert("agent".into(), json!(n.map(|n| n.agent.name())));
            m.insert("native".into(), json!(n.map(|n| &n.id)));
        };
        match self {
            New::On { question, graph, native: n } => {
                m.insert("question".into(), json!(question));
                m.insert("graph".into(), json!(graph));
                native(&mut m, *n);
            }
            New::Joined { native: n } => {
                native(&mut m, Some(n));
            }
            New::Read(ids) => {
                m.insert("ids".into(), json!(ids));
            }
            New::Write { ids, primary, hash, maintenance, outcomes, deferred } => {
                if *deferred { m.insert("deferred".into(), json!(true)); }
                if *maintenance { m.insert("maintenance".into(), json!(true)); }
                if !outcomes.is_empty() { m.insert("outcomes".into(), json!(outcomes)); }
                m.insert("ids".into(), json!(ids));
                if ids.len() > 1 {
                    if let Some(p) = primary.filter(|s| !s.is_empty()) {
                        m.insert("primary".into(), json!(p));
                    }
                }
                if let Some(h) = hash {
                    m.insert("hash".into(), json!(h));
                }
            }
            New::Seen { owner, input, hash, checkout } => {
                if let Some(id) = checkout { m.insert("checkout".into(), json!(id)); }
                native(&mut m, *owner);
                m.insert("input".into(), json!(input));
                if let Some(h) = hash {
                    m.insert("hash".into(), json!(h));
                }
            }
            New::Nudge { gap, rules, syntax } => {
                m.insert("rules".into(), json!(rules));
                if *syntax {
                    m.insert("syntax".into(), json!(true));
                }
                if *gap != (!*rules && !*syntax) {
                    m.insert("gap".into(), json!(gap));
                }
            }
            New::Off | New::Ended => {}
        }
        base::dumps(&Value::Object(m), false)
    }
}

/// One logged event as read back.
pub struct Event {
    pub t: String,
    pub e: String,
    pub ids: Vec<String>,
    pub primary: Option<String>,
    pub maintenance: bool,
    pub deferred: bool,
    pub checkout: Option<String>,
    pub outcomes: Vec<String>,
    pub question: Option<String>,
    pub graph: Option<String>,
    pub native: Option<Native>,
    pub input: Option<String>,
    pub hash: Option<String>,
    pub gap: bool,
    pub rules: bool,
    pub syntax: bool,
}

impl Event {
    fn starts_turn(&self) -> bool {
        self.e == "seen" || self.e == "on"
    }

    fn parse(line: &str) -> Option<Event> {
        let v: Value = serde_json::from_str(line).ok()?;
        let o = v.as_object()?;
        let e = o.get("e")?.as_str().filter(|e| KINDS.contains(e))?;
        let text = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
        let ids = o.get("ids").and_then(Value::as_array).map_or_else(Vec::new, |a| {
            a.iter().filter_map(Value::as_str).map(str::to_string).collect()
        });
        let native = text("agent").and_then(|a| Agent::parse(&a)).zip(text("native")).and_then(|(a, id)| Native::new(a, &id));
        let rules = o.get("rules").and_then(Value::as_bool).unwrap_or(false);
        let syntax = o.get("syntax").and_then(Value::as_bool).unwrap_or(false);
        // Legacy v0.0.6 logs omit `gap`: only plain nudges (`!rules && !syntax`) delivered the
        // write-gap reminder, whereas passive syntax/rules refreshes did not.
        let gap = o.get("gap").and_then(Value::as_bool).unwrap_or(!rules && !syntax);
        Some(Event {
            t: text("t").unwrap_or_default(),
            e: e.to_string(),
            ids,
            primary: text("primary"),
            deferred: v["deferred"].as_bool().unwrap_or(false),
            checkout: text("checkout"),
            maintenance: v["maintenance"].as_bool().unwrap_or(false),
            outcomes: v["outcomes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect(),
            question: text("question"),
            graph: text("graph"),
            native,
            input: text("input"),
            hash: text("hash"),
            gap,
            rules,
            syntax,
        })
    }
}

pub fn home() -> PathBuf {
    match std::env::var_os("RGRAPH_HOME").filter(|v| !v.is_empty()) {
        Some(h) => PathBuf::from(h),
        None => base::home_dir().join(".research-graph"),
    }
}

/// `<graph dir>/.graph`: this plugin's working state beside the graph, never part of git history.
pub fn state_dir(graph: &str) -> PathBuf {
    Path::new(graph).parent().unwrap_or(Path::new("")).join(".graph")
}

pub fn log_dir(graph: &str) -> PathBuf {
    state_dir(graph).join("sessions")
}

pub fn log_path(graph: &str, key: &Key) -> PathBuf {
    log_dir(graph).join(format!("{}.jsonl", key.file_name()))
}

/// A file of this conversation's own under `.graph/<kind>/`.
pub fn own_file(graph: &str, kind: &str, key: &Key, ext: &str) -> PathBuf {
    state_dir(graph).join(kind).join(format!("{}.{ext}", key.file_name()))
}

/// Creates the folder of a file under `.graph/`, and `.graph/.gitignore` with the first one.
pub fn make_dir(graph: &str, file: &Path) -> Result<()> {
    let resolved = base::resolve_path_following_dangling(file)?;
    let dir = resolved.parent().unwrap();
    if dir.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|e| Error::os(&e, dir))?;
    let state = base::resolve_path_following_dangling(&state_dir(graph))?;
    let ignore = state.join(".gitignore");
    if !ignore.exists() {
        fs::write(&ignore, "*\n").map_err(|e| Error::os(&e, &ignore))?;
    }
    Ok(())
}

pub fn append(graph: &str, key: &Key, ev: New) -> Result<()> {
    let p = log_path(graph, key);
    // Serialize the cutover with writers still targeting the original checkout.
    let path=Path::new(graph);
    let _events=if path.parent().and_then(Path::parent).is_some_and(|t|t.join(".git").exists() && t.join("research/graph.jsonl")==path){
        let lock=state_dir(graph).join("events.lock");
        make_dir(graph,&lock)?;
        let guard=base::lock(&lock)?;
        crate::workspace::check_target(path)?;
        Some(guard)
    }else{None};
    let line=format!("{}\n",ev.line());
    let result=append_line(graph,&p,&line);
    if result.as_ref().is_err_and(|e|e.kind=="PermissionError") && matches!(ev,New::Joined{..}|New::Seen{..}|New::Nudge{..}|New::Ended) {
        if let Some(local)=crate::workspace::local_session(graph,key){
            let snapshot=crate::workspace::evidence(graph);
            return append_line(&snapshot.to_string_lossy(),&local,&line);
        }
    }
    result
}

fn append_line(graph:&str,p:&Path,line:&str)->Result<()> {
    make_dir(graph, p)?;
    let mut fh = OpenOptions::new().create(true).append(true).open(&p).map_err(|e| Error::os(&e, &p))?;
    fh.write_all(line.as_bytes()).map_err(|e| Error::os(&e, &p))
}

pub fn read_log(path: &Path) -> Vec<Event> {
    let Ok(bytes) = fs::read(path) else { return Vec::new() };
    String::from_utf8_lossy(&bytes).split('\n').filter_map(Event::parse).collect()
}

// --- global pointers -------------------------------------------------------------------

pub struct Found {
    pub graph: String,
    pub key: Key,
}

fn read_pointer(path: &Path, legacy: Option<&str>) -> Option<Found> {
    let text = fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&text);
    let mut lines = base::splitlines(&text).into_iter().map(base::strip);
    let graph = lines.next().filter(|g| !g.is_empty())?.to_string();
    let key = Key::parse(lines.next().filter(|k| !k.is_empty()).or(legacy)?)?;
    Some(Found { graph, key })
}

fn thread_pointer(thread: &str) -> Option<PathBuf> {
    Key::thread(thread).map(|k| home().join("threads").join(k.file_name()))
}

fn native_pointer(n: &Native) -> PathBuf {
    home().join("sessions").join(&n.id)
}

fn binding(root:&Path,key:&Key)->PathBuf{
    home().join("bindings").join(base::sha1_hex(base::realpath(root).as_os_str().as_encoded_bytes())).join(key.file_name())
}
pub fn bind_explicit(graph:&str,key:&Key){
    write_pointer(&binding(&base::cwd(),key),&Found{graph:graph.into(),key:key.clone()});
}
fn candidates(caller: &Caller) -> Vec<Found> {
    let keys = caller.keys();
    if keys.is_empty() { return Vec::new(); }
    let mut graphs: IndexSet<String> = caller.roots.iter().flat_map(|r| graph::find_under(r))
        .map(|p| base::realpath(&p).to_string_lossy().into_owned()).collect();
    for root in &caller.roots {
        // An already active conversation still needs a corruption diagnostic.
        let p=base::realpath(root).join("research/graph.jsonl");
        if p.is_file() {graphs.insert(crate::workspace::resolve(&p).to_string_lossy().into_owned());}
        for key in &keys {
            if let Some(f)=read_pointer(&binding(root,key),None).filter(|f|&f.key==key) {
                let path=crate::workspace::resolve(Path::new(&f.graph));
                if path.is_file(){graphs.insert(path.to_string_lossy().into_owned());}
            }
        }
    }
    let mut cands: Vec<Found> = Vec::new();
    let mut push_unique = |f: Found| {
        if caller.thread.is_some() && !keys.contains(&f.key) { return; }
        if crate::workspace::check_target(Path::new(&f.graph)).is_err() { return; }
        if !cands.iter().any(|x| x.graph == f.graph && x.key == f.key) {
            cands.push(f);
        }
    };
    if let Some(f) = caller.thread.as_deref().and_then(thread_pointer).and_then(|p| read_pointer(&p, None)) {
        if graphs.contains(&f.graph) {
            push_unique(f);
        }
    }
    if let Some(f) = caller.native.as_ref().and_then(|n| read_pointer(&native_pointer(n), Some(&n.id))) {
        if graphs.contains(&f.graph) {
            push_unique(f);
        }
    }
    for f in beside_graphs_all(caller, graphs) {
        push_unique(f);
    }
    cands
}

/// Plain off closes each visible binding for this conversation. Explicit
/// --graph stays scoped to a single file.
pub fn close_all(caller: &Caller) -> Result<bool> {
    let mut closed = false;
    let found = candidates(caller);
    // Without a thread id, a native alias can coexist with a standalone session.
    // Only the resolved conversation owns the off request.
    let selected = if caller.thread.is_none() { find(caller).map(|f| f.key) } else { None };
    for f in found {
        if caller.thread.is_none() && selected.as_ref() != Some(&f.key) { continue; }
        let s = load_session(&f.graph, &f.key);
        if s.state() != "off" {
            append(&f.graph, &f.key, New::Off)?;
            closed = true;
        }
    }
    Ok(closed)
}

pub fn find(caller: &Caller) -> Option<Found> {
    let cands = candidates(caller);

    // Rank by active mode (`on` > `ended`; ignore `off` and write-only logs with no mode event),
    // then newest `on`/`joined` timestamp. Refuse ambiguous ties across distinct graphs.
    let mut ranked: Vec<(u8, String, Found)> = Vec::new();
    for f in cands {
        let s = load_session(&f.graph, &f.key);
        let Some(mode_t) = s.latest_mode_t().map(str::to_string) else {
            continue;
        };
        let tier = match s.state() {
            "on" => 2u8,
            "ended" => 1u8,
            _ => continue,
        };
        ranked.push((tier, mode_t, f));
    }
    if ranked.is_empty() {
        return None;
    }
    ranked.sort_by(|a, b| (b.0, b.1.as_str()).cmp(&(a.0, a.1.as_str())));
    let top_tier = ranked[0].0;
    let top_t = ranked[0].1.as_str();
    let tied_distinct_graphs = ranked
        .iter()
        .skip(1)
        .take_while(|r| r.0 == top_tier && r.1.as_str() == top_t)
        .any(|r| r.2.graph != ranked[0].2.graph);
    if tied_distinct_graphs {
        return None;
    }
    Some(ranked.into_iter().next().unwrap().2)
}

fn beside_graphs_all(caller: &Caller, graphs: IndexSet<String>) -> Vec<Found> {
    let keys = caller.keys();
    if keys.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    for graph in graphs {
        let acted = caller.native.as_ref().and_then(|n| fs::read_to_string(alias(&graph, n)).ok()).and_then(|k| Key::parse(base::strip(&k)));
        for k in keys.iter().cloned().chain(acted) {
            if log_path(&graph, &k).is_file() && !out.iter().any(|x: &Found| x.graph == graph && x.key == k) {
                out.push(Found { graph: graph.clone(), key: k });
            }
        }
    }
    out
}

fn alias(graph: &str, n: &Native) -> PathBuf {
    own_file(graph, "natives", &Key::native(n), "key")
}

fn write_pointer(path: &Path, found: &Found) {
    let d = path.parent().unwrap();
    let tmp = d.join(format!(".{}.tmp", base::file_name(path)));
    let _ = fs::create_dir_all(d)
        .and_then(|_| fs::write(&tmp, format!("{}\n{}\n", found.graph, found.key.as_str())))
        .and_then(|_| fs::rename(&tmp, path));
}

pub fn point(caller: &Caller, found: &Found) {
    if let Some(p) = caller.thread.as_deref().filter(|t| Key::thread(t).as_ref() == Some(&found.key)).and_then(thread_pointer) {
        write_pointer(&p, found);
    }
    if let Some(n) = &caller.native {
        write_pointer(&native_pointer(n), found);
        if Key::native(n) != found.key {
            let p = alias(&found.graph, n);
            let _ = make_dir(&found.graph, &p).and_then(|_| fs::write(&p, found.key.as_str()).map_err(|e| Error::os(&e, &p)));
        }
    }
}

// --- one conversation, as its log tells it -----------------------------------------------

pub struct Session {
    pub key: Key,
    pub events: Vec<Event>,
}

impl Session {
    pub fn on(&self) -> bool {
        self.state() == "on"
    }

    pub fn state(&self) -> &str {
        match self.events.iter().rev().find(|e| MODE_EVENTS.contains(&e.e.as_str())).map(|e| e.e.as_str()) {
            Some("on" | "joined") => "on",
            Some(s) => s,
            None => "off",
        }
    }

    pub fn current(&self) -> Option<Native> {
        let latest = self.events.iter().rev().find(|e| e.e == "on" || e.e == "joined");
        latest.and_then(|e| e.native.clone()).or_else(|| self.key.legacy())
    }

    pub fn question(&self) -> Option<&str> {
        self.events.iter().rev().find(|e| e.e == "on").and_then(|e| e.question.as_deref())
    }

    pub fn graph(&self) -> Option<&str> {
        self.events.iter().rev().find(|e| e.e == "on").and_then(|e| e.graph.as_deref())
    }

    pub fn latest_mode_t(&self) -> Option<&str> {
        self.events.iter().rev().find(|e| e.e == "on" || e.e == "joined").map(|e| e.t.as_str())
    }

    pub fn since(&self) -> Option<&str> {
        self.events.iter().rev().find(|e| e.starts_turn()).map(|e| e.t.as_str())
    }

    pub fn written_this_turn(&self) -> Vec<String> {
        let turn = self.events.iter().rev().take_while(|e| !e.starts_turn());
        turn.filter(|e| e.e == "write").flat_map(|e| e.ids.iter().cloned()).collect()
    }

    pub fn hook_unconfirmed(&self) -> bool {
        let mut writes = 0;
        for e in self.events.iter().rev() {
            match e.e.as_str() {
                "seen" => return false,
                "joined" | "on" => break,
                "write" if !e.maintenance => writes += 1,
                _ => {}
            }
        }
        writes >= 2 && base::minutes_since(self.latest_mode_t()) >= 30.0
    }

    pub fn seen_input(&self) -> Option<&str> {
        self.events.iter().rev().take_while(|e| !MODE_EVENTS.contains(&e.e.as_str())).find(|e| e.e == "seen").and_then(|e| e.input.as_deref())
    }

    pub fn last_seen_t(&self) -> Option<&str> {
        self.events.iter().rev().find(|e| e.e == "seen").map(|e| e.t.as_str())
    }

    pub fn last_graph_hash(&self) -> Option<&str> {
        self.events
            .iter()
            .rev()
            .find(|e| matches!(e.e.as_str(), "seen" | "write") && e.hash.as_deref().is_some_and(|h| !h.is_empty()))
            .and_then(|e| e.hash.as_deref())
    }

    pub fn has_write_hash(&self, h: &str) -> bool {
        self.events.iter().any(|e| e.e == "write" && e.hash.as_deref() == Some(h))
    }

    /// Write-gap telemetry since the latest `write` or `on` event, used by the reminder pulse.
    pub fn write_gap(&self) -> WriteGap<'_> {
        let base_idx = self.events.iter().rposition(|e| (e.e == "write" && !e.maintenance) || e.e == "on");
        let tail = match base_idx {
            Some(i) => &self.events[i + 1..],
            None => &self.events[..],
        };
        let last_write_or_on_t = base_idx.map(|i| self.events[i].t.as_str());
        let seen_since_write = tail.iter().filter(|e| e.e == "seen").count();
        // Count only nudges that actually delivered the write-gap reminder (`e.gap`); passive
        // syntax/rules refreshes must never reset the gap clock or escalate backoff.
        let nudges_since_write = tail.iter().filter(|e| e.e == "nudge" && e.gap).count();
        let last_nudge_rel = tail.iter().rposition(|e| e.e == "nudge" && e.gap);
        let after_nudge = match last_nudge_rel {
            Some(j) => &tail[j + 1..],
            None => tail,
        };
        let seen_since_nudge = after_nudge.iter().filter(|e| e.e == "seen").count();
        let last_nudge_or_write_t = last_nudge_rel.map(|j| tail[j].t.as_str()).or(last_write_or_on_t);
        let last_rules_t = self
            .events
            .iter()
            .rev()
            .find(|e| e.e == "on" || e.e == "joined" || (e.e == "nudge" && e.rules))
            .map(|e| e.t.as_str());
        let last_syntax_idx = self
            .events
            .iter()
            .rposition(|e| e.e == "on" || e.e == "joined" || (e.e == "nudge" && (e.rules || e.syntax)));
        let last_syntax_t = last_syntax_idx.map(|i| self.events[i].t.as_str());
        let seen_since_syntax = match last_syntax_idx {
            Some(i) => self.events[i + 1..].iter().filter(|e| e.e == "seen").count(),
            None => self.events.iter().filter(|e| e.e == "seen").count(),
        };
        WriteGap {
            seen_since_write,
            last_write_or_on_t,
            nudges_since_write,
            seen_since_nudge,
            last_nudge_or_write_t,
            last_rules_t,
            last_syntax_t,
            seen_since_syntax,
        }
    }

    /// Ids this conversation read or wrote, most recent first, each once.
    pub fn ids(&self, kind: &str) -> Vec<String> {
        let mut out: IndexSet<String> = IndexSet::new();
        for e in self.events.iter().rev().filter(|e| e.e == kind && !e.maintenance) {
            out.extend(e.ids.iter().cloned());
        }
        out.into_iter().collect()
    }
}

pub fn load_session(graph: &str, key: &Key) -> Session {
    let mut events=read_log(&log_path(graph,key));
    if let Some(local)=crate::workspace::local_session(graph,key){
        // Local delivery receipts cannot open or revive research mode.
        if events.iter().rev().find(|e|MODE_EVENTS.contains(&e.e.as_str())).is_some_and(|e|e.e!="off"){
            events.extend(read_log(&local).into_iter().filter(|e|matches!(e.e.as_str(),"joined"|"seen"|"nudge"|"ended")));
            events.sort_by(|a,b|a.t.cmp(&b.t));
        }
    }
    Session {key:key.clone(),events}
}

pub fn all_sessions(graph: &str) -> Vec<Session> {
    let d = log_dir(graph);
    let Ok(entries) = fs::read_dir(&d) else { return Vec::new() };
    let mut names: Vec<String> = entries.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".jsonl")).collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|n| Key::from_file_name(&n[..n.len() - 6]).map(|k| (n, k)))
        .map(|(n, key)| Session { events: read_log(&d.join(n)), key })
        .collect()
}

pub struct WriteGap<'a> {
    pub seen_since_write: usize,
    pub last_write_or_on_t: Option<&'a str>,
    pub nudges_since_write: usize,
    pub seen_since_nudge: usize,
    pub last_nudge_or_write_t: Option<&'a str>,
    pub last_rules_t: Option<&'a str>,
    pub last_syntax_t: Option<&'a str>,
    pub seen_since_syntax: usize,
}

/// Records a graph write to the caller's session log even when research mode is off (if the
/// caller has a session/thread key), so active conversations watching the same graph see external
/// CLI/splice edits in their `prompt` hook while the writer's own hooks stay silent.
pub fn log_write_any(
    graph: &str,
    caller: &Caller,
    act: Option<&Active>,
    ids: &[String],
    primary: Option<&str>,
    hash: Option<&str>,
    maintenance: bool,
    outcomes: &[String],
) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    if let Some(a) = act {
        return append(&a.graph, &a.session.key, New::Write { ids, primary, hash, maintenance, outcomes, deferred: false });
    }
    if let Some(key) = caller.keys().into_iter().next() {
        return append(graph, &key, New::Write { ids, primary, hash, maintenance, outcomes, deferred: false });
    }
    Ok(())
}

pub struct Active {
    pub graph: String,
    pub session: Session,
    pub newcomer: bool,
}

pub struct Peeked {
    pub graph: String,
    pub session: Session,
}

/// Read-only lookup of the caller's active conversation (including a T3 thread being taken over
/// by another agent before its first hook or command runs). Never appends `joined` or writes
/// pointers, so `where --json` stays pure JSON and does not swallow the newcomer rules.
pub fn peek(caller: &Caller) -> Option<Peeked> {
    let found = find(caller)?;
    let s = load_session(&found.graph, &found.key);
    let active = match (s.state(), &caller.native) {
        ("on", _) => true,
        ("ended", Some(n)) => s.current().as_ref() != Some(n),
        _ => false,
    };
    active.then_some(Peeked { graph: found.graph, session: s })
}

pub fn active(caller: &Caller, reopen: bool) -> Result<Option<Active>> {
    let Some(found) = find(caller) else { return Ok(None) };
    let s = load_session(&found.graph, &found.key);
    let current = s.current();
    let join = match (s.state(), &caller.native) {
        ("on", Some(n)) => current.as_ref() != Some(n),
        ("ended", Some(n)) => current.as_ref() != Some(n) || reopen,
        ("on", None) => false,
        _ => return Ok(None),
    };
    if !join {
        return Ok(s.on().then_some(Active { graph: found.graph, session: s, newcomer: false }));
    }
    let native = caller.native.as_ref().unwrap();
    let newcomer = current.as_ref() != Some(native);
    if append(&found.graph, &found.key, New::Joined { native }).is_err() {
        return Ok(Some(Active { session: s, graph: found.graph, newcomer: true }));
    }
    point(&Caller { native: Some(native.clone()), ..Caller::default() }, &found);
    Ok(Some(Active { session: load_session(&found.graph, &found.key), graph: found.graph, newcomer }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_lines(lines: &[&str]) -> Session {
        Session {
            key: Key::parse("t3:abc").unwrap(),
            events: lines.iter().filter_map(|l| Event::parse(l)).collect(),
        }
    }

    #[test]
    fn passive_syntax_and_rules_nudges_never_starve_write_gap() {
        // Legacy v0.0.6 lines (no `gap` field): syntax/rules refreshes parse as gap=false,
        // plain `rules:false` parses as gap=true, and combined lines preserve explicit `gap:true`.
        let s = parse_lines(&[
            r#"{"t":"2026-12-01T00:00:00.000000+00:00","e":"on","question":"q1","graph":"/g"}"#,
            r#"{"t":"2026-12-01T01:00:00.000000+00:00","e":"write","ids":["w1"]}"#,
            r#"{"t":"2026-12-01T02:00:00.000000+00:00","e":"seen","input":"a"}"#,
            r#"{"t":"2026-12-01T03:10:00.000000+00:00","e":"seen","input":"b"}"#,
            r#"{"t":"2026-12-01T03:10:00.000000+00:00","e":"nudge","rules":false,"syntax":true}"#,
            r#"{"t":"2026-12-01T05:20:00.000000+00:00","e":"seen","input":"c"}"#,
            r#"{"t":"2026-12-01T05:20:00.000000+00:00","e":"nudge","rules":false,"syntax":true}"#,
            r#"{"t":"2026-12-01T09:30:00.000000+00:00","e":"seen","input":"d"}"#,
            r#"{"t":"2026-12-01T09:30:00.000000+00:00","e":"nudge","rules":true}"#,
        ]);
        let g = s.write_gap();
        assert_eq!(g.nudges_since_write, 0);
        assert_eq!(g.seen_since_write, 4);
        assert_eq!(g.seen_since_nudge, 4);
        assert_eq!(g.last_nudge_or_write_t, Some("2026-12-01T01:00:00.000000+00:00"));
        assert_eq!(g.last_syntax_t, Some("2026-12-01T09:30:00.000000+00:00"));
        assert_eq!(g.last_rules_t, Some("2026-12-01T09:30:00.000000+00:00"));

        // Combined gap+syntax (`gap:true`) DOES count and reset the write-gap clock.
        let s2 = parse_lines(&[
            r#"{"t":"2026-12-01T01:00:00.000000+00:00","e":"write","ids":["w1"]}"#,
            r#"{"t":"2026-12-01T02:00:00.000000+00:00","e":"nudge","rules":false}"#,
            r#"{"t":"2026-12-01T04:00:00.000000+00:00","e":"nudge","rules":false,"syntax":true,"gap":true}"#,
            r#"{"t":"2026-12-01T06:00:00.000000+00:00","e":"seen","input":"x"}"#,
            r#"{"t":"2026-12-01T06:00:00.000000+00:00","e":"nudge","rules":false,"syntax":true}"#,
        ]);
        let g2 = s2.write_gap();
        assert_eq!(g2.nudges_since_write, 2);
        assert_eq!(g2.seen_since_nudge, 1);
        assert_eq!(g2.last_nudge_or_write_t, Some("2026-12-01T04:00:00.000000+00:00"));
    }

    #[test]
    fn nudge_serialization_preserves_gap_semantics() {
        let cases = [
            (true, false, false, false),
            (false, false, true, false),
            (false, true, false, false),
            (true, false, true, true),
            (true, true, false, true),
        ];
        for (gap, rules, syntax, expect_gap_key) in cases {
            let raw = New::Nudge { gap, rules, syntax }.line();
            let v: Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(v.get("gap").is_some(), expect_gap_key, "{raw}");
            let ev = Event::parse(&raw).unwrap();
            assert_eq!((ev.gap, ev.rules, ev.syntax), (gap, rules, syntax), "{raw}");
        }
    }
}
