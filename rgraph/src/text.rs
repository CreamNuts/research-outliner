//! What the agent reads: outline, scope, show and the mode context.
//!
//! Each renderer keeps to a byte budget and says what it left out, with the command that
//! shows it. Record text is quoted as written; the framing is Korean.

use crate::base::{self, Error, Result};
use crate::check;
use crate::graph::{self, Dated, Graph, Outcome, Record, KINDS, SHOWS_DIRECTIONS};
use indexmap::{IndexMap, IndexSet};
use std::collections::{HashMap, HashSet};

pub const OUTLINE_BUDGET: usize = 4096;
/// Default `rgraph scope` cap — safely below Antigravity's ~9.8 KB shell stdout truncation limit.
pub const SCOPE_BUDGET: usize = 8800;
pub const SIDE_MAP_BUDGET: usize = 1200;
/// Combined stdout cap for `rgraph on` and `rgraph brief` (inclusive of trailing newline).
pub const ON_BUDGET: usize = 9000;
/// Bytes of context a hook injects (fits both Claude Code's 10,000-char inline cap and Codex's
/// 2,500-token / 10,000-byte cap).
pub const HOOK_BUDGET: usize = 9000;

const RULES: &str = include_str!("../rules.md");
const RULES_COMPACT: &str = include_str!("../rules_compact.md");

pub fn size(text: &str) -> usize {
    text.len()
}

pub fn clamp_utf8(s: &str, max_bytes: usize) -> &str {
    let bytes = s.as_bytes();
    let end = max_bytes.min(bytes.len());
    match std::str::from_utf8(&bytes[..end]) {
        Ok(valid) => valid,
        Err(e) => &s[..e.valid_up_to()],
    }
}

/// Joins non-empty parts with `"\n\n"`, guaranteeing the returned string never exceeds `max_bytes`.
pub fn join_within_budget(parts: &[String], max_bytes: usize) -> String {
    let mut out = String::new();
    for p in parts.iter().filter(|p| !p.is_empty()) {
        let sep = if out.is_empty() { 0 } else { 2 };
        if out.len() + sep + p.len() <= max_bytes {
            if sep > 0 {
                out.push_str("\n\n");
            }
            out.push_str(p);
        } else {
            let rem = max_bytes.saturating_sub(out.len() + sep);
            if rem >= 32 {
                if sep > 0 {
                    out.push_str("\n\n");
                }
                let clipped = clamp_utf8(p, rem.saturating_sub(3));
                out.push_str(clipped.trim_end());
                if out.len() + 3 <= max_bytes {
                    out.push('…');
                }
            }
            break;
        }
    }
    out
}

/// Halts decision-oriented summaries when the graph has corrupt lines, duplicate IDs, or Question
/// cycles so agents never reason over structurally broken data.
pub fn integrity_guard(g: &Graph) -> Option<String> {
    let cycles = check::question_cycles(g);
    if g.bad_lines.is_empty() && g.duplicates.is_empty() && cycles.is_empty() {
        return None;
    }
    let mut bits = Vec::new();
    if !g.bad_lines.is_empty() {
        bits.push(format!("손상된 줄 {}건", g.bad_lines.len()));
    }
    if !g.duplicates.is_empty() {
        bits.push(format!("중복 id {}건", g.duplicates.len()));
    }
    if !cycles.is_empty() {
        bits.push(format!("질문 순환 {}건", cycles.len()));
    }
    Some(format!(
        "⚠ 그래프 구조 오류({})로 현황 출력을 중단합니다 — 먼저 `rgraph check`로 확인하고 복구하세요.",
        bits.join(" · ")
    ))
}

pub fn cut(text: &str, limit: usize) -> String {
    let t = base::collapse(text);
    let t = base::strip(&t);
    if base::len(t) <= limit {
        t.to_string()
    } else {
        format!("{}…", base::rstrip(base::take(t, limit - 1)))
    }
}

pub fn first_sentence(text: &str, limit: usize) -> String {
    let t = base::collapse(text);
    let t = base::strip(&t);
    let mut prev = None;
    for (i, c) in t.char_indices() {
        if base::is_space(c) && matches!(prev, Some('.' | '?' | '!' | '。')) {
            return cut(&t[..i], limit);
        }
        prev = Some(c);
    }
    cut(t, limit)
}

pub fn label(r: &Record) -> String {
    match r.title.as_deref().map(base::collapse) {
        Some(t) if !base::strip(&t).is_empty() => format!("{} (`{}`)", base::strip(&t), r.id),
        _ => format!("`{}`", r.id),
    }
}

fn counts(g: &Graph, qid: &str) -> String {
    let rs = g.under(qid);
    let n = |kind: &str, status: Option<&str>| {
        rs.iter()
            .filter(|r| r.kind == kind && status.map_or(r.live(), |s| r.status == s) && !g.replaced_by.contains_key(&r.id))
            .count()
    };
    let parts = [("주장", n("Claim", None)), ("진행", n("Work", Some("running"))), ("계획", n("Work", Some("planned"))),
                 ("결정 대기", n("Decision", Some("pending")))];
    parts.iter().filter(|(_, v)| *v > 0).map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(" · ")
}

fn stance(g: &Graph, q: &Record, text_limit: usize) -> String {
    match q.position() {
        Some(p) => {
            let stale = if g.effective_stale_date(q).is_some() { " [낡음]" } else { "" };
            format!("{} 입장{stale}: {}", p.effective_at(), first_sentence(&p.text, 120))
        }
        None => format!("입장 없음 — {}", cut(&q.text, text_limit)),
    }
}

// --- outline ------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MapView {
    Questions,
    Stances,
}

pub fn outline(g: &Graph, budget: usize, view: MapView) -> String {
    if view == MapView::Stances {
        return render_map(g, budget, view, 0).0;
    }
    for ask_chars in [100, 50] {
        let (map, open_missing) = render_map(g, budget, view, ask_chars);
        if open_missing == 0 {
            return map;
        }
    }
    render_map(g, budget, view, 0).0
}

fn render_map(g: &Graph, budget: usize, view: MapView, ask_chars: usize) -> (String, usize) {
    let total: Vec<String> = KINDS
        .iter()
        .map(|k| format!("{} {}", k.name, g.records.values().filter(|r| r.kind == k.name).count()))
        .collect();
    let legend = match view {
        MapView::Questions => "질문 지도 (제목/id [상태] 질문; 다른 가지의 결론은 싣지 않음):",
        MapView::Stances => "질문 지도 (제목/id [상태] 현재 입장 · 이 질문 아래의 살아 있는 주장, 진행·계획 작업, 결정 대기):",
    };
    let head = [format!("그래프 {} — {}", g.path, total.join(" · ")), legend.to_string()];

    let mut depth: HashMap<&str, usize> = HashMap::new();
    let mut order: Vec<&Record> = Vec::new();
    let mut level = g.roots();
    let mut d = 0;
    while !level.is_empty() {
        level.sort_by_key(|q| (!q.live(), q.line));
        let mut next = Vec::new();
        for q in level {
            if depth.contains_key(q.id.as_str()) {
                continue;
            }
            depth.insert(&q.id, d);
            order.push(q);
            next.extend(g.children(&q.id));
        }
        level = next;
        d += 1;
    }

    let line = |q: &Record| {
        if view == MapView::Questions {
            let untitled = q.title.as_deref().map(base::strip).is_none_or(str::is_empty);
            let chars = if untitled { ask_chars.max(30) } else { ask_chars };
            let ask = if q.live() && chars > 0 { format!(" {}", cut(&q.text, chars)) } else { String::new() };
            return format!("{}- {} [{}]{ask}", "  ".repeat(depth[q.id.as_str()]), label(q), q.status);
        }
        let c = counts(g, &q.id);
        let status = if q.status.is_empty() { "?" } else { &q.status };
        let body = if q.live() {
            stance(g, q, 90)
        } else {
            match q.position() {
                Some(p) => format!("{} 입장: {}", p.effective_at(), first_sentence(&p.text, 70)),
                None if q.title.as_deref().map(base::strip).is_some_and(|t| !t.is_empty()) => String::new(),
                None => format!("— {}", cut(&q.text, 40)),
            }
        };
        let sep = if body.is_empty() { "" } else { " " };
        format!("{}- {} [{status}]{sep}{body}{}", "  ".repeat(depth[q.id.as_str()]), label(q),
                if c.is_empty() { String::new() } else { format!(" · {c}") })
    };

    let list_cmd = match view {
        MapView::Questions => "rgraph find --kind question --under",
        MapView::Stances => "rgraph scope",
    };
    let render = |included: &HashSet<&str>| -> String {
        let mut out: Vec<String> = head.to_vec();
        fn walk<'a>(g: &'a Graph, q: &'a Record, included: &HashSet<&str>, depth: &HashMap<&str, usize>,
                    line: &dyn Fn(&Record) -> String, list_cmd: &str, out: &mut Vec<String>) {
            out.push(line(q));
            let kids: Vec<&Record> = g.children(&q.id).into_iter().filter(|c| depth.contains_key(c.id.as_str())).collect();
            for c in &kids {
                if included.contains(c.id.as_str()) {
                    walk(g, c, included, depth, line, list_cmd, out);
                }
            }
            let mut dropped = 0usize;
            let mut dropped_open = 0usize;
            for c in kids.iter().filter(|c| !included.contains(c.id.as_str())) {
                dropped += 1;
                if c.status == "open" {
                    dropped_open += 1;
                }
                for d in g.descendants(&c.id) {
                    dropped += 1;
                    if g.get(&d).is_some_and(|r| r.status == "open") {
                        dropped_open += 1;
                    }
                }
            }
            if dropped > 0 {
                let open_hint = if dropped_open > 0 && dropped_open < dropped {
                    format!(" (open {dropped_open}개)")
                } else {
                    String::new()
                };
                out.push(format!("{}… 하위 질문 {dropped}개 생략 — {list_cmd} {}{open_hint}",
                                 "  ".repeat(depth[q.id.as_str()] + 1), q.id));
            }
        }
        let roots = g.roots();
        for r in &roots {
            if included.contains(r.id.as_str()) {
                walk(g, r, included, &depth, &line, list_cmd, &mut out);
            }
        }
        let missing = roots.iter().filter(|r| !included.contains(r.id.as_str())).count();
        if missing > 0 {
            out.push(format!("… 최상위 질문 {missing}개 생략 — rgraph show <id>"));
        }
        let total_qs = g.records.values().filter(|r| r.kind == "Question").count();
        let unrooted = total_qs.saturating_sub(order.len());
        if unrooted > 0 {
            out.push(format!("⚠ 순환/고립 질문 {unrooted}개 — rgraph check"));
        }
        out.join("\n")
    };

    let mut included: HashSet<&str> = HashSet::new();
    // Pass 1: open questions in shallow-before-deep BFS order, pulling in any missing ancestors atomically
    // so an active deep open branch (even under a parked parent) is never crowded out by inactive leaves.
    // Once a depth overflows the budget, do not sneak deeper leaves into leftover bytes ahead of skipped siblings.
    let mut overflow_depth: Option<usize> = None;
    for q in order.iter().filter(|q| q.status == "open") {
        let qd = depth[q.id.as_str()];
        if overflow_depth.is_some_and(|cap| qd > cap) {
            break;
        }
        if included.contains(q.id.as_str()) {
            continue;
        }
        let chain: Vec<&str> = g
            .ancestors(&q.id)
            .into_iter()
            .map(|a| a.id.as_str())
            .filter(|id| depth.contains_key(id) && !included.contains(id))
            .collect();
        if chain.is_empty() {
            continue;
        }
        for id in &chain {
            included.insert(id);
        }
        if size(&render(&included)) > budget {
            for id in &chain {
                included.remove(id);
            }
            overflow_depth.get_or_insert(qd);
        }
    }
    // Pass 2: inactive questions (settled/parked/dropped) in BFS order with remaining budget.
    let mut overflow_inactive: Option<usize> = None;
    for q in order.iter().filter(|q| q.status != "open") {
        let qd = depth[q.id.as_str()];
        if overflow_inactive.is_some_and(|cap| qd > cap) {
            break;
        }
        if included.contains(q.id.as_str()) {
            continue;
        }
        let parent = q.under.as_deref().and_then(|u| g.resolve(u));
        if qd > 0 && !parent.is_some_and(|p| included.contains(p)) {
            continue;
        }
        included.insert(&q.id);
        if size(&render(&included)) > budget {
            included.remove(q.id.as_str());
            overflow_inactive.get_or_insert(qd);
        }
    }
    let open_missing = order.iter().filter(|q| q.status == "open" && !included.contains(q.id.as_str())).count();
    (render(&included), open_missing)
}

// --- scope ----------------------------------------------------------------------------

struct Section {
    title: &'static str,
    items: Vec<String>,
    priority: u8,
    keep: usize,
    dropped: usize,
    note: String,
    item_branches: Vec<Option<String>>,
    dropped_branches: IndexSet<String>,
    multi_branch_note: Option<String>,
}

impl Section {
    fn new(title: &'static str, items: Vec<String>, priority: u8, keep: usize, note: &str) -> Section {
        Section {
            title,
            items,
            priority,
            keep,
            dropped: 0,
            note: note.to_string(),
            item_branches: Vec::new(),
            dropped_branches: IndexSet::new(),
            multi_branch_note: None,
        }
    }

    fn with_branch_tracking(
        mut self,
        item_branches: Vec<Option<String>>,
        pre_dropped_branches: Vec<String>,
        multi_fallback: &str,
    ) -> Section {
        self.item_branches = item_branches;
        for b in pre_dropped_branches {
            self.dropped_branches.insert(b);
        }
        self.multi_branch_note = Some(multi_fallback.to_string());
        self.sync_branch_note();
        self
    }

    fn sync_branch_note(&mut self) {
        let Some(ref fallback) = self.multi_branch_note else { return };
        if self.dropped_branches.len() == 1 {
            let only = self.dropped_branches.iter().next().unwrap();
            self.note = format!("rgraph scope {only}");
        } else if self.dropped_branches.len() > 1 {
            self.note = fallback.clone();
        }
    }

    fn pop_one(&mut self) {
        self.items.pop();
        self.dropped += 1;
        if let Some(Some(b)) = self.item_branches.pop() {
            self.dropped_branches.insert(b);
            self.sync_branch_note();
        }
    }

    fn render(&self) -> String {
        if self.items.is_empty() {
            return String::new();
        }
        let mut lines = vec![format!("### {}", self.title)];
        lines.extend(self.items.iter().cloned());
        if self.dropped > 0 {
            lines.push(format!("… {}개 더 — {}", self.dropped, self.note));
        }
        lines.join("\n")
    }
}

fn fit(head: &str, sections: &mut [Section], budget: Option<usize>, fallback_cmd: &str) -> String {
    let render = |sections: &[Section]| {
        let mut parts = vec![head.to_string()];
        parts.extend(sections.iter().map(Section::render));
        // Group zero-item omitted sections by their follow-up command into one compact footer line
        // so tight budgets never print orphan `### Heading` blocks with 0 bullets.
        let mut groups: indexmap::IndexMap<&str, Vec<String>> = indexmap::IndexMap::new();
        for s in sections.iter().filter(|s| s.items.is_empty() && s.dropped > 0) {
            groups.entry(s.note.as_str()).or_default().push(format!("{} {}개", s.title, s.dropped));
        }
        if !groups.is_empty() {
            let chunks: Vec<String> = groups
                .into_iter()
                .map(|(cmd, names)| format!("{} — {cmd}", names.join(" · ")))
                .collect();
            parts.push(format!("생략됨: {}", chunks.join(" | ")));
        }
        parts.retain(|p| !p.is_empty());
        parts.join("\n\n")
    };
    let mut text = render(sections);
    let Some(budget) = budget else { return text };
    // Pass 1: trim items above each section's protected `keep` floor, lowest priority first.
    while size(&text) > budget {
        let Some(s) = sections.iter_mut().filter(|s| s.items.len() > s.keep).min_by_key(|s| s.priority) else { break };
        s.pop_one();
        text = render(sections);
    }
    // Pass 1.5: before draining any protected section to zero, fairly trim sections with `keep > 1`
    // down to 1 item (lowest priority first) so core sections keep at least one live row each.
    while size(&text) > budget {
        let Some(s) = sections.iter_mut().filter(|s| s.items.len() > 1).min_by_key(|s| s.priority) else { break };
        s.pop_one();
        text = render(sections);
    }
    // Pass 2: if 1-item floors still exceed a tight budget, drain lowest-priority sections down to
    // 0 (folding them into the compact `생략됨:` footer) before ever byte-cutting mid-row.
    while size(&text) > budget {
        let Some(s) = sections.iter_mut().filter(|s| !s.items.is_empty()).min_by_key(|s| s.priority) else { break };
        s.pop_one();
        text = render(sections);
    }
    // Pass 3: if even the compact `생략됨:` footer overflows, drop lowest-priority entries cleanly.
    while size(&text) > budget {
        let Some(s) = sections.iter_mut().filter(|s| s.items.is_empty() && s.dropped > 0).min_by_key(|s| s.priority) else { break };
        s.dropped = 0;
        text = render(sections);
    }
    // Pass 4: last-resort UTF-8-safe byte clamp (only if `head` itself exceeds `budget`).
    if size(&text) > budget {
        let suffix = format!("\n… 예산을 넘어 여기서 자름 — {fallback_cmd}");
        if size(&suffix) <= budget {
            let kept = clamp_utf8(&text, budget - size(&suffix));
            text = format!("{kept}{suffix}");
        } else {
            text = clamp_utf8(&text, budget).to_string();
        }
    }
    text
}

fn support(g: &Graph, claim: &str) -> String {
    let (sup, wk) = g.supports_weakens(claim);
    let parts: Vec<String> = [(sup, "지지"), (wk, "약화")].iter().filter(|(c, _)| *c > 0).map(|(c, w)| format!("{w} {c}")).collect();
    parts.join(" · ")
}

fn dated_status(r: &Record) -> String {
    if r.at.is_empty() { r.status.clone() } else { format!("{}, {}", r.status, r.at) }
}

fn in_open_branch(g: &Graph, r: &Record) -> bool {
    let Some(home) = r.under.as_deref() else { return r.kind == "Question" && r.status == "open" };
    let path = g.ancestors(home);
    !path.is_empty() && path.iter().all(|q| q.status == "open")
}

/// Ranks `open` questions in open branches by real direct activity:
/// `(has_direct_records, max_direct_child_date, has_fresh_running, is_non_root_with_activity, direct_work_count, line)`.
/// `max_direct_child_date` outranks `running` so an abandoned stale `running` work from months ago
/// never hijacks the active frontier ahead of yesterday's real activity.
pub fn frontier_questions(g: &Graph) -> Vec<&Record> {
    let mut scored: Vec<((bool, String, bool, bool, usize, usize), &Record)> = Vec::new();
    for r in g.records.values() {
        if r.kind != "Question" || r.status != "open" || !in_open_branch(g, r) {
            continue;
        }
        let direct: Vec<&Record> = g.under(&r.id).into_iter().filter(|c| c.kind != "Question").collect();
        let max_date = direct.iter().map(|c| c.latest_date()).max().unwrap_or("").to_string();
        let has_direct = !max_date.is_empty();
        let has_fresh_running = direct.iter().any(|c| {
            c.kind == "Work"
                && c.status == "running"
                && (!max_date.is_empty() && c.latest_date() == max_date.as_str()
                    || base::minutes_since(Some(c.latest_date())) <= 14.0 * 24.0 * 60.0)
        });
        let work_count = direct.iter().filter(|c| c.kind == "Work").count();
        let non_root_active = r.under.is_some() && has_direct;
        scored.push(((has_direct, max_date, has_fresh_running, non_root_active, work_count, r.line), r));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().map(|(_, r)| r).collect()
}

/// Returns up to `limit` deduplicated `ref` entries alongside each entry's owning branch,
/// plus the exact count of omitted distinct refs and the unique branch IDs owning omitted refs.
fn collect_refs(g: &Graph, works: &[&Record], limit: Option<usize>) -> (Vec<String>, Vec<Option<String>>, usize, Vec<String>) {
    let mut ordered: Vec<&Record> = works.iter().copied().filter(|w| !w.refs.is_empty()).collect();
    ordered.sort_by(|a, b| {
        (a.status != "running", std::cmp::Reverse(a.latest_date()), std::cmp::Reverse(a.latest_ts()), std::cmp::Reverse(a.line))
            .cmp(&(b.status != "running", std::cmp::Reverse(b.latest_date()), std::cmp::Reverse(b.latest_ts()), std::cmp::Reverse(b.line)))
    });
    let mut seen: IndexSet<&str> = IndexSet::new();
    let mut out = Vec::new();
    let mut out_branches = Vec::new();
    let mut omitted = 0usize;
    let mut omitted_branches: IndexSet<String> = IndexSet::new();
    for w in ordered {
        let h = g.home(&w.id).map(str::to_string);
        for p in &w.refs {
            let trimmed = base::strip(p);
            if !trimmed.is_empty() && seen.insert(trimmed) {
                if limit.is_none_or(|cap| out.len() < cap) {
                    out.push(format!("- `{trimmed}` ({})", label(w)));
                    out_branches.push(h.clone());
                } else {
                    omitted += 1;
                    if let Some(ref b) = h {
                        omitted_branches.insert(b.clone());
                    }
                }
            }
        }
    }
    (out, out_branches, omitted, omitted_branches.into_iter().collect())
}

fn named(ids: &[String]) -> String {
    ids.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ")
}

fn work_item(r: &Record, compact: bool) -> String {
    let body = if compact { cut(&r.text, 120) } else { r.text.clone() };
    let mut lines = vec![format!("- {} [{}] {body}", label(r), dated_status(r))];
    if let Some(n) = r.need.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  need: {}", if compact { cut(n, 90) } else { n.to_string() }));
    }
    if let Some(e) = r.expect.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  expect: {}", if compact { cut(e, 90) } else { e.to_string() }));
    }
    if !r.uses.is_empty() {
        lines.push(format!("  이어받음: {}", named(&r.uses)));
    }
    if !r.refs.is_empty() {
        let cap = if compact { 2 } else { r.refs.len() };
        let shown: Vec<&str> = r.refs.iter().take(cap).map(String::as_str).collect();
        let extra = r.refs.len().saturating_sub(cap);
        let tail = if extra > 0 { format!(" (+{extra})") } else { String::new() };
        lines.push(format!("  ref: {}{tail}", shown.join(", ")));
    }
    if r.status == "running" {
        if let Some(last) = r.outcomes.last() {
            lines.push(format!("  최근 경과 ({}): {}", last.at, first_sentence(&last.text, 100)));
        }
    }
    lines.join("\n")
}

fn work_item_tagged(r: &Record, branch: &str) -> String {
    let mut lines = vec![format!("- {} [{}] ({branch}) {}", label(r), dated_status(r), cut(&r.text, 110))];
    if let Some(n) = r.need.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  need: {}", cut(n, 90)));
    }
    if let Some(e) = r.expect.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  expect: {}", cut(e, 90)));
    }
    if !r.refs.is_empty() {
        let shown: Vec<&str> = r.refs.iter().take(2).map(String::as_str).collect();
        let extra = r.refs.len().saturating_sub(2);
        let tail = if extra > 0 { format!(" (+{extra})") } else { String::new() };
        lines.push(format!("  ref: {}{tail}", shown.join(", ")));
    }
    lines.join("\n")
}

/// The question's view, and ONLY the target question id for the read log (avoiding read bloat).
pub fn scope(g: &Graph, qid: &str, budget: Option<usize>) -> Result<(String, Vec<String>)> {
    let q = g.get(qid).ok_or_else(|| Error::value(format!("'{qid}'")))?;
    if q.kind != "Question" {
        return Err(Error::value(format!("`{}`는 {}입니다. scope는 Question을 받습니다 (rgraph show {}).", q.id, q.kind, q.id)));
    }
    let rs = g.under(&q.id);
    let mut head = vec![format!("## 질문 {} [{}] {}", label(q), q.status, q.text)];
    if let Some(cur) = q.position() {
        let rev = cur.reviewed_at.as_deref().map_or(String::new(), |ra| format!(" · 확인 {ra}"));
        head.push(format!("현재 입장 ({}{rev}): {}", cur.at, cur.text));
        let undated_today = rs
            .iter()
            .filter(|r| r.kind == "Work")
            .flat_map(|r| &r.outcomes)
            .any(|o| o.at == cur.effective_at() && (o.ts.is_none() || cur.effective_ts().is_none()));
        let unreviewed = g.unreviewed_direct_outcomes(q);
        if !unreviewed.is_empty() {
            let ids: Vec<String> = unreviewed.iter().take(5).map(|(w, idx, o)| format!("`{}`", o.qualified_ref(&w.id, *idx))).collect();
            head.push(format!(
                "검토 대기 결과 {}개: {}{} — 검토 후 `rgraph position {} --hold --covers {}` 또는 같은 범위로 새 입장",
                unreviewed.len(),
                ids.join(", "),
                if unreviewed.len() > ids.len() { " …" } else { "" },
                q.id, g.review_refs(q)
            ));
        } else if let Some(latest) = g.effective_stale_date(q) {
            head.push(format!("입장 이후의 하위 결과 있음 (최신 {latest}) — position 갱신 필요"));
        } else if undated_today {
            head.push("입장과 같은 날 나온 결과가 있어 반영 여부를 알 수 없음 (같은 날 선후 미확정)".to_string());
        }
    } else {
        head.push("현재 입장: 없음".to_string());
    }
    if !q.uses.is_empty() {
        let listed = q
            .uses
            .iter()
            .enumerate()
            .map(|(idx, u)| {
                if idx < 3 {
                    if let Some(t) = g.get(u) {
                        return format!("`{}` [{} {}] {}", t.id, t.kind, t.status, first_sentence(&t.text, 60));
                    }
                }
                format!("`{u}`")
            })
            .collect::<Vec<_>>()
            .join("; ");
        head.push(format!("참조(uses): {listed}"));
    }
    let rev_uses: Vec<&Record> = g.used_by(&q.id);
    if !rev_uses.is_empty() {
        let listed = rev_uses.iter().map(|r| format!("`{}`", r.id)).collect::<Vec<_>>().join(", ");
        head.push(format!("이 질문을 참조하는 기록: {listed}"));
    }
    let above: Vec<String> = g.ancestors(&q.id).into_iter().filter(|a| a.id != q.id).map(label).collect();
    if !above.is_empty() {
        head.push(format!("상위: {}", above.join(" > ")));
    }

    let more = format!("rgraph scope {} --full", q.id);
    let more_of = |kind: &str| format!("rgraph find --kind {kind} --under {}", q.id);
    let (more_works, more_claims, more_decisions) = (more_of("work"), more_of("claim"), more_of("decision"));
    fn newest_first(mut xs: Vec<&Record>) -> Vec<&Record> {
        xs.sort_by(|a, b| (b.at.as_str(), b.ts.as_deref().unwrap_or(""), b.line).cmp(&(a.at.as_str(), a.ts.as_deref().unwrap_or(""), a.line)));
        xs
    }
    fn newest_active(mut xs: Vec<&Record>) -> Vec<&Record> {
        xs.sort_by(|a, b| (b.latest_date(), b.latest_ts(), b.line).cmp(&(a.latest_date(), a.latest_ts(), a.line)));
        xs
    }
    let of = |kind: &str, pred: &dyn Fn(&Record) -> bool| -> Vec<&Record> {
        rs.iter().copied().filter(|r| r.kind == kind && pred(r)).collect()
    };
    let pending = newest_first(of("Decision", &|r| r.status == "pending"));
    let mut decided = newest_first(of("Decision", &|r| r.status != "pending"));
    if let Some(i) = decided.iter().position(|d| d.status=="made" && d.by.as_deref()==Some("user")) {
        decided[..=i].rotate_right(1);
    }
    let running = newest_active(of("Work", &|r| r.status == "running"));
    let planned = newest_first(of("Work", &|r| r.status == "planned"));
    let works_all: Vec<&Record> = rs.iter().copied().filter(|r| r.kind == "Work").collect();
    let mut claims = newest_first(of("Claim", &|r| r.live() && !g.replaced_by.contains_key(&r.id)));
    claims.sort_by_key(|c| !contested(g, c));
    let refuted = newest_first(of("Claim", &|r| r.status == "refuted" && !g.replaced_by.contains_key(&r.id)));
    let given_up = |w: &Record| matches!(w.status.as_str(), "dropped" | "parked");
    let tried = newest_active(of("Work", &|w| !w.outcomes.is_empty() || given_up(w)));
    let line = newest_active(of("Work", &|w| w.status == "running" || !w.outcomes.is_empty()))
        .into_iter()
        .map(|w| line_of_work(g, w, &q.id))
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let others: Vec<&Record> = tried.into_iter().filter(|w| !line.iter().any(|l| l.id == w.id)).collect();

    // For parent/pillar questions, roll up pending Decisions and running Works from open sub-questions
    // so starting on a root/pillar question surfaces live operational work immediately.
    let mut sub_pending: Vec<&Record> = Vec::new();
    let mut sub_running: Vec<&Record> = Vec::new();
    if !g.children(&q.id).is_empty() {
        let open_desc: Vec<String> = g
            .descendants(&q.id)
            .into_iter()
            .filter(|d| {
                let anc = g.ancestors(d);
                let after_q = anc.iter().skip_while(|a| a.id != q.id).skip(1);
                let mut any = false;
                for a in after_q {
                    any = true;
                    if a.status != "open" {
                        return false;
                    }
                }
                any
            })
            .collect();
        for d in &open_desc {
            for r in g.under(d) {
                if r.kind == "Decision" && r.status == "pending" {
                    sub_pending.push(r);
                } else if r.kind == "Work" && r.status == "running" {
                    sub_running.push(r);
                }
            }
        }
        sub_pending = newest_first(sub_pending);
        sub_running = newest_active(sub_running);
    }

    let full = budget.is_none();
    let compact = !full;
    let child = |c: &Record| -> String {
        let n = counts(g, &c.id);
        format!("- {} [{}] {}{}", label(c), c.status, stance(g, c, 100), if n.is_empty() { String::new() } else { format!(" · {n}") })
    };
    let claim = |c: &Record| -> String {
        let s = support(g, &c.id);
        let used = g.used_by(&c.id);
        let u = if used.is_empty() { String::new() } else { format!(" · 참조됨 {}", used.len()) };
        let body = if compact { cut(&c.text, 110) } else { c.text.clone() };
        let flag = if contested(g, c) { " · 엇갈림: 반박 결과를 보고 상태를 판단하세요" } else { "" };
        let mut lines =
            vec![format!("- {} [{}] {body}{}{u}{flag}", label(c), c.status, if s.is_empty() { String::new() } else { format!(" ({s})") })];
        lines.extend(evidence_lines(g, &c.id, full));
        lines.join("\n")
    };
    let decision = |d: &Record| -> String {
        let mut extra = Vec::new();
        if let Some(w) = d.why.as_deref().filter(|s| !s.is_empty()) {
            extra.push(format!("why: {}", if compact { cut(w, 90) } else { w.to_string() }));
        }
        if let Some(b) = d.by.as_deref().filter(|s| !s.is_empty()) {
            extra.push(format!("by: {b}"));
        }
        if !d.on.is_empty() {
            let ons = d.on.iter().map(|i| format!("`{i}`")).collect::<Vec<_>>().join(", ");
            extra.push(format!("on: {ons}"));
        }
        let body = if compact { cut(&d.text, 110) } else { d.text.clone() };
        format!("- {} [{}] {body}{}", label(d), dated_status(d),
                if extra.is_empty() { String::new() } else { format!(" — {}", extra.join("; ")) })
    };

    let shown_running = if full { &running[..] } else { &running[..running.len().min(6)] };
    let shown_planned = if full { &planned[..] } else { &planned[..planned.len().min(6)] };
    let shown_claims = if full { &claims[..] } else { &claims[..claims.len().min(8)] };
    let shown_refuted = if full { &refuted[..] } else { &refuted[..refuted.len().min(5)] };
    let linked = linked_elsewhere(g, &q.id);
    let past: Vec<&Dated> = q.positions.iter().rev().skip(1).collect();
    let shown_past = &past[..past.len().min(if full { past.len() } else { 5 })];
    let shown_line = if full { &line[..] } else { &line[..line.len().min(6)] };
    let shown_others = if full { &others[..] } else { &others[..others.len().min(12)] };
    let shown_decided = if full { &decided[..] } else { &decided[..decided.len().min(5)] };
    let shown_sub_pending = if full { &sub_pending[..] } else { &sub_pending[..sub_pending.len().min(5)] };
    let shown_sub_running = if full { &sub_running[..] } else { &sub_running[..sub_running.len().min(5)] };
    let (key_refs, _, refs_omitted, _) = collect_refs(g, &works_all, if full { None } else { Some(5) });
    let branch_tag = |r: &Record| -> String {
        r.under
            .as_deref()
            .and_then(|u| g.get(u))
            .map(|parent| format!("하위 {}", label(parent)))
            .unwrap_or_default()
    };
    let mut pending_items: Vec<String> = pending.iter().map(|d| decision(d)).collect();
    pending_items.extend(shown_sub_pending.iter().map(|d| format!("{} [{}]", decision(d), branch_tag(d))));
    let mut running_items: Vec<String> = shown_running.iter().map(|r| work_item(r, compact)).collect();
    running_items.extend(shown_sub_running.iter().map(|r| work_item_tagged(r, &branch_tag(r))));

    let mut sections = [
        Section::new("사용자 결정 대기", pending_items, 7, 2, &format!("{more_decisions} --status pending")),
        Section::new("하위 질문", g.children(&q.id).into_iter().map(child).collect(), 5, 2, &more_of("question")),
        Section::new("진행 중인 작업", running_items, 7, 2, &more_works),
        Section::new("계획된 작업", shown_planned.iter().map(|r| work_item(r, compact)).collect(), 2, 0, &more_works),
        Section::new("실험 흐름 (최신부터 거슬러 올라감)", shown_line.iter().map(|w| step_item(g, w, &q.id, full)).collect(), 6, 2, &more_works),
        Section::new("최근 결과", shown_others.iter().map(|w| tried_item(w, full)).collect(), 4, 2, &more_works),
        Section::new(
            "이전 입장",
            shown_past.iter().map(|p| format!("- {}: {}", p.at, if full { p.text.clone() } else { cut(&p.text, 160) })).collect(),
            2,
            0,
            &format!("rgraph show {} --full", q.id),
        ),
        Section::new("최근 결정", shown_decided.iter().map(|d| decision(d)).collect(), 4, 2, &more_decisions),
        Section::new("기각된 주장 (재시도 주의)", shown_refuted.iter().map(|c| claim(c)).collect(), 5, 1, &more_claims),
        Section::new("살아 있는 주장", shown_claims.iter().map(|c| claim(c)).collect(), 5, 2, &more_claims),
        Section::new("연결된 다른 가지", linked.iter().take(if full { linked.len() } else { 6 }).cloned().collect(), 3, 1, &more),
        Section::new("핵심 참조 파일 (ref)", key_refs, 2, 1, &more),
    ];
    if !full {
        sections[0].dropped = sub_pending.len().saturating_sub(5);
        sections[2].dropped = running.len().saturating_sub(6) + sub_running.len().saturating_sub(5);
        sections[3].dropped = planned.len().saturating_sub(6);
        sections[4].dropped = line.len().saturating_sub(6);
        sections[5].dropped = others.len().saturating_sub(12);
        sections[6].dropped = past.len().saturating_sub(5);
        sections[7].dropped = decided.len().saturating_sub(5);
        sections[8].dropped = refuted.len().saturating_sub(5);
        sections[9].dropped = claims.len().saturating_sub(8);
        sections[10].dropped = linked.len().saturating_sub(6);
        sections[11].dropped = refs_omitted;
    }
    let text = fit(&head.join("\n"), &mut sections, budget, &more);
    Ok((text, vec![q.id.clone()]))
}

fn line_of_work<'a>(g: &'a Graph, work: &'a Record, qid: &str) -> Vec<&'a Record> {
    let mut line = vec![work];
    while let Some(from) = g.leads_from(line[line.len() - 1]).filter(|f| !line.iter().any(|l| l.id == f.id)) {
        line.push(from);
        if g.home(&from.id) != Some(qid) {
            break;
        }
    }
    if line.len() > 1 { line } else { Vec::new() }
}

fn outcome_text(o: &Outcome, full: bool) -> String {
    let body = if full { o.text.clone() } else { cut(&o.text, 120) };
    let bears: Vec<String> = o.bears.iter().map(|b| format!("{} `{}`", b.dir, b.claim)).collect();
    let link = if bears.is_empty() { String::new() } else { format!(" → {}", bears.join(", ")) };
    let shows = if o.shows.is_empty() { String::new() } else { format!(" [근거 {}]", o.shows.len()) };
    format!("{body}{link}{shows}")
}

fn step_item(g: &Graph, w: &Record, qid: &str, full: bool) -> String {
    let home = g.home(&w.id).filter(|h| *h != qid).map_or(String::new(), |h| format!(" (다른 가지 `{h}`)"));
    let next = g.leads_from(w).map(|f| f.id.as_str());
    let also: Vec<String> = w.uses.iter().filter(|u| g.resolve(u) != next).cloned().collect();
    let also = if also.is_empty() || !home.is_empty() { String::new() } else { format!(" · 함께 근거로: {}", named(&also)) };
    let mut lines = vec![format!("- {} [{}]{home}{also}", label(w), dated_status(w))];
    let skip = if full { 0 } else { w.outcomes.len().saturating_sub(3) };
    lines.extend(w.outcomes.iter().skip(skip).map(|o| format!("  {}: {}", o.at, outcome_text(o, full))));
    if skip > 0 {
        lines.push(format!("  앞선 결과 {skip}개 — rgraph show {}", w.id));
    }
    lines.join("\n")
}

fn tried_item(w: &Record, full: bool) -> String {
    let from = if w.uses.is_empty() { String::new() } else { format!(" ← {}", named(&w.uses)) };
    let Some(newest) = w.outcomes.last() else {
        let last_note = w.detail.as_deref().and_then(|d| d.lines().rev().find(|l| !l.trim().is_empty())).unwrap_or(&w.text);
        return format!("- {} [{}]: {}{from}", label(w), dated_status(w), if full { last_note.to_string() } else { cut(last_note, 120) });
    };
    let mut lines = vec![format!("- {} {}: {}{from}", newest.at, label(w), outcome_text(newest, full))];
    let earlier = w.outcomes.iter().rev().skip(1);
    if full {
        lines.extend(earlier.map(|o| format!("  {}: {}", o.at, outcome_text(o, true))));
    } else {
        let verdict = earlier.into_iter().find(|o| !o.bears.is_empty()).filter(|_| newest.bears.is_empty());
        lines.extend(verdict.map(|o| format!("  앞선 판정 {}: {}", o.at, outcome_text(o, false))));
    }
    lines.join("\n")
}

fn contested(g: &Graph, c: &Record) -> bool {
    matches!(c.status.as_str(), "open" | "supported") && g.supports_weakens(&c.id).1 > 0
}

fn evidence_lines(g: &Graph, claim_id: &str, full: bool) -> Vec<String> {
    let evidence = g.claim_evidence(claim_id);
    [("weakens", "반박"), ("supports", "지지")]
        .iter()
        .flat_map(|(dir, name)| {
            evidence.iter().filter(move |e| e.3 == *dir).take(if full { usize::MAX } else { 1 }).map(move |(w, idx, o, _)| {
                let body = if full { o.text.clone() } else { cut(&o.text, 100) };
                format!("  {name} `{}` {}: {body}", o.qualified_ref(&w.id, *idx), o.at)
            })
        })
        .collect()
}

fn linked_elsewhere(g: &Graph, qid: &str) -> Vec<String> {
    fn names<'a>(g: &'a Graph, r: &'a Record) -> impl Iterator<Item = &'a str> {
        let bears = r.outcomes.iter().flat_map(|o| &o.bears).map(|b| &b.claim);
        r.uses.iter().chain(&r.on).chain(r.replaces.iter().map(|x| &x.id)).chain(bears).filter_map(|id| g.resolve(id))
    }
    let is_own = |id: &str| g.get(id).is_some_and(|r| r.kind != "Question" && g.home(id) == Some(qid));
    let mut links: IndexMap<&str, &str> = IndexMap::new();
    for r in g.records.values().filter(|r| r.kind != "Question") {
        if !is_own(&r.id) && r.on.iter().any(|id| g.resolve(id) == Some(qid)) {
            links.entry(&r.id).or_insert(qid);
        }
        for id in names(g, r) {
            match (is_own(&r.id), is_own(id)) {
                (true, false) => links.entry(id).or_insert(&r.id),
                (false, true) => links.entry(&r.id).or_insert(id),
                _ => continue,
            };
        }
    }
    let mut linked: Vec<(&Record, &str)> =
        links.into_iter().filter_map(|(id, via)| Some((g.get(id).filter(|r| r.kind != "Question")?, via))).collect();
    linked.sort_by_key(|(r, _)| std::cmp::Reverse((r.status == "pending", r.latest_date(), r.latest_ts(), r.line)));
    linked
        .into_iter()
        .map(|(r, via)| {
            let said = r.outcomes.last().map_or_else(|| cut(&r.text, 90), |o| format!("결과: {}", cut(&o.text, 100)));
            format!("- {} [{} {}] {said} (연결: `{via}`)", label(r), r.kind, r.status)
        })
        .collect()
}

fn format_evidence_sources(g: &Graph, claim_id: &str) -> String {
    let ev = g.claim_evidence(claim_id);
    if ev.is_empty() {
        return String::new();
    }
    let mut sup_refs = Vec::new();
    let mut wk_refs = Vec::new();
    for (w, idx, o, dir) in ev {
        let qref = o.qualified_ref(&w.id, idx);
        if dir == "supports" {
            if sup_refs.len() < 3 {
                sup_refs.push(format!("`{qref}`"));
            }
        } else if dir == "weakens" && wk_refs.len() < 3 {
            wk_refs.push(format!("`{qref}`"));
        }
    }
    let mut parts = Vec::new();
    if !sup_refs.is_empty() {
        parts.push(format!("지지: {}", sup_refs.join(", ")));
    }
    if !wk_refs.is_empty() {
        parts.push(format!("반박: {}", wk_refs.join(", ")));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" · 출처 {}", parts.join(" / "))
    }
}

/// Picks an accurate follow-up command for omitted items across branches (never pointing at an
/// unrelated frontier branch when omitted items live elsewhere).
fn branch_followup(omitted_branches: &[String], multi_cmd: &str) -> String {
    match omitted_branches {
        [single] => format!("rgraph scope {single}"),
        _ => multi_cmd.to_string(),
    }
}

fn peers_block(others: &[String]) -> String {
    let mut lines: Vec<String> = others.iter().take(3).cloned().collect();
    let extra = others.len().saturating_sub(3);
    if extra > 0 {
        lines.push(format!("… {extra}개 더 — rgraph where"));
    }
    format!("### 함께 켜진 다른 대화\n{}", lines.join("\n"))
}

pub fn branch_choice(g: &Graph, others: &[String], budget: usize) -> String {
    let has_records = |q: &&Record| g.under(&q.id).iter().any(|r| r.kind != "Question");
    let recent: Vec<String> = frontier_questions(g).into_iter().filter(has_records).take(3).map(label).collect();
    let mut guide = vec![
        "### 가지 고르기".to_string(),
        "- 이 대화의 답이 입장을 바꿀 질문을 찾고, 그중 가장 아래 것을 골라 `rgraph on --no-rules <id>`를 실행하세요. 고른 경로와 이유를 사용자에게 한 줄로 알립니다.".to_string(),
        "- 비슷한 후보가 둘 이상이면 차이를 붙여 묻고, 상위 질문만 맞으면 새 하위 질문을 제안하고, 논의가 아직 없으면 추측하지 말고 물으세요.".to_string(),
    ];
    if !recent.is_empty() {
        guide.push(format!("- 최근에 움직인 가지: {}", recent.join(" · ")));
    }
    let mut tail = guide.join("\n");
    if !others.is_empty() {
        tail.push_str(&format!("\n\n{}", peers_block(others)));
    }
    let map = outline(g, budget.saturating_sub(size(&tail) + 2), MapView::Questions);
    join_within_budget(&[map, tail], budget)
}

pub fn project_brief(g: &Graph, others: &[String], budget: usize) -> String {
    fn newest_first(mut xs: Vec<&Record>) -> Vec<&Record> {
        xs.sort_by(|a, b| (b.latest_date(), b.latest_ts(), b.line).cmp(&(a.latest_date(), a.latest_ts(), a.line)));
        xs
    }
    let branch_of = |r: &Record| -> String {
        g.home(&r.id)
            .and_then(|u| g.get(u))
            .map(label)
            .unwrap_or_else(|| "루트".to_string())
    };
    let mut pending = Vec::new();
    let mut decided = Vec::new();
    let mut running = Vec::new();
    let mut planned = Vec::new();
    let mut refuted = Vec::new();
    let mut works_all = Vec::new();
    let mut outcomes: Vec<(&Outcome, &Record, usize)> = Vec::new();
    for r in g.records.values() {
        if !in_open_branch(g, r) {
            continue;
        }
        match (r.kind.as_str(), r.status.as_str()) {
            ("Decision", "pending") => pending.push(r),
            ("Decision", "made") => decided.push(r),
            ("Work", "running") => {
                works_all.push(r);
                running.push(r);
                for (idx, o) in r.outcomes.iter().enumerate() {
                    outcomes.push((o, r, idx));
                }
            }
            ("Work", "planned") => {
                works_all.push(r);
                planned.push(r);
            }
            ("Work", "done") => {
                works_all.push(r);
                for (idx, o) in r.outcomes.iter().enumerate() {
                    outcomes.push((o, r, idx));
                }
            }
            ("Claim", "refuted") if !g.replaced_by.contains_key(&r.id) => refuted.push(r),
            _ => {}
        }
    }
    pending = newest_first(pending);
    decided = newest_first(decided);
    running = newest_first(running);
    planned = newest_first(planned);
    refuted = newest_first(refuted);
    outcomes.sort_by(|a, b| {
        (b.0.at.as_str(), b.0.ts.as_deref().unwrap_or(""), b.1.line, b.2)
            .cmp(&(a.0.at.as_str(), a.0.ts.as_deref().unwrap_or(""), a.1.line, a.2))
    });
    let (key_refs, key_ref_branches, refs_omitted, omitted_ref_branches) = collect_refs(g, &works_all, Some(5));
    let refuted_shown_branches: Vec<Option<String>> = refuted.iter().take(4).map(|c| g.home(&c.id).map(str::to_string)).collect();
    let refuted_omitted_branches: Vec<String> = {
        let mut s: IndexSet<String> = IndexSet::new();
        for c in refuted.iter().skip(4) {
            if let Some(h) = g.home(&c.id) {
                s.insert(h.to_string());
            }
        }
        s.into_iter().collect()
    };

    let frontier_top = frontier_questions(g).into_iter().next();
    let frontier_claims: Vec<&Record> = frontier_top
        .map(|top| {
            newest_first(
                g.under(&top.id)
                    .into_iter()
                    .filter(|r| r.kind == "Claim" && r.live() && !g.replaced_by.contains_key(&r.id))
                    .collect(),
            )
        })
        .unwrap_or_default();

    if others.is_empty()
        && pending.is_empty()
        && decided.is_empty()
        && running.is_empty()
        && planned.is_empty()
        && outcomes.is_empty()
        && refuted.is_empty()
        && key_refs.is_empty()
        && frontier_claims.is_empty()
    {
        return String::new();
    }

    let mut head_lines = vec!["## 현재 프로젝트 핵심 현황 (open 분기 기준)".to_string()];
    if let Some(top) = frontier_top {
        if g.under(&top.id).iter().any(|c| c.kind != "Question") {
            let unrev = g.unreviewed_direct_outcomes(top).len();
            let unrev_note = if unrev > 0 { format!(" · 검토 대기 {unrev}건") } else { String::new() };
            head_lines.push(format!(
                "활성 최전선: {} — {}{unrev_note} (`rgraph brief {}`)",
                label(top),
                stance(g, top, 100),
                top.id
            ));
        }
    }

    let pending_items: Vec<String> = pending
        .iter()
        .take(6)
        .map(|d| {
            let mut extra = Vec::new();
            if let Some(b) = d.by.as_deref().filter(|s| !s.is_empty()) {
                extra.push(format!("by: {b}"));
            }
            if !d.on.is_empty() {
                let ons = d.on.iter().map(|i| format!("`{i}`")).collect::<Vec<_>>().join(", ");
                extra.push(format!("on: {ons}"));
            }
            let tail = if extra.is_empty() { String::new() } else { format!(" — {}", extra.join("; ")) };
            format!("- {} [{}] ({}) {}{tail}", label(d), dated_status(d), branch_of(d), cut(&d.text, 110))
        })
        .collect();
    let running_items: Vec<String> = running.iter().take(6).map(|r| work_item_tagged(r, &branch_of(r))).collect();
    let outcome_items: Vec<String> = outcomes
        .iter()
        .take(5)
        .map(|(o, r, idx)| {
            let bears: Vec<String> = o.bears.iter().map(|b| format!("{} `{}`", b.dir, b.claim)).collect();
            let b_str = if bears.is_empty() { String::new() } else { format!(" → {}", bears.join(", ")) };
            let otag = o.id.as_deref().map_or_else(|| format!("#{}", idx + 1), str::to_string);
            format!("- {} {} ({}, {otag}): {}{b_str}", o.at, label(r), branch_of(r), first_sentence(&o.text, 110))
        })
        .collect();
    let decided_items: Vec<String> = decided
        .iter()
        .take(4)
        .map(|d| {
            let why = d.why.as_deref().filter(|s| !s.is_empty()).map(|w| format!(" — {}", first_sentence(w, 80))).unwrap_or_default();
            format!("- {} [{}] ({}) {}{why}", label(d), dated_status(d), branch_of(d), cut(&d.text, 90))
        })
        .collect();
    let refuted_items: Vec<String> = refuted
        .iter()
        .take(4)
        .map(|c| {
            let s = support(g, &c.id);
            let s_str = if s.is_empty() { String::new() } else { format!(" ({s})") };
            let src = format_evidence_sources(g, &c.id);
            format!("- {} ({}) {}{s_str}{src}", label(c), branch_of(c), first_sentence(&c.text, 95))
        })
        .collect();
    let planned_items: Vec<String> = planned
        .iter()
        .take(4)
        .map(|r| {
            let exp = r.expect.as_deref().filter(|s| !s.is_empty()).map(|e| format!(" · expect: {}", cut(e, 70))).unwrap_or_default();
            format!("- {} ({}) {}{exp}", label(r), branch_of(r), cut(&r.text, 90))
        })
        .collect();

    let frontier_claim_items: Vec<String> = frontier_claims
        .iter()
        .take(5)
        .map(|c| {
            let (sup, wk) = g.supports_weakens(&c.id);
            let ev = format!("지지 {sup} · 반박 {wk}");
            let src = format_evidence_sources(g, &c.id);
            format!("- {} [{} | {ev}] {}{src}", label(c), c.status, first_sentence(&c.text, 95))
        })
        .collect();

    let frontier_cmd = frontier_top
        .map_or_else(|| "rgraph find".to_string(), |top| format!("rgraph scope {}", top.id));
    let refs_cmd = branch_followup(&omitted_ref_branches, "rgraph find --kind work");
    let refuted_cmd = branch_followup(&refuted_omitted_branches, "rgraph find --status refuted");

    let mut sections = [
        Section::new("함께 켜진 다른 대화", others.iter().take(4).cloned().collect(), 8, 2, "rgraph where"),
        Section::new("사용자 결정 대기", pending_items, 7, 2, "rgraph find --status pending"),
        Section::new("진행 중인 작업", running_items, 6, 2, "rgraph find --status running"),
        Section::new("최근 결과", outcome_items, 4, 2, "rgraph find --kind work"),
        Section::new("최근 결정", decided_items, 4, 1, "rgraph find --kind decision"),
        Section::new("핵심 참조 파일 (ref)", key_refs, 3, 1, &refs_cmd)
            .with_branch_tracking(key_ref_branches, omitted_ref_branches, "rgraph find --kind work"),
        Section::new("기각된 주장 (재시도 주의)", refuted_items, 3, 1, &refuted_cmd)
            .with_branch_tracking(refuted_shown_branches, refuted_omitted_branches, "rgraph find --status refuted"),
        Section::new("계획된 작업", planned_items, 2, 0, "rgraph find --status planned"),
        Section::new("활성 최전선 주요 주장", frontier_claim_items, 1, 0, &frontier_cmd),
    ];
    sections[0].dropped = others.len().saturating_sub(4);
    sections[1].dropped = pending.len().saturating_sub(6);
    sections[2].dropped = running.len().saturating_sub(6);
    sections[3].dropped = outcomes.len().saturating_sub(5);
    sections[4].dropped = decided.len().saturating_sub(4);
    sections[5].dropped = refs_omitted;
    sections[6].dropped = refuted.len().saturating_sub(4);
    sections[7].dropped = planned.len().saturating_sub(4);
    sections[8].dropped = frontier_claims.len().saturating_sub(5);
    fit(&head_lines.join("\n"), &mut sections, Some(budget), "rgraph where")
}

// --- show -----------------------------------------------------------------------------

const SHOW_MAX_HISTORY: usize = 6;

/// What one position newly reviewed, as `show` prints it: its `covers` delta against every earlier
/// position (so full-snapshot legacy graphs and compacted ones read the same), newest outcome first
/// (unresolved refs last). Default `show` drops `@hash8` and lists 4; `--full` keeps both.
fn covers_note(g: &Graph, delta: &[(String, graph::CoverKey)], full: bool) -> String {
    if delta.is_empty() {
        return String::new();
    }
    let mut ranked: Vec<(Option<(&str, &str, usize, usize)>, usize, &str)> = delta
        .iter()
        .enumerate()
        .map(|(n, (c, k))| {
            let when = g.cover_outcome(k).map(|(w, idx, o)| (o.at.as_str(), o.ts.as_deref().unwrap_or(""), w.line, idx));
            (when, n, c.as_str())
        })
        .collect();
    ranked.sort_by(|a, b| match (&a.0, &b.0) {
        (Some(x), Some(y)) => y.cmp(x).then(a.1.cmp(&b.1)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.1.cmp(&b.1),
    });
    let refs: Vec<&str> = ranked
        .iter()
        .map(|(_, _, c)| if full { *c } else { c.split_once('@').map_or(*c, |(t, _)| t) })
        .collect();
    let cap = if full { refs.len() } else { refs.len().min(4) };
    let extra = refs.len() - cap;
    let tail = if extra > 0 { format!(" 외 {extra}건") } else { String::new() };
    format!(" [검토: {}{tail}]", refs[..cap].join(", "))
}

fn format_record(g: &Graph, r: &Record, full: bool) -> String {
    let mut lines = vec![format!("- **{} `{}`** [{}] ({})", r.kind, r.id, r.status, r.at)];
    if let Some(t) = r.title.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  - title: {t}"));
    }
    lines.push(format!("  - text: {}", r.text));
    if let Some(u) = &r.under {
        lines.push(format!("  - under: `{u}`"));
    }
    if let Some(i) = &r.in_conv {
        lines.push(format!("  - in: {i}"));
    }
    if r.kind == "Claim" {
        let evidence = g.claim_evidence(&r.id);
        for dir in ["supports", "weakens"] {
            let matching: Vec<_> = evidence.iter().filter(|e| e.3 == dir).collect();
            let cap = if full { matching.len() } else { 3 };
            for (w,i,o,_) in matching.iter().take(cap) {
                lines.push(format!("  - {dir} `{}` ({}): {}", o.qualified_ref(&w.id,*i), o.at, if full { o.text.clone() } else { cut(&o.text,100) }));
            }
            if matching.len() > cap { lines.push(format!("  - {dir} {}건 더 — rgraph show {} --full", matching.len()-cap, r.id)); }
        }
    }
    if r.kind == "Question" {
        let mut history = Vec::new();
        for node in std::iter::once(r).chain(g.under(&r.id)) {
            if node.kind == "Decision" {
                let targets = if node.on.is_empty() { String::new() } else { format!(" (on: {})",node.on.join(", ")) };
                let why = node.why.as_deref().unwrap_or("이유 미기록");
                let prose = if full { format!("{} — {why}",node.text) } else { format!("{} — {}",cut(&node.text,80),cut(why,90)) };
                history.push((node.at.as_str(),node.line,format!("{} {} [{} / {}]{targets} {prose}",node.at,node.id,node.status,
                    node.by.as_deref().unwrap_or("미기록"))));
            }
            for old in &node.replaces {
                history.push((node.at.as_str(),node.line,format!("{} {} → {} — {}",node.at,old.id,node.id,old.why.as_deref().unwrap_or("이유 미기록"))));
            }
        }
        history.sort_by_key(|e| (e.0,e.1));
        let skip = if full {0} else {history.len().saturating_sub(4)};
        if skip > 0 {
            if let Some(user) = g.under(&r.id).into_iter().filter(|d| d.kind=="Decision" && d.status=="made" && d.by.as_deref()==Some("user"))
                .max_by_key(|d| (&d.at,d.line)) {
                if let Some(i) = history.iter().position(|entry| entry.1==user.line).filter(|i| *i<skip) {
                    history[i..=skip].rotate_left(1);
                }
            }
        }
        if skip>0 { lines.push(format!("  - 이전 결정·교체 {skip}건 생략 — rgraph show {} --full",r.id)); }
        for (_,_,entry) in history.into_iter().skip(skip) {
            lines.push(format!("  - 결정·교체: {}",entry));
        }
    }
    let pos_skip = if full { 0 } else { r.positions.len().saturating_sub(SHOW_MAX_HISTORY) };
    if pos_skip > 0 {
        lines.push(format!("  - … 이전 position {pos_skip}건 생략 — rgraph show {} --full", r.id));
    }
    // Deltas run over every position (the elided ones too), so numbers and deltas stay absolute.
    let deltas = g.covers_deltas(&r.positions);
    for (idx, (p, delta)) in r.positions.iter().zip(&deltas).enumerate().skip(pos_skip) {
        let rev = p.reviewed_at.as_deref().map_or(String::new(), |ra| format!(" (확인 {ra})"));
        let cov = covers_note(g, delta, full);
        let h = graph::position_hash(p);
        lines.push(format!("  - position #{} [{h}]: {}{rev} | {}{cov}", idx + 1, p.at, p.text));
    }
    if let Some(n) = &r.need {
        lines.push(format!("  - need: {n}"));
    }
    if let Some(e) = &r.expect {
        lines.push(format!("  - expect: {e}"));
    }
    let out_skip = if full { 0 } else { r.outcomes.len().saturating_sub(SHOW_MAX_HISTORY) };
    if out_skip > 0 {
        lines.push(format!("  - … 이전 outcome {out_skip}건 생략 — rgraph show {} --full", r.id));
    }
    for (idx, o) in r.outcomes.iter().enumerate().skip(out_skip) {
        let num = idx + 1;
        let h = crate::graph::outcome_hash(o);
        let oid = o.id.as_deref().map_or(String::new(), |id| format!(" (id: {id})"));
        let bears: Vec<String> = o.bears.iter().map(|b| format!("{} `{}`", b.dir, b.claim)).collect();
        let b_str = if bears.is_empty() { String::new() } else { format!(" → {}", bears.join(", ")) };
        lines.push(format!("  - outcome #{num} [{h}]: {} | {}{oid}{b_str}", o.at, o.text));
        for s in &o.shows {
            lines.push(format!("    - shows: {} | {} | {}", s.dir, s.path, s.caption));
        }
    }
    if !r.refs.is_empty() {
        lines.push(format!("  - ref: {}", r.refs.join(", ")));
    }
    if let Some(b) = &r.by {
        lines.push(format!("  - by: {b}"));
    }
    if let Some(w) = &r.why {
        lines.push(format!("  - why: {w}"));
    }
    if !r.on.is_empty() {
        lines.push(format!("  - on: {}", r.on.iter().map(|i| format!("`{i}`")).collect::<Vec<_>>().join(", ")));
    }
    for rep in &r.replaces {
        match &rep.why {
            Some(w) => lines.push(format!("  - replaces: `{}` — {w}", rep.id)),
            None => lines.push(format!("  - replaces: `{}`", rep.id)),
        }
    }
    if !r.uses.is_empty() {
        lines.push(format!("  - uses: {}", r.uses.iter().map(|i| format!("`{i}`")).collect::<Vec<_>>().join(", ")));
    }
    if !r.was.is_empty() {
        lines.push(format!("  - was: {}", r.was.iter().map(|i| format!("`{i}`")).collect::<Vec<_>>().join(", ")));
    }
    for (name, val) in [("body", &r.body), ("detail", &r.detail)] {
        if let Some(v) = val {
            if full || base::len(v) <= 240 {
                lines.push(format!("  - {name}: {v}"));
            } else {
                lines.push(format!("  - {name}: {}… ({}자 생략 — rgraph show {} --full)", base::take(v, 120), base::len(v), r.id));
            }
        }
    }
    lines.push(format!("(graph.jsonl {}행)", r.line));
    lines.join("\n")
}

pub fn show(g: &Graph, ids: &[String], full: bool) -> (String, Vec<String>) {
    let mut out = Vec::new();
    let mut shown = Vec::new();
    for want in ids {
        let Some(r) = g.get(want) else {
            let near: Vec<&str> = g.records.keys().filter(|i| i.contains(want.as_str()) || want.contains(i.as_str())).take(3).map(String::as_str).collect();
            let hint = if near.is_empty() { String::new() } else { format!(" (비슷한 id: {})", near.join(", ")) };
            out.push(format!("`{want}`: 그래프에 없음{hint}"));
            continue;
        };
        if &r.id != want {
            out.push(format!("`{want}`는 `{}`에 합쳐졌습니다 (was).", r.id));
        }
        shown.push(r.id.clone());
        out.push(format_record(g, r, full));
        let out_skip = if full { 0 } else { r.outcomes.len().saturating_sub(SHOW_MAX_HISTORY) };
        let mut linked: IndexSet<&str> = IndexSet::new();
        for id in r.under.iter().map(String::as_str)
            .chain(r.replaces.iter().map(|x| x.id.as_str()))
            .chain(r.uses.iter().map(String::as_str))
            .chain(r.on.iter().map(String::as_str))
            .chain(r.outcomes[out_skip..].iter().flat_map(|o| o.bears.iter().map(|b| b.claim.as_str())))
        {
            if let Some(res) = g.resolve(id).filter(|&i| i != r.id) {
                linked.insert(res);
            }
        }
        for u in g.used_by(&r.id) {
            if u.id != r.id {
                linked.insert(&u.id);
            }
        }
        if let Some(by) = g.replaced_by.get(&r.id) {
            linked.insert(by);
        }
        let links: Vec<String> = linked
            .into_iter()
            .filter_map(|i| g.records.get(i))
            .map(|x| format!("- `{}` [{} {}] {}", x.id, x.kind, x.status, cut(&x.text, 110)))
            .collect();
        if !links.is_empty() {
            out.push(format!("이어진 기록:\n{}", links.join("\n")));
        }
    }
    (out.join("\n\n"), shown)
}

// --- mode context -----------------------------------------------------------------------

fn render_template(template: &str, rgraph: &str, graph: &str, question: Option<&str>, prefix: &str) -> String {
    let question_text = question.map_or("지정 없음".to_string(), |q| format!("`{q}`"));
    let values = [("rgraph", rgraph.to_string()), ("graph", graph.to_string()), ("question", question_text),
                  ("question_id", question.unwrap_or("question-id").to_string()), ("prefix", prefix.to_string()),
                  ("today", base::today()), ("statuses", graph::status_summary()),
                  ("shows_dirs", SHOWS_DIRECTIONS.join("|"))];
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with("{{") || rest.starts_with("}}") {
            out.push_str(&rest[..1]);
            rest = &rest[2..];
            continue;
        }
        match rest.find('}').map(|j| (&rest[1..j], j)).and_then(|(name, j)| values.iter().find(|(k, _)| *k == name).map(|(_, v)| (v, j))) {
            Some((v, j)) => {
                out.push_str(v);
                rest = &rest[j + 1..];
            }
            None => {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    base::strip(&out).to_string()
}

pub fn rules(rgraph: &str, graph: &str, question: Option<&str>, prefix: &str) -> String {
    render_template(RULES, rgraph, graph, question, prefix)
}

pub fn rules_compact(rgraph: &str, graph: &str, question: Option<&str>, prefix: &str) -> String {
    render_template(RULES_COMPACT, rgraph, graph, question, prefix)
}

const MIN_FOCUS_SCOPE: i64 = 500;
const MIN_EARLIER_SCOPE: i64 = 1200;

/// A bounded reading of the same branch for startup, recovery and both visual skills.
pub fn continuity(g: &Graph, id: &str) -> Vec<String> {
    let Some(q) = g.get(id) else { return Vec::new() };
    let mut records = g.under(id);
    records.sort_by(|a,b| (b.latest_date(),b.latest_ts(),b.line).cmp(&(a.latest_date(),a.latest_ts(),a.line)));
    let mut rows = Vec::new();
    let decision = |d: &Record, tag: &str| format!("{tag} {} {} · {} — {}", d.at, d.id, d.text,
        d.why.as_deref().unwrap_or("이유 미기록"));
    if let Some(d) = records.iter().find(|d| d.kind=="Decision" && d.status=="made" && d.by.as_deref()==Some("user")) {
        rows.push(decision(d, "사용자 결정"));
    }
    rows.push(format!("현재 질문 · {}", cut(&q.text,60)));
    let waiting = g.unreviewed_direct_outcomes(q);
    if let Some((w,i,o)) = waiting.first() {
        rows.push(format!("검토 대기 {}건 · {} {}", waiting.len(), o.qualified_ref(&w.id,*i),cut(&o.text,60)));
    }
    let work = ["running","planned","done"].into_iter().find_map(|status|
        records.iter().find(|r| r.kind=="Work" && r.status==status));
    if let Some(w) = work {
        rows.push(format!("{} {} 판정 · {}",w.status,w.id,w.expect.as_deref().unwrap_or("미기록")));
    }
    for dir in ["weakens","supports"] {
        if let Some((w,i,o)) = records.iter().filter(|w| w.kind=="Work").flat_map(|w| w.outcomes.iter().enumerate().map(move |(i,o)| (*w,i,o)))
            .filter(|(_,_,o)| o.bears.iter().any(|b| b.dir==dir))
            .max_by_key(|(w,i,o)| (&o.at,&o.ts,w.line,*i)) {
            let claim = o.bears.iter().find(|b| b.dir==dir).unwrap();
            rows.push(format!("{} {dir} {} · {}",o.qualified_ref(&w.id,i),claim.claim,cut(&o.text,65)));
        }
    }
    if let Some((r,old)) = std::iter::once(q).chain(records.iter().copied()).find_map(|r| r.replaces.first().map(|x|(r,x))) {
        rows.push(format!("교체 {} → {} · {}",old.id,r.id,cut(old.why.as_deref().unwrap_or("이유 미기록"),65)));
    }
    if let Some(w) = work {
        rows.push(format!("{} 이유 · {}",w.id,cut(w.need.as_deref().unwrap_or("미기록"),65)));
        if let Some(prev) = w.uses.first().and_then(|id| g.get(id)) {
            rows.push(format!("선행 근거 {} · {}",prev.id,cut(&prev.text,60)));
        }
    }
    if let Some(d) = records.iter().find(|d| d.kind=="Decision" && d.status=="pending") {
        rows.push(decision(d,"결정 대기"));
    }
    rows.push(stance(g,q,50));
    if let Some(root) = g.ancestors(id).first().filter(|r| r.id != id) {
        rows.push(format!("목표 · {}", cut(&root.text,60)));
    }
    rows
}

pub fn recovery(g: &Graph, id: &str, budget: usize) -> String {
    let rows = continuity(g,id);
    let limit = budget.min(1500);
    if rows.join("\n").len() <= limit { return rows.join("\n"); }
    let mut out = format!("일부 생략 · 판단 전 rgraph scope {id} 및 필요한 show로 원문 확인");
    if out.len()>limit { return String::new(); }
    for row in rows {
        if out.len()+1+row.len() <= limit {
            out.push('\n');
            out.push_str(&row);
        }
    }
    out
}

pub fn mode_context(g: &Graph, rgraph: &str, prefix: &str, questions: &[String], others: &[String], budget: usize) -> String {
    let head = rules_compact(rgraph, &g.path, questions.first().map(String::as_str), prefix);
    if size(&head) >= budget {
        let bytes = head.as_bytes();
        let end = budget.min(bytes.len());
        return match std::str::from_utf8(&bytes[..end]) {
            Ok(s) => s.to_string(),
            Err(e) => head[..e.valid_up_to()].to_string(),
        };
    }
    let mut room = budget as i64 - size(&head) as i64 - 2;
    let all_qs: Vec<&String> = questions.iter().filter(|q| g.get(q).is_some_and(|r| r.kind == "Question")).collect();
    let mut parts = vec![head];

    if all_qs.is_empty() {
        parts.push(branch_choice(g, others, room.max(0) as usize));
        return parts.join("\n\n");
    }
    // Leave the focused scope enough space for results, decisions and active works.
    // In crowded sessions those sections already supply most of the summary.
    let reserve = (room - 1300).clamp(800, 3500);
    let summary = recovery(g, all_qs[0], (room - reserve).max(0) as usize);
    if !summary.is_empty() {
        room -= size(&summary) as i64 + 2;
        parts.push(summary);
    }
    let map = outline(g, SIDE_MAP_BUDGET, MapView::Questions);
    if size(&map) as i64 + 2 + 3000 <= room {
        room -= size(&map) as i64 + 2;
        parts.push(map);
    }

    let other_block = (!others.is_empty()).then(|| peers_block(others));
    let reserve_other = other_block
        .as_deref()
        .map_or(0, |b| if room - size(b) as i64 >= 1200 { size(b) as i64 + 2 } else { 0 });
    let rest_note = |shown: usize| {
        let ids: Vec<String> = all_qs[shown..].iter().take(5).map(|q| q.to_string()).collect();
        let more = all_qs.len() - shown - ids.len();
        let more = if more > 0 { format!(" 외 {more}개") } else { String::new() };
        format!("이 대화가 다룬 다른 질문: {}{more} — rgraph scope <질문>", named(&ids))
    };
    let reserve_note = if all_qs.len() > 1 { size(&rest_note(1)) as i64 + 2 } else { 0 };
    room -= reserve_other + reserve_note;

    let mut shown = 0usize;
    for qid in all_qs.iter().take(3) {
        if room < if shown == 0 { MIN_FOCUS_SCOPE } else { MIN_EARLIER_SCOPE } {
            break;
        }
        let Ok((text, _)) = scope(g, qid, Some((room - 2) as usize)) else { break };
        if size(&text) as i64 + 2 > room {
            break;
        }
        room -= size(&text) as i64 + 2;
        parts.push(text);
        shown += 1;
    }
    room += reserve_note;
    if all_qs.len() > shown {
        let note = rest_note(shown);
        if room >= size(&note) as i64 + 2 {
            room -= size(&note) as i64 + 2;
            parts.push(note);
        }
    }
    if reserve_other > 0 {
        if let Some(ob) = other_block {
            if room + reserve_other >= size(&ob) as i64 + 2 {
                parts.push(ob);
            }
        }
    }
    parts.join("\n\n")
}
