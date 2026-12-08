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
    Write { ids: &'a [String], hash: Option<&'a str> },
    /// the last prompt the hooks handled ("changed since" starts here); `input` is a hash of the
    /// user's input where the agent asks before every model call (Antigravity); `hash` is the
    /// graph file fingerprint observed at this prompt.
    Seen { input: Option<&'a str>, hash: Option<&'a str> },
    /// a write-gap reminder pulse (or periodic rules refresh when `rules == true`); separate from
    /// `seen` so it never advances `since()` or masks external changes.
    Nudge { rules: bool },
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
            New::Write { ids, hash } => {
                m.insert("ids".into(), json!(ids));
                if let Some(h) = hash {
                    m.insert("hash".into(), json!(h));
                }
            }
            New::Seen { input, hash } => {
                m.insert("input".into(), json!(input));
                if let Some(h) = hash {
                    m.insert("hash".into(), json!(h));
                }
            }
            New::Nudge { rules } => {
                m.insert("rules".into(), json!(rules));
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
    pub question: Option<String>,
    pub native: Option<Native>,
    pub input: Option<String>,
    pub hash: Option<String>,
    pub rules: bool,
}

impl Event {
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
        Some(Event { t: text("t").unwrap_or_default(), e: e.to_string(), ids, question: text("question"), native, input: text("input"), hash: text("hash"), rules })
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
    let dir = file.parent().unwrap();
    if dir.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|e| Error::os(&e, dir))?;
    let ignore = state_dir(graph).join(".gitignore");
    if !ignore.exists() {
        fs::write(&ignore, "*\n").map_err(|e| Error::os(&e, &ignore))?;
    }
    Ok(())
}

pub fn append(graph: &str, key: &Key, ev: New) -> Result<()> {
    let p = log_path(graph, key);
    make_dir(graph, &p)?;
    let mut fh = OpenOptions::new().create(true).append(true).open(&p).map_err(|e| Error::os(&e, &p))?;
    fh.write_all(format!("{}\n", ev.line()).as_bytes()).map_err(|e| Error::os(&e, &p))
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

pub fn find(caller: &Caller) -> Option<Found> {
    let by_thread = caller.thread.as_deref().and_then(thread_pointer).and_then(|p| read_pointer(&p, None));
    by_thread
        .or_else(|| caller.native.as_ref().and_then(|n| read_pointer(&native_pointer(n), Some(&n.id))))
        .or_else(|| beside_graphs(caller))
}

fn beside_graphs(caller: &Caller) -> Option<Found> {
    let keys = caller.keys();
    if keys.is_empty() {
        return None;
    }
    let graphs: IndexSet<String> =
        caller.roots.iter().flat_map(|r| graph::find_under(r)).map(|p| base::realpath(&p).to_string_lossy().into_owned()).collect();
    graphs.into_iter().find_map(|graph| {
        let acted = caller.native.as_ref().and_then(|n| fs::read_to_string(alias(&graph, n)).ok()).and_then(|k| Key::parse(base::strip(&k)));
        let key = keys.iter().cloned().chain(acted).find(|k| log_path(&graph, k).is_file())?;
        Some(Found { graph, key })
    })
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

    pub fn since(&self) -> Option<&str> {
        self.events.iter().rev().find(|e| e.e == "seen" || e.e == "on").map(|e| e.t.as_str())
    }

    pub fn has_acted(&self, n: &Native) -> bool {
        self.key.legacy().as_ref() == Some(n)
            || self.events.iter().any(|e| (e.e == "on" || e.e == "joined") && e.native.as_ref() == Some(n))
    }

    pub fn seen_input(&self) -> Option<&str> {
        self.events.iter().rev().find(|e| e.e == "seen").and_then(|e| e.input.as_deref())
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
        let base_idx = self.events.iter().rposition(|e| e.e == "write" || e.e == "on");
        let tail = match base_idx {
            Some(i) => &self.events[i + 1..],
            None => &self.events[..],
        };
        let last_write_or_on_t = base_idx.map(|i| self.events[i].t.as_str());
        let seen_since_write = tail.iter().filter(|e| e.e == "seen").count();
        let nudges_since_write = tail.iter().filter(|e| e.e == "nudge").count();
        let last_nudge_rel = tail.iter().rposition(|e| e.e == "nudge");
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
        WriteGap {
            seen_since_write,
            last_write_or_on_t,
            nudges_since_write,
            seen_since_nudge,
            last_nudge_or_write_t,
            last_rules_t,
        }
    }

    /// Ids this conversation read or wrote, most recent first, each once.
    pub fn ids(&self, kind: &str) -> Vec<String> {
        let mut out: IndexSet<String> = IndexSet::new();
        for e in self.events.iter().rev().filter(|e| e.e == kind) {
            out.extend(e.ids.iter().cloned());
        }
        out.into_iter().collect()
    }
}

pub fn load_session(graph: &str, key: &Key) -> Session {
    Session { key: key.clone(), events: read_log(&log_path(graph, key)) }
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
}

/// Records a graph write to the caller's session log even when research mode is off (if the
/// caller has a session/thread key), so active conversations watching the same graph see external
/// CLI/splice edits in their `prompt` hook while the writer's own hooks stay silent.
pub fn log_write_any(graph: &str, caller: &Caller, act: Option<&Active>, ids: &[String], hash: Option<&str>) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    if let Some(a) = act {
        return append(&a.graph, &a.session.key, New::Write { ids, hash });
    }
    if let Some(key) = caller.keys().into_iter().next() {
        return append(graph, &key, New::Write { ids, hash });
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
    let newcomer = !s.has_acted(native);
    append(&found.graph, &found.key, New::Joined { native })?;
    point(&Caller { native: Some(native.clone()), ..Caller::default() }, &found);
    Ok(Some(Active { session: load_session(&found.graph, &found.key), graph: found.graph, newcomer }))
}
