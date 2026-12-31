//! What an import can start from: existing `graph.jsonl` / `graph.draft.jsonl`, reports and logs,
//! git history, and past conversations. Read-only; output is for the agent.

use crate::base;
use crate::check;
use crate::graph::{self, parse, SCHEMA};
use indexmap::IndexMap;
use std::fs;
use std::path::{Path, PathBuf};

use std::time::Duration;

const SOURCE_DIRS: [&str; 8] = ["logs", "reports", "artifacts", "docs", "notes", "experiments", "results", "research"];
const SKIP: [&str; 9] = ["node_modules", "__pycache__", "venv", ".venv", "site-packages", ".git", ".graph", "data", "runs"];

fn git(root: &Path, args: &[&str]) -> String {
    let mut cmd = crate::workspace::git_command();
    cmd.arg("-C").arg(root).args(args);
    match base::output(&mut cmd, Duration::from_secs(30)) {
        Some((true, out)) => base::strip(&String::from_utf8_lossy(&out)).to_string(),
        _ => String::new(),
    }
}

fn day(path: &Path) -> String {
    base::local_date(fs::metadata(path).map_or(0.0, |m| base::mtime(&m)).floor() as i64)
}

pub fn walk(dir: &Path, depth: usize, keep: &dyn Fn(&str) -> bool, visit: &mut dyn FnMut(&Path, &[String])) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if fs::metadata(e.path()).is_ok_and(|m| m.is_dir()) {
            dirs.push((name, e.file_type().is_ok_and(|t| t.is_symlink())));
        } else {
            files.push(name);
        }
    }
    visit(dir, &files);
    if depth == 0 {
        return;
    }
    dirs.sort();
    for (name, link) in dirs {
        if keep(&name) && !link {
            walk(&dir.join(&name), depth - 1, keep, visit);
        }
    }
}

fn graphs(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(root, 3, &|d| !d.starts_with('.') && !SKIP.contains(&d), &mut |dir, files| {
        for name in ["graph.jsonl", "graph.draft.jsonl"] {
            if files.iter().any(|f| f == name) {
                found.push(dir.join(name));
            }
        }
    });
    found
}

fn describe_graph(p: &Path) -> (String, String) {
    let text = base::read_lossy(p).unwrap_or_default();
    let g = parse(&text, &p.to_string_lossy());
    let latest = g.latest_date();
    let what = if g.schema == SCHEMA {
        let mut kinds: IndexMap<&str, usize> = IndexMap::new();
        for r in g.records.values() {
            *kinds.entry(r.kind.as_str()).or_insert(0) += 1;
        }
        let mut parts = vec![format!("v3 · {}", kinds.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(" · "))];
        let v = check::check(&g, None).len();
        if v > 0 {
            parts.push(format!("위반 {v}건"));
        }
        let w = check::warnings(&g, None).len();
        if w > 0 {
            parts.push(format!("권고 {w}건"));
        }
        parts.join(" · ")
    } else if g.schema.is_empty() {
        "schema 없음".to_string()
    } else {
        format!("알 수 없는 schema ({})", g.schema)
    };
    let latest_text = if latest.is_empty() { "없음" } else { &latest };
    let fp = graph::file_fingerprint(&p.to_string_lossy()).map_or(String::new(), |h| format!(" · 지문 {h}"));
    (format!("{what} · 가장 늦은 날짜 {latest_text} · {}줄{fp}", base::split_jsonl_lines(&text).len()), latest)
}

fn shown(p: &Path, root: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).display().to_string()
}

fn transcripts_dir(root: &Path) -> PathBuf {
    let base = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()).map_or_else(|| base::home_dir().join(".claude"), PathBuf::from);
    let name: String = root.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    base.join("projects").join(name)
}

pub fn survey(start: &Path) -> Vec<String> {
    let start = base::realpath(start);
    let top = git(&start, &["rev-parse", "--show-toplevel"]);
    let root = if top.is_empty() { start.clone() } else { PathBuf::from(&top) };
    let mut out = vec![format!("프로젝트 {}", root.display())];

    let mut latest = String::new();
    let mut found = graphs(&start);
    for p in crate::graph::find_under(&start) {
        if !found.contains(&p) { found.push(p); }
    }
    if found.is_empty() {
        out.push("그래프: 없음 (graph.jsonl을 찾지 못함)".to_string());
    } else {
        out.push("그래프:".to_string());
        for p in &found {
            let (line, d) = describe_graph(p);
            if base::file_name(p) == "graph.jsonl" {
                latest = latest.max(d);
            }
            let ps = p.to_string_lossy();
            let tracked = !git(&root, &["ls-files", "--", &ps]).is_empty();
            let dirty = !git(&root, &["status", "--porcelain", "--", &ps]).is_empty();
            let state = match (tracked, dirty) {
                (false, _) => "git 밖",
                (true, true) => "git 추적 · 커밋 안 된 변경 있음",
                (true, false) => "git 추적 · 깨끗함",
            };
            out.push(format!("  {} — {line} · {state}", shown(p, &root)));
        }
    }

    if !top.is_empty() {
        let n = git(&root, &["rev-list", "--count", "HEAD"]);
        let last = git(&root, &["log", "-1", "--format=%ad", "--date=short"]);
        let since = if latest.is_empty() { String::new() } else { git(&root, &["rev-list", "--count", &format!("--since={latest}"), "HEAD"]) };
        let mut line = format!("git: 커밋 {}개 · 마지막 {last}", if n.is_empty() { "0" } else { &n });
        if !since.is_empty() {
            line.push_str(&format!(" · 그래프의 가장 늦은 날짜({latest}) 이후 {since}개"));
        }
        out.push(line);
    }

    let mut sources: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    let mut bases = vec![root.clone()];
    if start != root {
        bases.push(start.clone());
    }
    for base in &bases {
        for d in SOURCE_DIRS {
            for cand in [base.join(d), base.join("research").join(d)] {
                if !cand.is_dir() || sources.iter().any(|(s, _)| *s == cand) {
                    continue;
                }
                let mut files = Vec::new();
                walk(&cand, usize::MAX, &|d| !d.starts_with('.') && !SKIP.contains(&d), &mut |dir, names| {
                    for n in names {
                        let f = dir.join(n);
                        if [".md", ".txt", ".json", ".yaml"].contains(&base::suffix(n)) && f.is_file() {
                            files.push(f);
                        }
                    }
                });
                if !files.is_empty() {
                    sources.push((cand, files));
                }
            }
        }
    }
    if !sources.is_empty() {
        out.push("보고서·로그 후보 (폴더 · 문서 수 · 최근 것):".to_string());
        sources.sort_by_key(|s| s.0.to_string_lossy().into_owned());
        for (d, mut files) in sources {
            let stamp = |f: &PathBuf| fs::metadata(f).map_or(0.0, |m| base::mtime(&m));
            files.sort_by(|a, b| stamp(b).partial_cmp(&stamp(a)).unwrap_or(std::cmp::Ordering::Equal));
            let recent: Vec<String> = files.iter().take(3).map(|f| format!("{} ({})", shown(f, &d), day(f))).collect();
            out.push(format!("  {} · {} · {}", shown(&d, &root), files.len(), recent.join(", ")));
        }
    }

    let tdir = transcripts_dir(&root);
    let mut convs: Vec<PathBuf> = fs::read_dir(&tdir)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| base::file_name(p).ends_with(".jsonl")).collect())
        .unwrap_or_default();
    if convs.is_empty() {
        out.push("지난 대화: 없음".to_string());
    } else {
        let stamp = |f: &PathBuf| fs::metadata(f).map_or(0.0, |m| base::mtime(&m));
        convs.sort_by(|a, b| stamp(a).partial_cmp(&stamp(b)).unwrap_or(std::cmp::Ordering::Equal));
        let mb = convs.iter().map(|f| fs::metadata(f).map_or(0, |m| m.len())).sum::<u64>() as f64 / 1e6;
        out.push(format!("지난 대화: {} · {}개 · {}~{} · {mb:.0} MB (통째로 읽지 말고 사용자 메시지만 grep)",
                         tdir.display(), convs.len(), day(&convs[0]), day(convs.last().unwrap())));
    }
    out
}
