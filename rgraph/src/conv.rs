//! Who is acting: the agent, its own (native) session, and the conversation that session belongs to.
//!
//! A conversation is its T3 Code thread when the agent runs under T3 (`T3CODE_THREAD_ID`), so a
//! thread that changes agent stays one conversation; outside T3 it is the agent's native session.
//! Its key is written `t3:<thread id>` or `<agent>:<native id>`. A key from before agents were
//! told apart is a bare Claude session id, and is read as that session's conversation.

use crate::base;
use regex::Regex;
use std::path::PathBuf;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Agent {
    Claude,
    Codex,
    Antigravity,
}

/// What the plugin knows of one agent.
struct Row {
    agent: Agent,
    /// its name in logs and keys
    name: &'static str,
    /// the variables that carry its native session id into shell commands
    vars: &'static [&'static str],
    /// what the user types before a skill's name to invoke it
    invoke: &'static str,
}

/// Agents are checked in this order: an agent started from a Claude Code session inherits
/// Claude's variable, so it is read last.
const AGENTS: [Row; 3] = [
    Row { agent: Agent::Antigravity, name: "antigravity", vars: &["ANTIGRAVITY_CONVERSATION_ID"], invoke: "/" },
    Row { agent: Agent::Codex, name: "codex", vars: &["CODEX_SESSION_ID", "CODEX_THREAD_ID"], invoke: "$research:" },
    Row { agent: Agent::Claude, name: "claude", vars: &["CLAUDE_CODE_SESSION_ID"], invoke: "/research:" },
];

impl Agent {
    fn row(self) -> &'static Row {
        AGENTS.iter().find(|r| r.agent == self).unwrap()
    }

    pub fn name(self) -> &'static str {
        self.row().name
    }

    pub fn parse(name: &str) -> Option<Agent> {
        AGENTS.iter().find(|r| r.name == name).map(|r| r.agent)
    }

    /// How the user invokes one of the plugin's skills here: `/research:research-start` in Claude Code,
    /// `$research:research-start` in Codex, `/research-start` in Antigravity.
    pub fn invocation(self, skill: &str) -> String {
        format!("{}{skill}", self.row().invoke)
    }
}

/// How the user invokes a skill in the agent this command runs in; every agent's way outside one.
pub fn invocation(skill: &str) -> String {
    match Caller::from_env().native {
        Some(n) => n.agent.invocation(skill),
        None => format!("{} (Codex: {}, Antigravity: {})", Agent::Claude.invocation(skill), Agent::Codex.invocation(skill),
                        Agent::Antigravity.invocation(skill)),
    }
}

static NATIVE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,128}$").unwrap());
static THREAD_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_.:-]{1,128}$").unwrap());

/// A session id that is safe to use as a file name.
pub fn valid_native(id: &str) -> bool {
    NATIVE_ID.is_match(id)
}

/// One agent's own session.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Native {
    pub agent: Agent,
    pub id: String,
}

impl Native {
    pub fn new(agent: Agent, id: &str) -> Option<Native> {
        valid_native(id).then(|| Native { agent, id: id.to_string() })
    }
}

/// A conversation, by its key.
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub struct Key(String);

impl Key {
    pub fn thread(id: &str) -> Option<Key> {
        if THREAD_ID.is_match(id) && Key(format!("t3:{id}")).file_name().len() <= 220 {
            return Some(Key(format!("t3:{id}")));
        }
        (id.starts_with("thread:") && id.len() <= 4096 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-%".contains(&b)))
            .then(|| Key(format!("t3:digest-{}", base::sha1_hex(id.as_bytes()))))
    }

    pub fn native(n: &Native) -> Key {
        Key(format!("{}:{}", n.agent.name(), n.id))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A key from before agents were told apart: a bare Claude session id.
    pub fn legacy(&self) -> Option<Native> {
        (!self.0.contains(':')).then(|| Native::new(Agent::Claude, &self.0)).flatten()
    }

    /// What records this conversation makes carry as `in:`: the first 8 hex digits of the key's
    /// SHA-1, the same for every agent. A legacy key keeps the session id's first 8 characters,
    /// which its records already carry.
    pub fn short(&self) -> String {
        match self.legacy() {
            Some(n) => base::take(&n.id, 8).to_string(),
            None => base::sha1_hex(self.0.as_bytes())[..8].to_string(),
        }
    }

    /// The key as a file name, one to one: letters, digits and `-` as they are, any other byte as
    /// `_` and two hex digits.
    pub fn file_name(&self) -> String {
        let mut out = String::new();
        for b in self.0.bytes() {
            if b.is_ascii_alphanumeric() || b == b'-' {
                out.push(b as char);
            } else {
                out.push_str(&format!("_{b:02X}"));
            }
        }
        out
    }

    pub fn from_file_name(name: &str) -> Option<Key> {
        let b = name.as_bytes();
        let mut out = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'_' {
                let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            } else if b[i].is_ascii_alphanumeric() || b[i] == b'-' {
                out.push(b[i]);
                i += 1;
            } else {
                return None;
            }
        }
        Key::parse(&String::from_utf8(out).ok()?)
    }

    /// A key as written: `t3:<thread id>`, `<agent>:<native id>`, or a legacy session id.
    pub fn parse(text: &str) -> Option<Key> {
        let key = Key(text.to_string());
        let valid = match text.split_once(':') {
            Some(("t3", id)) => return Key::thread(id),
            Some((agent, id)) => Agent::parse(agent).is_some() && valid_native(id),
            None => key.legacy().is_some(),
        };
        valid.then_some(key)
    }
}

/// What a caller knows of itself: the T3 thread it runs in, its own session, and the folders it
/// works in (where its conversation is looked for when no pointer names it).
#[derive(Clone, Debug, Default)]
pub struct Caller {
    pub thread: Option<String>,
    pub native: Option<Native>,
    pub roots: Vec<PathBuf>,
}

impl Caller {
    /// A command's caller, from the variables the agent sets for its shell commands.
    pub fn from_env() -> Caller {
        let native = AGENTS.iter().find_map(|r| {
            r.vars.iter().find_map(|v| std::env::var(v).ok()).and_then(|id| Native::new(r.agent, &id))
        });
        Caller { thread: thread_from_env(), native, roots: vec![base::cwd()] }
    }

    /// The keys this caller's conversation may have: its thread's, then its own session's. The
    /// first is the conversation it starts when it switches research mode on.
    pub fn keys(&self) -> Vec<Key> {
        self.thread.as_deref().and_then(Key::thread).into_iter().chain(self.native.as_ref().map(Key::native)).collect()
    }
}

/// The T3 thread this process runs in, when it runs under T3 Code.
pub fn thread_from_env() -> Option<String> {
    std::env::var("T3CODE_THREAD_ID").ok().filter(|t| Key::thread(t).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_one_to_one() {
        for text in ["t3:a.b_c", "claude:0f-1", "codex:x_5F"] {
            let k = Key(text.to_string());
            let name = k.file_name();
            assert!(name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'), "{name}");
            assert_eq!(Key::from_file_name(&name), Some(k));
        }
        assert_ne!(Key("codex:x_5F".into()).file_name(), Key("codex:x_".into()).file_name());
        assert_eq!(Key::from_file_name("aaaa-1"), Some(Key("aaaa-1".into()))); // a legacy log
        assert_eq!(Key::from_file_name("x_zz"), None);
    }

    #[test]
    fn short_ids() {
        let n = Native::new(Agent::Claude, "abcdef12-3456").unwrap();
        assert_eq!(Key::native(&n).short(), base::sha1_hex(b"claude:abcdef12-3456")[..8]);
        assert_eq!(Key("abcdef12-3456".into()).short(), "abcdef12");
    }
}
