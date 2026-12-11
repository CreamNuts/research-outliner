//! What the agent reads: outline, scope, show and the mode context.
//!
//! Each renderer keeps to a byte budget and says what it left out, with the command that
//! shows it. Record text is quoted as written; the framing is Korean.

use crate::base::{self, Error, Result};
use crate::graph::{self, Dated, Graph, Outcome, Record, KINDS, SHOWS_DIRECTIONS};
use indexmap::IndexSet;
use std::collections::{HashMap, HashSet};

pub const OUTLINE_BUDGET: usize = 4096;
pub const SCOPE_BUDGET: usize = 10240;
pub const ON_SCOPE_BUDGET: usize = 6144;
pub const ON_BRIEF_BUDGET: usize = 4096;
/// Combined stdout cap for `rgraph on` and `rgraph brief` so shell tools never mid-truncate them.
pub const ON_BUDGET: usize = 9000;
/// Bytes of context a hook injects (fits both Claude Code's 10,000-char inline cap and Codex's
/// 2,500-token / 10,000-byte cap).
pub const HOOK_BUDGET: usize = 9000;

const RULES: &str = include_str!("../rules.md");
const RULES_COMPACT: &str = include_str!("../rules_compact.md");

pub fn size(text: &str) -> usize {
    text.len()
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
        Some(Dated { at, text }) => {
            let stale = if g.effective_stale_date(q).is_some() { " [낡음]" } else { "" };
            format!("{at} 입장{stale}: {}", first_sentence(text, 120))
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
                Some(Dated { at, text }) => format!("{at} 입장: {}", first_sentence(text, 70)),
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
}

impl Section {
    fn new(title: &'static str, items: Vec<String>, priority: u8, keep: usize, note: &str) -> Section {
        Section { title, items, priority, keep, dropped: 0, note: note.to_string() }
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
        s.items.pop();
        s.dropped += 1;
        text = render(sections);
    }
    // Pass 1.5: before draining any protected section to zero, fairly trim sections with `keep > 1`
    // down to 1 item (lowest priority first) so core sections keep at least one live row each.
    while size(&text) > budget {
        let Some(s) = sections.iter_mut().filter(|s| s.items.len() > 1).min_by_key(|s| s.priority) else { break };
        s.items.pop();
        s.dropped += 1;
        text = render(sections);
    }
    // Pass 2: if 1-item floors still exceed a tight budget, drain lowest-priority sections down to
    // 0 (folding them into the compact `생략됨:` footer) before ever byte-cutting mid-row.
    while size(&text) > budget {
        let Some(s) = sections.iter_mut().filter(|s| !s.items.is_empty()).min_by_key(|s| s.priority) else { break };
        s.items.pop();
        s.dropped += 1;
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
        let max_kept = budget.saturating_sub(size(&suffix));
        let bytes = text.as_bytes();
        let end = max_kept.min(bytes.len());
        let kept = match std::str::from_utf8(&bytes[..end]) {
            Ok(s) => s,
            Err(e) => &text[..e.valid_up_to()],
        };
        text = format!("{kept}{suffix}");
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

/// Returns up to `limit` deduplicated `ref` entries (all distinct refs when `limit` is `None`),
/// plus the exact count of omitted distinct refs.
fn collect_refs(works: &[&Record], limit: Option<usize>) -> (Vec<String>, usize) {
    let mut ordered: Vec<&Record> = works.iter().copied().filter(|w| !w.refs.is_empty()).collect();
    ordered.sort_by(|a, b| {
        (a.status != "running", std::cmp::Reverse(a.latest_date()), std::cmp::Reverse(a.line))
            .cmp(&(b.status != "running", std::cmp::Reverse(b.latest_date()), std::cmp::Reverse(b.line)))
    });
    let mut seen: IndexSet<&str> = IndexSet::new();
    let mut out = Vec::new();
    let mut omitted = 0usize;
    for w in ordered {
        for p in &w.refs {
            let trimmed = base::strip(p);
            if !trimmed.is_empty() && seen.insert(trimmed) {
                if limit.is_none_or(|cap| out.len() < cap) {
                    out.push(format!("- `{trimmed}` ({})", label(w)));
                } else {
                    omitted += 1;
                }
            }
        }
    }
    (out, omitted)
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
        head.push(format!("현재 입장 ({}): {}", cur.at, cur.text));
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
        xs.sort_by(|a, b| (b.at.as_str(), b.line).cmp(&(a.at.as_str(), a.line)));
        xs
    }
    fn newest_active(mut xs: Vec<&Record>) -> Vec<&Record> {
        xs.sort_by(|a, b| (b.latest_date(), b.line).cmp(&(a.latest_date(), a.line)));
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
    outcomes.sort_by(|a, b| (b.0.at.as_str(), b.1.line, b.2).cmp(&(a.0.at.as_str(), a.1.line, a.2)));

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
    let (key_refs, refs_omitted) = collect_refs(&works_all, if full { None } else { Some(5) });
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

/// Compact open-branch operational brief shown on `rgraph on` (when no target question is chosen),
/// on `rgraph brief`, and on hook recovery for unfocused sessions: active frontier spotlight,
/// peer sessions, pending user decisions, running/planned works, recent outcomes & decisions,
/// key `ref` files, and refuted claims across open branches.
pub fn project_brief(g: &Graph, others: &[String], budget: usize) -> String {
    fn newest_first(mut xs: Vec<&Record>) -> Vec<&Record> {
        xs.sort_by(|a, b| (b.latest_date(), b.line).cmp(&(a.latest_date(), a.line)));
        xs
    }
    let branch_of = |r: &Record| -> String {
        r.under
            .as_deref()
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
    outcomes.sort_by(|a, b| (b.0.at.as_str(), b.1.line, b.2).cmp(&(a.0.at.as_str(), a.1.line, a.2)));
    let (key_refs, refs_omitted) = collect_refs(&works_all, Some(5));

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
            head_lines.push(format!(
                "활성 최전선: {} — {} (`rgraph scope {}`)",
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
        .map(|(o, r, _)| {
            let bears: Vec<String> = o.bears.iter().map(|b| format!("{} `{}`", b.dir, b.claim)).collect();
            let b_str = if bears.is_empty() { String::new() } else { format!(" → {}", bears.join(", ")) };
            format!("- {} {} ({}): {}{b_str}", o.at, label(r), branch_of(r), first_sentence(&o.text, 110))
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
            format!("- {} ({}) {}{s_str}", label(c), branch_of(c), first_sentence(&c.text, 100))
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
            let s = support(g, &c.id);
            let s_str = if s.is_empty() { String::new() } else { format!(" ({s})") };
            format!("- {} [{}] {}{s_str}", label(c), c.status, first_sentence(&c.text, 100))
        })
        .collect();

    let frontier_cmd = frontier_top
        .map_or_else(|| "rgraph scope <질문>".to_string(), |top| format!("rgraph scope {}", top.id));

    let mut sections = [
        Section::new("함께 켜진 다른 대화", others.iter().take(4).cloned().collect(), 8, 2, "rgraph where"),
        Section::new("사용자 결정 대기", pending_items, 7, 2, "rgraph where"),
        Section::new("진행 중인 작업", running_items, 6, 2, "rgraph where"),
        Section::new("최근 결과", outcome_items, 4, 2, "rgraph where"),
        Section::new("최근 결정", decided_items, 4, 1, "rgraph where"),
        Section::new("핵심 참조 파일 (ref)", key_refs, 3, 1, &frontier_cmd),
        Section::new("기각된 주장 (재시도 주의)", refuted_items, 3, 1, &frontier_cmd),
        Section::new("계획된 작업", planned_items, 2, 0, "rgraph where"),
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

fn format_record(r: &Record, full: bool) -> String {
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
    for p in &r.positions[pos_skip..] {
        lines.push(format!("  - position: {} | {}", p.at, p.text));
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
        let bears: Vec<String> = o.bears.iter().map(|b| format!("{} `{}`", b.dir, b.claim)).collect();
        let b_str = if bears.is_empty() { String::new() } else { format!(" → {}", bears.join(", ")) };
        lines.push(format!("  - outcome #{num} [{h}]: {} | {}{b_str}", o.at, o.text));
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
        out.push(format_record(r, full));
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
