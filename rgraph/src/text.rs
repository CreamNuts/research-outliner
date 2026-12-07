//! What the agent reads: outline, scope, show and the mode context.
//!
//! Each renderer keeps to a byte budget and says what it left out, with the command that
//! shows it. Record text is quoted as written; the framing is Korean.

use crate::base::{self, Error, Result};
use crate::graph::{Dated, Graph, Outcome, Record, KINDS};
use indexmap::IndexSet;
use std::collections::{HashMap, HashSet};

pub const OUTLINE_BUDGET: usize = 4096;
pub const SCOPE_BUDGET: usize = 10240;
pub const ON_SCOPE_BUDGET: usize = 6144;
/// Bytes of context a hook injects (fits both Claude Code's 10,000-char inline cap and Codex's
/// 2,500-token / 10,000-byte cap).
pub const HOOK_BUDGET: usize = 9000;

const RULES: &str = include_str!("../rules.md");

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
            let stale = if g.stale_date(q).is_some() { " [낡음]" } else { "" };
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
        if self.items.is_empty() && self.dropped == 0 {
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

fn fit(head: &str, sections: &mut [Section], budget: Option<usize>) -> String {
    let render = |sections: &[Section]| {
        let mut parts = vec![head.to_string()];
        parts.extend(sections.iter().map(Section::render));
        parts.retain(|p| !p.is_empty());
        parts.join("\n\n")
    };
    let mut text = render(sections);
    let Some(budget) = budget else { return text };
    while size(&text) > budget {
        let Some(s) = sections.iter_mut().filter(|s| s.items.len() > s.keep).min_by_key(|s| s.priority) else { break };
        s.items.pop();
        s.dropped += 1;
        text = render(sections);
    }
    if size(&text) > budget {
        let bytes = text.as_bytes();
        let n = budget as i64 - 80;
        let end = if n >= 0 { (n as usize).min(bytes.len()) } else { bytes.len().saturating_sub(n.unsigned_abs() as usize) };
        let kept = match std::str::from_utf8(&bytes[..end]) {
            Ok(s) => s,
            Err(e) => &text[..e.valid_up_to()],
        };
        text = format!("{kept}\n… 예산을 넘어 여기서 자름 — --full로 전부 보세요");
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

fn work_item(r: &Record) -> String {
    let mut lines = vec![format!("- {} [{}] {}", label(r), dated_status(r), r.text)];
    if let Some(n) = r.need.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  need: {n}"));
    }
    if let Some(e) = r.expect.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  expect: {e}"));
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
        if let Some(latest) = g.stale_date(q) {
            head.push(format!("입장 이후의 새 결과 있음 (최신 {latest}) — position 갱신 필요"));
        }
    } else {
        head.push("현재 입장: 없음".to_string());
    }
    if !q.uses.is_empty() {
        let listed = q.uses.iter().map(|u| format!("`{u}`")).collect::<Vec<_>>().join(", ");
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
    let of = |kind: &str, pred: &dyn Fn(&Record) -> bool| -> Vec<&Record> {
        rs.iter().copied().filter(|r| r.kind == kind && pred(r)).collect()
    };
    let pending = of("Decision", &|r| r.status == "pending");
    let decided = newest_first(of("Decision", &|r| r.status != "pending"));
    let running = newest_first(of("Work", &|r| r.status == "running"));
    let planned = newest_first(of("Work", &|r| r.status == "planned"));
    let claims = newest_first(of("Claim", &|r| r.live() && !g.replaced_by.contains_key(&r.id)));
    let mut outcomes: Vec<(&Outcome, &Record)> =
        rs.iter().filter(|r| r.kind == "Work").flat_map(|r| r.outcomes.iter().map(move |o| (o, *r))).collect();
    outcomes.sort_by(|a, b| (b.0.at.as_str(), b.1.line).cmp(&(a.0.at.as_str(), a.1.line)));

    let child = |c: &Record| -> String {
        let n = counts(g, &c.id);
        format!("- {} [{}] {}{}", label(c), c.status, stance(g, c, 100), if n.is_empty() { String::new() } else { format!(" · {n}") })
    };
    let claim = |c: &Record| -> String {
        let s = support(g, &c.id);
        let used = g.used_by(&c.id);
        let u = if used.is_empty() { String::new() } else { format!(" · 참조됨 {}", used.len()) };
        format!("- {} [{}] {}{}{u}", label(c), c.status, c.text, if s.is_empty() { String::new() } else { format!(" ({s})") })
    };
    let outcome_item = |(o, r): &(&Outcome, &Record)| -> String {
        let listed: Vec<String> = o.bears.iter().map(|b| format!("{} `{}`", b.dir, b.claim)).collect();
        let ev = if o.shows.is_empty() { String::new() } else { format!(" [근거 {}]", o.shows.len()) };
        format!("- {} {}: {}{}{ev}", o.at, label(r), o.text,
                if listed.is_empty() { String::new() } else { format!(" → {}", listed.join(", ")) })
    };
    let decision = |d: &Record| -> String {
        let mut extra = Vec::new();
        if let Some(w) = d.why.as_deref().filter(|s| !s.is_empty()) {
            extra.push(format!("why: {w}"));
        }
        if let Some(b) = d.by.as_deref().filter(|s| !s.is_empty()) {
            extra.push(format!("by: {b}"));
        }
        if !d.on.is_empty() {
            let ons = d.on.iter().map(|i| format!("`{i}`")).collect::<Vec<_>>().join(", ");
            extra.push(format!("on: {ons}"));
        }
        format!("- {} [{}] {}{}", label(d), dated_status(d), d.text,
                if extra.is_empty() { String::new() } else { format!(" — {}", extra.join("; ")) })
    };

    let full = budget.is_none();
    let shown_outcomes = if full { &outcomes[..] } else { &outcomes[..outcomes.len().min(10)] };
    let shown_decided = if full { &decided[..] } else { &decided[..decided.len().min(5)] };
    let mut sections = [
        Section::new("사용자 결정 대기", pending.iter().map(|d| decision(d)).collect(), 7, 3, &more),
        Section::new("하위 질문", g.children(&q.id).into_iter().map(child).collect(), 5, 3, &more),
        Section::new("진행 중인 작업", running.iter().map(|r| work_item(r)).collect(), 6, 2, &more),
        Section::new("계획된 작업", planned.iter().map(|r| work_item(r)).collect(), 3, 0, &more),
        Section::new("살아 있는 주장", claims.iter().map(|c| claim(c)).collect(), 2, 0, &more),
        Section::new("최근 결과", shown_outcomes.iter().map(outcome_item).collect(), 4, 0, &more),
        Section::new("최근 결정", shown_decided.iter().map(|d| decision(d)).collect(), 1, 0, &more),
    ];
    if !full {
        sections[5].dropped = outcomes.len().saturating_sub(10);
        sections[6].dropped = decided.len().saturating_sub(5);
    }
    let text = fit(&head.join("\n"), &mut sections, budget);
    Ok((text, vec![q.id.clone()]))
}

// --- show -----------------------------------------------------------------------------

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
    for p in &r.positions {
        lines.push(format!("  - position: {} | {}", p.at, p.text));
    }
    if let Some(n) = &r.need {
        lines.push(format!("  - need: {n}"));
    }
    if let Some(e) = &r.expect {
        lines.push(format!("  - expect: {e}"));
    }
    for (idx, o) in r.outcomes.iter().enumerate() {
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
        let mut linked: IndexSet<&str> = IndexSet::new();
        for id in r.under.iter().map(String::as_str)
            .chain(r.replaces.iter().map(|x| x.id.as_str()))
            .chain(r.uses.iter().map(String::as_str))
            .chain(r.on.iter().map(String::as_str))
            .chain(r.outcomes.iter().flat_map(|o| o.bears.iter().map(|b| b.claim.as_str())))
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

pub fn rules(rgraph: &str, graph: &str, question: Option<&str>, prefix: &str) -> String {
    let question_text = question.map_or("지정 없음".to_string(), |q| format!("`{q}`"));
    let values = [("rgraph", rgraph.to_string()), ("graph", graph.to_string()), ("question", question_text),
                  ("question_id", question.unwrap_or("question-id").to_string()), ("prefix", prefix.to_string()),
                  ("today", base::today())];
    let mut out = String::new();
    let mut rest = RULES;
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

pub fn mode_context(g: &Graph, rgraph: &str, prefix: &str, questions: &[String], budget: usize) -> String {
    let head = rules(rgraph, &g.path, questions.first().map(String::as_str), prefix);
    let mut room = budget as i64 - size(&head) as i64 - 4;
    let ol = outline(g, (OUTLINE_BUDGET as i64).min(600.max(room.div_euclid(2))) as usize);
    room -= size(&ol) as i64 + 2;
    let mut parts = vec![head, ol];
    let all_qs: Vec<&String> = questions.iter().filter(|q| g.get(q).is_some_and(|r| r.kind == "Question")).collect();
    let qs = &all_qs[..all_qs.len().min(3)];
    let mut shown = 0usize;
    for (i, qid) in qs.iter().enumerate() {
        let share = room.div_euclid((qs.len() - i) as i64);
        if share < 400 {
            break;
        }
        if let Ok((text, _)) = scope(g, qid, Some((share - 2) as usize)) {
            room -= size(&text) as i64 + 2;
            parts.push(text);
            shown += 1;
        }
    }
    if all_qs.len() > shown {
        parts.push(format!("… 이 대화가 다룬 질문 {}개의 범위 생략 — rgraph scope <질문>", all_qs.len() - shown));
    }
    parts.join("\n\n")
}
