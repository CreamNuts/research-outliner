//! What the agent reads: outline, scope, show and the mode context.
//!
//! Each renderer keeps to a byte budget and says what it left out, with the command that
//! shows it. Record text is quoted as written; the framing is Korean.

use crate::base::{self, Error, Result};
use crate::check;
use crate::graph::{self, Graph, Outcome, Record, KINDS, SHOWS_DIRECTIONS};
use indexmap::IndexSet;
use std::collections::{HashMap, HashSet};

pub const OUTLINE_BUDGET: usize = 4096;
/// Default `rgraph scope` cap — safely below Antigravity's ~9.8 KB shell stdout truncation limit.
pub const SCOPE_BUDGET: usize = 8800;
pub const ON_SCOPE_BUDGET: usize = 6144;
pub const ON_BRIEF_BUDGET: usize = 4096;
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
        "⚠ 그래프 구조 오류({})로 판단 브리핑을 중단합니다 — 먼저 `rgraph check`로 확인하고 복구하세요.",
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

pub fn outline(g: &Graph, budget: usize) -> String {
    let total: Vec<String> = KINDS
        .iter()
        .map(|k| format!("{} {}", k.name, g.records.values().filter(|r| r.kind == k.name).count()))
        .collect();
    let head = [format!("그래프 {} — {}", g.path, total.join(" · ")),
                "질문 지도 (제목/id [상태] 현재 입장 · 이 질문 아래의 살아 있는 주장, 진행·계획 작업, 결정 대기):".to_string()];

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

    let render = |included: &HashSet<&str>| -> String {
        let mut out: Vec<String> = head.to_vec();
        fn walk<'a>(g: &'a Graph, q: &'a Record, included: &HashSet<&str>, depth: &HashMap<&str, usize>,
                    line: &dyn Fn(&Record) -> String, out: &mut Vec<String>) {
            out.push(line(q));
            let kids: Vec<&Record> = g.children(&q.id).into_iter().filter(|c| depth.contains_key(c.id.as_str())).collect();
            for c in &kids {
                if included.contains(c.id.as_str()) {
                    walk(g, c, included, depth, line, out);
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
                out.push(format!("{}… 하위 질문 {dropped}개 생략 — rgraph scope {}{open_hint}",
                                 "  ".repeat(depth[q.id.as_str()] + 1), q.id));
            }
        }
        let roots = g.roots();
        for r in &roots {
            if included.contains(r.id.as_str()) {
                walk(g, r, included, &depth, &line, &mut out);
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
    render(&included)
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

fn work_item(r: &Record, compact: bool) -> String {
    let body = if compact { cut(&r.text, 120) } else { r.text.clone() };
    let mut lines = vec![format!("- {} [{}] {body}", label(r), dated_status(r))];
    if let Some(n) = r.need.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  need: {}", if compact { cut(n, 90) } else { n.to_string() }));
    }
    if let Some(e) = r.expect.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  expect: {}", if compact { cut(e, 90) } else { e.to_string() }));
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
    if let Some(parent) = q.under.as_deref().and_then(|u| g.get(u)) {
        head.push(format!("상위: {} {}", label(parent), cut(&parent.text, 100)));
    }
    if let Some(cur) = q.position() {
        let rev = cur.reviewed_at.as_deref().map_or(String::new(), |ra| format!(" · 확인 {ra}"));
        head.push(format!("현재 입장 ({}{rev}): {}", cur.at, cur.text));
        if q.positions.len() > 1 {
            head.push(format!("이전 입장 {}개 — rgraph show {}", q.positions.len() - 1, q.id));
        }
        if let Some(latest) = g.effective_stale_date(q) {
            head.push(format!("입장 이후의 새 결과 있음 (최신 {latest}) — position 갱신 필요"));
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

    let more = format!("rgraph scope {} --full", q.id);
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
    let decided = newest_first(of("Decision", &|r| r.status != "pending"));
    let running = newest_active(of("Work", &|r| r.status == "running"));
    let planned = newest_first(of("Work", &|r| r.status == "planned"));
    let works_all: Vec<&Record> = rs.iter().copied().filter(|r| r.kind == "Work").collect();
    let claims = newest_first(of("Claim", &|r| r.live() && !g.replaced_by.contains_key(&r.id)));
    let refuted = newest_first(of("Claim", &|r| r.status == "refuted" && !g.replaced_by.contains_key(&r.id)));
    let mut outcomes: Vec<(&Outcome, &Record, usize)> = works_all
        .iter()
        .flat_map(|r| r.outcomes.iter().enumerate().map(move |(idx, o)| (o, *r, idx)))
        .collect();
    outcomes.sort_by(|a, b| {
        (b.0.at.as_str(), b.0.ts.as_deref().unwrap_or(""), b.1.line, b.2)
            .cmp(&(a.0.at.as_str(), a.0.ts.as_deref().unwrap_or(""), a.1.line, a.2))
    });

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
        format!("- {} [{}] {body}{}{u}", label(c), c.status, if s.is_empty() { String::new() } else { format!(" ({s})") })
    };
    let outcome_item = |(o, r, _): &(&Outcome, &Record, usize)| -> String {
        let listed: Vec<String> = o.bears.iter().map(|b| format!("{} `{}`", b.dir, b.claim)).collect();
        let ev = if o.shows.is_empty() { String::new() } else { format!(" [근거 {}]", o.shows.len()) };
        let body = if compact { cut(&o.text, 120) } else { o.text.clone() };
        format!("- {} {}: {body}{}{ev}", o.at, label(r),
                if listed.is_empty() { String::new() } else { format!(" → {}", listed.join(", ")) })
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
    let shown_outcomes = if full { &outcomes[..] } else { &outcomes[..outcomes.len().min(8)] };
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
        Section::new("사용자 결정 대기", pending_items, 7, 2, &more),
        Section::new("하위 질문", g.children(&q.id).into_iter().map(child).collect(), 5, 2, &more),
        Section::new("진행 중인 작업", running_items, 6, 2, &more),
        Section::new("계획된 작업", shown_planned.iter().map(|r| work_item(r, compact)).collect(), 2, 0, &more),
        Section::new("최근 결과", shown_outcomes.iter().map(outcome_item).collect(), 4, 2, &more),
        Section::new("최근 결정", shown_decided.iter().map(|d| decision(d)).collect(), 4, 2, &more),
        Section::new("기각된 주장 (재시도 주의)", shown_refuted.iter().map(|c| claim(c)).collect(), 3, 1, &more),
        Section::new("살아 있는 주장", shown_claims.iter().map(|c| claim(c)).collect(), 3, 2, &more),
        Section::new("핵심 참조 파일 (ref)", key_refs, 2, 1, &more),
    ];
    if !full {
        sections[0].dropped = sub_pending.len().saturating_sub(5);
        sections[2].dropped = running.len().saturating_sub(6) + sub_running.len().saturating_sub(5);
        sections[3].dropped = planned.len().saturating_sub(6);
        sections[4].dropped = outcomes.len().saturating_sub(8);
        sections[5].dropped = decided.len().saturating_sub(5);
        sections[6].dropped = refuted.len().saturating_sub(5);
        sections[7].dropped = claims.len().saturating_sub(8);
        sections[8].dropped = refs_omitted;
    }
    let text = fit(&head.join("\n"), &mut sections, budget, &more);
    Ok((text, vec![q.id.clone()]))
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

/// Decision-oriented research briefing for one Question (`rgraph brief <question>`): separates
/// recorded Claim status from evidence counts & outcome citations, surfaces unreviewed outcomes,
/// highlights falsified/refuted approaches, next `expect` gates, and pending Decisions.
pub fn decision_brief(g: &Graph, qid: &str, budget: usize) -> Result<String> {
    let q = g.get(qid).ok_or_else(|| Error::value(format!("'{qid}'")))?;
    if q.kind != "Question" {
        return Err(Error::value(format!("`{}`는 {}입니다 (`rgraph show {}`).", q.id, q.kind, q.id)));
    }
    let rs = g.under(&q.id);
    let mut head = vec![format!("## 질문 {} [{}] {}", label(q), q.status, q.text)];
    if let Some(parent) = q.under.as_deref().and_then(|u| g.get(u)) {
        head.push(format!("상위: {} {}", label(parent), cut(&parent.text, 90)));
    }
    let direct_latest = g.direct_latest_outcome_date(&q.id);
    let unreviewed = g.unreviewed_direct_outcomes(q);
    if let Some(cur) = q.position() {
        let rev = cur.reviewed_at.as_deref().map_or(String::new(), |ra| format!(" · 확인 {ra}"));
        head.push(format!("현재 입장 ({}{rev}): {}", cur.at, cur.text));
        let mut meta = Vec::new();
        if let Some(d) = direct_latest.as_deref() {
            let same_day_unknown = d == cur.at.as_str()
                && (cur.ts.is_none()
                    || rs.iter().filter(|r| r.kind == "Work").flat_map(|r| &r.outcomes).any(|o| o.at == d && o.ts.is_none()));
            let note = if same_day_unknown { " (같은 날 선후 미확정)" } else { "" };
            meta.push(format!("최신 직접 결과 {d}{note}"));
        }
        if let Some(stale) = g.effective_stale(q) {
            let kind = if stale.is_direct() { "직접 결과 낡음" } else { "하위 분기 낡음" };
            meta.push(format!("{kind}({})", stale.date()));
        }
        if !unreviewed.is_empty() {
            meta.push(format!(
                "검토 대기 {}건 (`rgraph position {} --hold` 또는 갱신)",
                unreviewed.len(),
                q.id
            ));
        }
        if !meta.is_empty() {
            head.push(format!("검토 상태: {}", meta.join(" · ")));
        }
    } else {
        head.push("현재 입장: 미기록 (`rgraph position` 필요)".to_string());
    }

    fn newest_first(mut xs: Vec<&Record>) -> Vec<&Record> {
        xs.sort_by(|a, b| (b.latest_date(), b.latest_ts(), b.line).cmp(&(a.latest_date(), a.latest_ts(), a.line)));
        xs
    }
    let pending = newest_first(rs.iter().copied().filter(|r| r.kind == "Decision" && r.status == "pending").collect());
    let decided = newest_first(rs.iter().copied().filter(|r| r.kind == "Decision" && r.status == "made").collect());
    let running = newest_first(rs.iter().copied().filter(|r| r.kind == "Work" && r.status == "running").collect());
    let planned = newest_first(rs.iter().copied().filter(|r| r.kind == "Work" && r.status == "planned").collect());
    let works_all: Vec<&Record> = rs.iter().copied().filter(|r| r.kind == "Work").collect();
    let claims = newest_first(
        rs.iter()
            .copied()
            .filter(|r| r.kind == "Claim" && r.live() && !g.replaced_by.contains_key(&r.id))
            .collect(),
    );
    let refuted = newest_first(
        rs.iter()
            .copied()
            .filter(|r| r.kind == "Claim" && r.status == "refuted" && !g.replaced_by.contains_key(&r.id))
            .collect(),
    );

    let unreviewed_items: Vec<String> = unreviewed
        .iter()
        .take(5)
        .map(|(w, idx, o)| {
            let qref = o.qualified_ref(&w.id, *idx);
            let bears: Vec<String> = o.bears.iter().map(|b| format!("{} `{}`", b.dir, b.claim)).collect();
            let b_str = if bears.is_empty() { String::new() } else { format!(" → {}", bears.join(", ")) };
            format!("- {} `{qref}` {}: {}{b_str}", o.at, label(w), first_sentence(&o.text, 110))
        })
        .collect();

    let pending_items: Vec<String> = pending
        .iter()
        .take(5)
        .map(|d| {
            let on = if d.on.is_empty() {
                String::new()
            } else {
                format!(" — on: {}", d.on.iter().map(|i| format!("`{i}`")).collect::<Vec<_>>().join(", "))
            };
            format!("- {} [{}] {}{on}", label(d), dated_status(d), cut(&d.text, 110))
        })
        .collect();

    let claim_items: Vec<String> = claims
        .iter()
        .take(7)
        .map(|c| {
            let (sup, wk) = g.supports_weakens(&c.id);
            let ev_counts = format!("지지 {sup} · 반박 {wk}");
            let src = format_evidence_sources(g, &c.id);
            format!("- {} [상태: {} | 근거: {ev_counts}] {}{src}", label(c), c.status, cut(&c.text, 100))
        })
        .collect();

    let refuted_items: Vec<String> = refuted
        .iter()
        .take(4)
        .map(|c| {
            let src = format_evidence_sources(g, &c.id);
            format!("- {} [refuted] {}{src}", label(c), cut(&c.text, 100))
        })
        .collect();

    let gate_items: Vec<String> = running
        .iter()
        .chain(planned.iter())
        .take(6)
        .map(|w| {
            let exp = w
                .expect
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|e| format!("expect: {}", cut(e, 95)))
                .unwrap_or_else(|| "expect: 미기록".to_string());
            let need = w
                .need
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|n| format!(" · need: {}", cut(n, 70)))
                .unwrap_or_default();
            format!("- {} [{}] {}{need}\n  {exp}", label(w), dated_status(w), cut(&w.text, 90))
        })
        .collect();

    let decided_items: Vec<String> = decided
        .iter()
        .take(4)
        .map(|d| {
            let why = d
                .why
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|w| format!(" — {}", first_sentence(w, 85)))
                .unwrap_or_default();
            format!("- {} [{}] {}{why}", label(d), dated_status(d), cut(&d.text, 90))
        })
        .collect();

    let (key_refs, _, refs_omitted, _) = collect_refs(g, &works_all, Some(5));
    let scope_cmd = format!("rgraph scope {} --full", q.id);
    let find_cmd = format!("rgraph find --under {}", q.id);

    let mut sections = [
        Section::new("검토 대기 결과", unreviewed_items, 8, 2, &scope_cmd),
        Section::new("미결 결정 (사용자 대기)", pending_items, 7, 2, &scope_cmd),
        Section::new("핵심 근거 (판단 상태와 지지·반박 분리)", claim_items, 6, 2, &find_cmd),
        Section::new("기각된 접근 (재시도 주의)", refuted_items, 5, 1, &find_cmd),
        Section::new("다음 판단 기준 (진행·계획 작업)", gate_items, 5, 2, &scope_cmd),
        Section::new("최근 결정", decided_items, 3, 1, &scope_cmd),
        Section::new("핵심 참조 파일 (ref)", key_refs, 2, 1, &scope_cmd),
    ];
    sections[0].dropped = unreviewed.len().saturating_sub(5);
    sections[1].dropped = pending.len().saturating_sub(5);
    sections[2].dropped = claims.len().saturating_sub(7);
    sections[3].dropped = refuted.len().saturating_sub(4);
    sections[4].dropped = (running.len() + planned.len()).saturating_sub(6);
    sections[5].dropped = decided.len().saturating_sub(4);
    sections[6].dropped = refs_omitted;
    Ok(fit(&head.join("\n"), &mut sections, Some(budget), &scope_cmd))
}

/// Picks an accurate follow-up command for omitted items across branches (never pointing at an
/// unrelated frontier branch when omitted items live elsewhere).
fn branch_followup(omitted_branches: &[String], multi_cmd: &str) -> String {
    match omitted_branches {
        [single] => format!("rgraph scope {single}"),
        _ => multi_cmd.to_string(),
    }
}

/// Compact open-branch operational brief shown on `rgraph on` (when no target question is chosen),
/// on `rgraph brief`, and on hook recovery for unfocused sessions: active frontier spotlight,
/// peer sessions, pending user decisions, running/planned works, recent outcomes & decisions,
/// key `ref` files, and refuted claims across open branches.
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

pub fn mode_context(g: &Graph, rgraph: &str, prefix: &str, questions: &[String], others: &[String], budget: usize) -> String {
    // Use compact rules inside hook re-injection (`HOOK_BUDGET = 9,000 B`) so ~7 KB remains for
    // real project context (outline + primary focus scope or active-frontier project brief).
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

    let ol_cap = if all_qs.is_empty() {
        (OUTLINE_BUDGET as i64).min((room / 2).max(0))
    } else {
        2600i64.min((room * 2 / 5).max(0))
    };
    if ol_cap >= 400 {
        let ol = outline(g, ol_cap as usize);
        if size(&ol) as i64 + 2 <= room {
            room -= size(&ol) as i64 + 2;
            parts.push(ol);
        }
    }

    if all_qs.is_empty() {
        if room >= 500 {
            let brief = project_brief(g, others, (room - 2) as usize);
            if !brief.is_empty() && size(&brief) as i64 + 2 <= room {
                parts.push(brief);
            }
        }
        return parts.join("\n\n");
    }

    let other_block = (!others.is_empty()).then(|| {
        let mut lines: Vec<String> = others.iter().take(3).cloned().collect();
        let extra = others.len().saturating_sub(3);
        if extra > 0 {
            lines.push(format!("… {extra}개 더 — rgraph where"));
        }
        format!("### 함께 켜진 다른 대화\n{}", lines.join("\n"))
    });
    let reserve_other = other_block
        .as_deref()
        .map_or(0, |b| if room - size(b) as i64 >= 1200 { size(b) as i64 + 2 } else { 0 });
    let reserve_note: i64 = if all_qs.len() > 1 { 110 } else { 0 };
    room -= reserve_other + reserve_note;

    const MIN_SECONDARY_SCOPE: i64 = 1200;
    let qs = &all_qs[..all_qs.len().min(3)];
    let mut shown = 0usize;
    for (i, qid) in qs.iter().enumerate() {
        let remaining = (qs.len() - i) as i64;
        let share = if remaining == 1 {
            room
        } else if i == 0 {
            // Give primary focus priority; only leave budget for secondary scopes if each gets >= 1,200 B.
            let sec_need = (remaining - 1) * MIN_SECONDARY_SCOPE;
            if room >= 2400 + sec_need {
                (room * 2 / 3).max(2400).min(room - sec_need)
            } else if room >= 2400 + MIN_SECONDARY_SCOPE {
                (room - MIN_SECONDARY_SCOPE).max(2400)
            } else {
                room
            }
        } else {
            room.div_euclid(remaining)
        };
        let min_needed = if i == 0 { 500 } else { MIN_SECONDARY_SCOPE };
        if share < min_needed {
            break;
        }
        if let Ok((text, _)) = scope(g, qid, Some((share - 2) as usize)) {
            if size(&text) as i64 + 2 <= room {
                room -= size(&text) as i64 + 2;
                parts.push(text);
                shown += 1;
            }
        }
    }
    room += reserve_note;
    if all_qs.len() > shown {
        let note = format!("… 이 대화가 다룬 질문 {}개의 범위 생략 — rgraph scope <질문>", all_qs.len() - shown);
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
