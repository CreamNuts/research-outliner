//! `rgraph setup`: for each agent on this machine, whether the plugin is installed in it and the
//! command that installs it. With `--apply` it installs the plugin in Antigravity only, in each of
//! its homes (its own, and each T3 Code profile's private one):
//!
//! ```text
//! ~/.gemini/config/plugins/research        ->  <plugin folder>     a link
//! <T3 profile>/config/plugins/research          a copy of the plugin folder
//! ```
//!
//! The plugin folder is the stable checkout Claude Code keeps of this marketplace
//! (`~/.claude/plugins/marketplaces/rgraph/plugin`) unless another is given, so updating the
//! marketplace updates Antigravity's own home too. A T3 profile gets a copy because T3 runs
//! Antigravity's shell commands in a sandbox that cannot follow a link into `~/.claude`. A copy
//! goes stale when the plugin updates: `rgraph setup` reports it, and `--apply` replaces a copy of
//! this plugin, or a link to it, unless the copy is the newer one. Anything else named `research`
//! is left alone. HOME, CODEX_HOME and GEMINI_HOME move every place read.

use crate::base::{self, Error, Result};
use crate::conv::Agent;
use serde_json::Value;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const REPO: &str = "https://github.com/CreamNuts/research-outliner.git";
const MARKETPLACE: &str = "rgraph";
const PLUGIN: &str = "research@rgraph";

fn env_dir(var: &str, default: &str) -> PathBuf {
    match std::env::var_os(var).filter(|v| !v.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => base::home_dir().join(default),
    }
}

fn json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn quote(p: &Path) -> String {
    let s = p.to_string_lossy();
    if base::needs_quotes(&s) { format!("'{}'", s.replace('\'', "'\\''")) } else { s.into_owned() }
}

/// The plugin folder of the marketplace checkout Claude Code keeps.
fn checkout() -> PathBuf {
    let plugins = base::home_dir().join(".claude").join("plugins");
    let known = json(&plugins.join("known_marketplaces.json"))
        .and_then(|v| v.get(MARKETPLACE)?.get("installLocation")?.as_str().map(PathBuf::from));
    known.unwrap_or_else(|| plugins.join("marketplaces").join(MARKETPLACE)).join("plugin")
}

fn claude() -> Option<String> {
    let home = base::home_dir().join(".claude");
    if base::which("claude").is_none() && !home.is_dir() {
        return None;
    }
    let installed = json(&home.join("plugins").join("installed_plugins.json")).is_some_and(|v| v["plugins"].get(PLUGIN).is_some());
    let added = json(&home.join("plugins").join("known_marketplaces.json")).is_some_and(|v| v.get(MARKETPLACE).is_some());
    Some(if installed {
        format!("Claude Code: 설치됨 ({PLUGIN})")
    } else {
        let add = if added { String::new() } else { format!("claude plugin marketplace add {REPO} && ") };
        format!("Claude Code: 설치 안 됨 — {add}claude plugin install {PLUGIN}")
    })
}

fn codex() -> Option<String> {
    let home = env_dir("CODEX_HOME", ".codex");
    if base::which("codex").is_none() && !home.is_dir() {
        return None;
    }
    let config = base::read_lossy(&home.join("config.toml")).unwrap_or_default();
    let has = |table: &str| config.lines().any(|l| base::strip(l) == table);
    Some(if has(&format!("[plugins.\"{PLUGIN}\"]")) {
        format!("Codex: 설치됨 ({PLUGIN}). 훅은 Codex의 /hooks에서 신뢰해야 돕니다 (업데이트마다 다시).")
    } else {
        let add = if has(&format!("[marketplaces.{MARKETPLACE}]")) { String::new() } else { format!("codex plugin marketplace add {REPO} && ") };
        format!("Codex: 설치 안 됨 — {add}codex plugin add {PLUGIN}, 그다음 Codex의 /hooks에서 이 플러그인의 훅을 신뢰")
    })
}

/// One Antigravity home: a name for it, its folder, and whether it is a T3 Code profile's.
struct Home {
    name: String,
    path: PathBuf,
    t3: bool,
}

/// Each Antigravity home on this machine: GEMINI_HOME (or ~/.gemini), and the private one T3 Code
/// gives each of its Antigravity profiles. Inside T3, GEMINI_HOME is one of those profiles.
fn antigravity_homes() -> Vec<Home> {
    let t3 = base::home_dir().join(".t3").join("userdata").join("providers").join("antigravity");
    let mut out = Vec::new();
    let own = env_dir("GEMINI_HOME", ".gemini");
    let present = base::which("agy").is_some() || own.join("bin").join("agy").is_file() || own.is_dir();
    if present && !base::realpath(&own).starts_with(base::realpath(&t3)) {
        out.push(Home { name: own.display().to_string(), path: own, t3: false });
    }
    let mut profiles: Vec<PathBuf> = fs::read_dir(&t3).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
    profiles.sort();
    for p in profiles {
        out.push(Home { name: format!("T3 프로필 {}", base::take(&base::file_name(&p), 8)), path: p, t3: true });
    }
    out
}

fn dest_of(home: &Path) -> PathBuf {
    home.join("config").join("plugins").join("research")
}

/// The version of this plugin in a folder, when the folder holds this plugin.
fn version_of(dir: &Path) -> Option<String> {
    let manifest = json(&dir.join(".antigravity-plugin").join("plugin.json"))?;
    (manifest["name"] == "research").then(|| manifest["version"].as_str().unwrap_or("").to_string())
}

fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|n| n.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

/// The files under a folder, by path relative to it, each with whether it is executable.
fn files(root: &Path, rel: &Path, out: &mut Vec<(PathBuf, bool)>) {
    let Ok(rd) = fs::read_dir(root.join(rel)) else { return };
    let mut names: Vec<_> = rd.flatten().map(|e| e.file_name()).collect();
    names.sort();
    for name in names {
        let r = rel.join(name);
        match fs::metadata(root.join(&r)) {
            Ok(m) if m.is_dir() => files(root, &r, out),
            Ok(m) => out.push((r, m.permissions().mode() & 0o111 != 0)),
            Err(_) => {}
        }
    }
}

/// Whether two folders hold the same files, byte for byte.
fn same_tree(a: &Path, b: &Path) -> bool {
    let (mut fa, mut fb) = (Vec::new(), Vec::new());
    files(a, Path::new(""), &mut fa);
    files(b, Path::new(""), &mut fb);
    fa == fb && fa.iter().all(|(rel, _)| fs::read(a.join(rel)).ok() == fs::read(b.join(rel)).ok())
}

/// What a home has where the plugin goes.
enum Found {
    Nothing,
    /// a plugins.json entry names the plugin folder
    Registered,
    /// a symlink to this plugin (legacy installs linked every home)
    Link,
    /// a copy of this plugin, at its version, and whether it matches the plugin folder
    Copy { version: String, same: bool },
    /// something else named `research`
    Other,
}

fn found(home: &Path, plugin: &Path) -> Found {
    let dest = dest_of(home);
    match fs::symlink_metadata(&dest) {
        Ok(m) if m.file_type().is_symlink() => {
            if version_of(&dest).is_some() { Found::Link } else { Found::Other }
        }
        Ok(_) => match version_of(&dest) {
            Some(version) => Found::Copy { same: same_tree(&dest, plugin), version },
            None => Found::Other,
        },
        Err(_) if registered(home, plugin) => Found::Registered,
        Err(_) => Found::Nothing,
    }
}

/// Whether an entry of the home's `plugins.json` names the plugin folder.
fn registered(home: &Path, plugin: &Path) -> bool {
    let target = base::realpath(plugin);
    let entries = json(&home.join("config").join("plugins.json")).and_then(|v| v.get("entries").cloned());
    entries.as_ref().and_then(Value::as_array).into_iter().flatten().any(|e| {
        let Some(p) = e["path"].as_str() else { return false };
        let p = match p.strip_prefix("~/") {
            Some(rest) => base::home_dir().join(rest),
            None => PathBuf::from(p),
        };
        let mut items = e["include_only"].as_array().into_iter().flatten().filter_map(Value::as_str);
        base::realpath(&p) == target || items.any(|n| base::realpath(&p.join(n)) == target)
    })
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if fs::metadata(&src)?.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Puts a fresh copy of the plugin where the plugin goes, in place of what is there.
fn put_copy(plugin: &Path, dest: &Path) -> Result<()> {
    let dir = dest.parent().unwrap();
    let fresh = dir.join(format!(".research.new-{}", std::process::id()));
    let old = dir.join(format!(".research.old-{}", std::process::id()));
    let os = |e: io::Error, p: &Path| Error::os(&e, p);
    fs::create_dir_all(dir).map_err(|e| os(e, dir))?;
    copy_tree(plugin, &fresh).map_err(|e| os(e, &fresh))?;
    let had = fs::symlink_metadata(dest).ok();
    if had.is_some() {
        fs::rename(dest, &old).map_err(|e| os(e, dest))?;
    }
    fs::rename(&fresh, dest).map_err(|e| os(e, &fresh))?;
    match had {
        Some(m) if m.is_dir() => fs::remove_dir_all(&old).map_err(|e| os(e, &old)),
        Some(_) => fs::remove_file(&old).map_err(|e| os(e, &old)),
        None => Ok(()),
    }
}

/// One home's line, after installing the plugin there when `apply`.
fn antigravity(h: &Home, plugin: &Path, source: &str, apply: bool) -> Result<String> {
    let dest = dest_of(&h.path);
    let name = format!("Antigravity ({})", h.name);
    let stale = match found(&h.path, plugin) {
        Found::Registered => return Ok(format!("{name}: 설치됨 (plugins.json)")),
        Found::Other => return Ok(format!("{name}: {}에 이 플러그인이 아닌 것이 있어 그대로 둡니다", dest.display())),
        Found::Link | Found::Copy { .. } if !h.t3 => return Ok(format!("{name}: 설치됨 ({})", dest.display())),
        Found::Copy { same: true, .. } => return Ok(format!("{name}: 설치됨 (복사본, {source})")),
        Found::Copy { version, .. } if newer(&version, source) => {
            return Ok(format!("{name}: 복사본({version})이 원본({source})보다 새 버전이라 그대로 둡니다"))
        }
        Found::Copy { version, .. } => Some(format!("복사본({version})이 원본({source})보다 오래됨")),
        Found::Link => Some("링크라서 T3의 샌드박스 안에서는 읽히지 않음".to_string()),
        Found::Nothing => None,
    };
    if apply {
        if h.t3 {
            put_copy(plugin, &dest)?;
            return Ok(format!("{name}: 복사함 — {} ({source})", dest.display()));
        }
        let dir = dest.parent().unwrap();
        fs::create_dir_all(dir).map_err(|e| Error::os(&e, dir))?;
        std::os::unix::fs::symlink(plugin, &dest).map_err(|e| Error::os(&e, &dest))?;
        return Ok(format!("{name}: 등록함 — {} -> {}", dest.display(), plugin.display()));
    }
    Ok(match (stale, h.t3) {
        (Some(why), _) => format!("{name}: {why} — rgraph setup --apply가 새로 복사합니다"),
        (None, true) => format!("{name}: 설치 안 됨 — rgraph setup --apply가 {}에 복사본을 둡니다", dest.display()),
        (None, false) => format!("{name}: 설치 안 됨 — ln -s {} {} (rgraph setup --apply가 이것을 합니다)", quote(plugin), quote(&dest)),
    })
}

pub fn setup(apply: bool, plugin: Option<&str>) -> Result<Vec<String>> {
    let plugin = plugin.map(PathBuf::from).unwrap_or_else(checkout);
    let plugin = base::realpath(&plugin);
    let mut lines: Vec<String> = [claude(), codex()].into_iter().flatten().collect();
    let homes = antigravity_homes();
    let source = version_of(&plugin);
    if apply && !homes.is_empty() && source.is_none() {
        return Err(Error::cli(format!("{}에 이 플러그인이 없습니다. 먼저 Claude Code에 설치하거나 플러그인 폴더를 지정하세요: rgraph setup --apply <plugin 폴더>", plugin.display())));
    }
    let source = source.unwrap_or_default();
    for h in &homes {
        lines.push(antigravity(h, &plugin, &source, apply)?);
    }
    if lines.is_empty() {
        lines.push("이 기계에서 Claude Code, Codex, Antigravity를 찾지 못했습니다.".to_string());
        return Ok(lines);
    }
    let start = |a: Agent| a.invocation("research-start");
    lines.push(format!("켜는 법: Claude Code {} · Codex {} · Antigravity {} (T3의 스킬 선택기가 넣는 $research-start도 됩니다)",
                       start(Agent::Claude), start(Agent::Codex), start(Agent::Antigravity)));
    if homes.iter().any(|h| h.t3) {
        lines.push("T3 프로필의 복사본은 플러그인을 업데이트한 뒤 rgraph setup --apply로 새로 고칩니다.".to_string());
    }
    Ok(lines)
}
