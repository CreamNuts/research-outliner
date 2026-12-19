//! Deterministic search & filter across `graph.jsonl` (`rgraph find` and MCP `rgraph_find`).
//! Replaces ad-hoc Python/grep parsing of raw JSONL for reviewers and autonomous agents.
//! Pages with `offset` + `limit` over a total order; `graph_hash` (JSON) is the fingerprint of the
//! bytes searched, so a caller can tell when the graph changed between pages.

use crate::base::{self, Error, Result};
use crate::graph::{self, Graph, Record};
use crate::text::{clamp_utf8, cut, first_sentence, label, size, ON_BUDGET};
use serde_json::{json, Map, Value};
use std::collections::HashSet;

pub const DEFAULT_LIMIT: usize = 20;
pub const MAX_LIMIT: usize = 200;

#[derive(Clone, Debug, Default)]
pub struct FindOpts {
    pub query: String,
    pub kinds: Vec<String>,
    pub statuses: Vec<String>,
    pub under: Option<String>,
    pub ref_substr: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
    /// 0 means `DEFAULT_LIMIT`; above `MAX_LIMIT` is an error, never a silent clamp, so a caller
    /// paging with `offset += limit` cannot skip records.
    pub limit: usize,
    /// Results to skip before the page (stable: the ranking ends on the unique graph line).
    pub offset: usize,
}

pub struct Hit<'a> {
    pub record: &'a Record,
    pub snippet: Option<String>,
    pub score: u8,
}

pub struct FindResult<'a> {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub shown: Vec<Hit<'a>>,
    /// Results after this page: `total - (offset + shown)`, saturating.
    pub omitted: usize,
    /// Where the next page starts, while results remain after this one.
    pub next_offset: Option<usize>,
}

fn validate_opts(g: &Graph, opts: &FindOpts) -> Result<Option<HashSet<String>>> {
    if opts.limit > MAX_LIMIT {
        return Err(Error::cli(format!(
            "--limit은 1~{MAX_LIMIT} 범위여야 합니다 (`{}`) — 더 보려면 `--offset`으로 다음 페이지를 읽으세요",
            opts.limit
        )));
    }
    for k in &opts.kinds {
        if graph::kind(k).is_none() {
            return Err(Error::cli(format!(
                "--kind `{k}`가 잘못됨 (question, claim, work, decision 중 하나)"
            )));
        }
    }
    let scope: Vec<&graph::Kind> = if opts.kinds.is_empty() {
        graph::KINDS.iter().collect()
    } else {
        graph::KINDS.iter().filter(|k| opts.kinds.iter().any(|want| k.name.eq_ignore_ascii_case(want))).collect()
    };
    let mut valid: Vec<&str> = Vec::new();
    for k in &scope {
        for s in k.statuses {
            if !valid.contains(s) {
                valid.push(s);
            }
        }
    }
    for s in &opts.statuses {
        let lower = s.to_lowercase();
        if !valid.contains(&lower.as_str()) {
            let names: Vec<String> = scope.iter().map(|k| k.name.to_lowercase()).collect();
            let within = if opts.kinds.is_empty() { "전체 종류".to_string() } else { names.join(",") };
            return Err(Error::cli(format!("--status `{s}`가 잘못됨 ({within}의 상태: {})", valid.join("|"))));
        }
    }
    if let Some(s) = opts.since.as_deref() {
        if !graph::valid_date(s) {
            return Err(Error::cli(format!("--since `{s}`가 YYYY-MM-DD가 아닙니다")));
        }
    }
    if let Some(u) = opts.until.as_deref() {
        if !graph::valid_date(u) {
            return Err(Error::cli(format!("--until `{u}`가 YYYY-MM-DD가 아닙니다")));
        }
    }
    if let Some(u) = opts.under.as_deref() {
        let resolved = g
            .get(u)
            .ok_or_else(|| Error::cli(format!("--under `{u}`가 그래프에 없습니다")))?;
        if resolved.kind != "Question" {
            return Err(Error::cli(format!("--under `{}`는 Question이 아닙니다 ({})", resolved.id, resolved.kind)));
        }
        let mut allowed = HashSet::from([resolved.id.clone()]);
        allowed.extend(g.descendants(&resolved.id));
        return Ok(Some(allowed));
    }
    Ok(None)
}

fn match_tokens<'a>(r: &'a Record, tokens: &[String]) -> Option<(u8, Option<String>)> {
    if tokens.is_empty() {
        return Some((0, None));
    }
    let id_l = r.id.to_lowercase();
    let title_l = r.title.as_deref().unwrap_or("").to_lowercase();
    let text_l = r.text.to_lowercase();
    let need_l = r.need.as_deref().unwrap_or("").to_lowercase();
    let expect_l = r.expect.as_deref().unwrap_or("").to_lowercase();
    let why_l = r.why.as_deref().unwrap_or("").to_lowercase();
    let detail_l = r.detail.as_deref().unwrap_or("").to_lowercase();
    let body_l = r.body.as_deref().unwrap_or("").to_lowercase();
    let was_l: Vec<String> = r.was.iter().map(|w| w.to_lowercase()).collect();
    let refs_l: Vec<String> = r.refs.iter().map(|p| p.to_lowercase()).collect();
    let pos_l: Vec<String> = r.positions.iter().map(|p| p.text.to_lowercase()).collect();
    let out_l: Vec<String> = r.outcomes.iter().map(|o| o.text.to_lowercase()).collect();
    let show_l: Vec<String> = r
        .outcomes
        .iter()
        .flat_map(|o| o.shows.iter())
        .map(|s| format!("{} {}", s.path, s.caption).to_lowercase())
        .collect();

    let mut best_score = 1u8;
    let mut matched_snippet: Option<String> = None;

    for tok in tokens {
        let mut hit = false;
        if id_l == *tok || title_l == *tok {
            hit = true;
            best_score = best_score.max(4);
        } else if id_l.contains(tok) || title_l.contains(tok) {
            hit = true;
            best_score = best_score.max(3);
        } else if text_l.contains(tok) {
            hit = true;
            best_score = best_score.max(2);
        }
        if !hit && was_l.iter().any(|w| w.contains(tok)) {
            hit = true;
            best_score = best_score.max(3);
        }
        if !hit {
            if let Some(idx) = out_l.iter().rposition(|o| o.contains(tok)) {
                hit = true;
                if matched_snippet.is_none() {
                    let o = &r.outcomes[idx];
                    let tag = o.qualified_ref(&r.id, idx);
                    matched_snippet = Some(format!("outcome `{tag}` ({}): {}", o.at, first_sentence(&o.text, 100)));
                }
            }
        }
        if !hit {
            if let Some(idx) = pos_l.iter().rposition(|p| p.contains(tok)) {
                hit = true;
                if matched_snippet.is_none() {
                    let p = &r.positions[idx];
                    matched_snippet = Some(format!("position ({}): {}", p.effective_at(), first_sentence(&p.text, 100)));
                }
            }
        }
        if !hit {
            if let Some(idx) = refs_l.iter().position(|p| p.contains(tok)) {
                hit = true;
                if matched_snippet.is_none() {
                    matched_snippet = Some(format!("ref: `{}`", r.refs[idx]));
                }
            }
        }
        if !hit && show_l.iter().any(|s| s.contains(tok)) {
            hit = true;
            if matched_snippet.is_none() {
                if let Some(s) = r
                    .outcomes
                    .iter()
                    .flat_map(|o| o.shows.iter())
                    .find(|s| format!("{} {}", s.path, s.caption).to_lowercase().contains(tok))
                {
                    matched_snippet = Some(format!("shows: `{}` — {}", s.path, cut(&s.caption, 80)));
                }
            }
        }
        if !hit && expect_l.contains(tok) {
            hit = true;
            if matched_snippet.is_none() {
                matched_snippet = r.expect.as_deref().map(|e| format!("expect: {}", cut(e, 100)));
            }
        }
        if !hit && need_l.contains(tok) {
            hit = true;
            if matched_snippet.is_none() {
                matched_snippet = r.need.as_deref().map(|n| format!("need: {}", cut(n, 100)));
            }
        }
        if !hit && why_l.contains(tok) {
            hit = true;
            if matched_snippet.is_none() {
                matched_snippet = r.why.as_deref().map(|w| format!("why: {}", cut(w, 100)));
            }
        }
        if !hit && detail_l.contains(tok) {
            hit = true;
            if matched_snippet.is_none() {
                matched_snippet = r.detail.as_deref().map(|d| format!("detail: {}", cut(d, 100)));
            }
        }
        if !hit && body_l.contains(tok) {
            hit = true;
            if matched_snippet.is_none() {
                matched_snippet = r.body.as_deref().map(|b| format!("body: {}", cut(b, 100)));
            }
        }
        if !hit {
            return None;
        }
    }
    Some((best_score, matched_snippet))
}

pub fn query<'a>(g: &'a Graph, opts: &FindOpts) -> Result<FindResult<'a>> {
    let allowed_under = validate_opts(g, opts)?;
    let kinds_norm: HashSet<String> = opts
        .kinds
        .iter()
        .filter_map(|k| graph::kind(k).map(|spec| spec.name.to_string()))
        .collect();
    let statuses_norm: HashSet<String> = opts.statuses.iter().map(|s| s.to_lowercase()).collect();
    let ref_needle = opts.ref_substr.as_deref().map(|s| base::strip(s).to_lowercase()).filter(|s| !s.is_empty());
    let tokens: Vec<String> = opts
        .query
        .split_whitespace()
        .map(|t| base::strip(t).trim_matches('`').to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();

    let limit = if opts.limit == 0 { DEFAULT_LIMIT } else { opts.limit };
    let mut hits: Vec<Hit<'a>> = Vec::new();
    for r in g.records.values() {
        if !kinds_norm.is_empty() && !kinds_norm.contains(&r.kind) {
            continue;
        }
        if !statuses_norm.is_empty() && !statuses_norm.contains(&r.status.to_lowercase()) {
            continue;
        }
        if let Some(ref allowed) = allowed_under {
            let in_sub = if r.kind == "Question" {
                allowed.contains(&r.id)
            } else {
                g.home(&r.id).is_some_and(|h| allowed.contains(h))
            };
            if !in_sub {
                continue;
            }
        }
        if let Some(ref rn) = ref_needle {
            let has_ref = r.refs.iter().any(|p| p.to_lowercase().contains(rn))
                || r.outcomes.iter().flat_map(|o| o.shows.iter()).any(|s| s.path.to_lowercase().contains(rn));
            if !has_ref {
                continue;
            }
        }
        let ld = r.latest_date();
        if let Some(s) = opts.since.as_deref() {
            if ld < s {
                continue;
            }
        }
        if let Some(u) = opts.until.as_deref() {
            if ld > u {
                continue;
            }
        }
        let Some((score, mut snippet)) = match_tokens(r, &tokens) else {
            continue;
        };
        if snippet.is_none() {
            if let Some(ref rn) = ref_needle {
                if let Some(p) = r.refs.iter().find(|p| p.to_lowercase().contains(rn)) {
                    snippet = Some(format!("ref: `{p}`"));
                }
            }
        }
        hits.push(Hit { record: r, snippet, score });
    }

    hits.sort_by(|a, b| {
        let a_replaced = g.replaced_by.contains_key(&a.record.id);
        let b_replaced = g.replaced_by.contains_key(&b.record.id);
        (
            b.score,
            !b_replaced,
            b.record.live(),
            b.record.latest_date(),
            b.record.latest_ts(),
            b.record.line,
        )
            .cmp(&(
                a.score,
                !a_replaced,
                a.record.live(),
                a.record.latest_date(),
                a.record.latest_ts(),
                a.record.line,
            ))
    });

    let total = hits.len();
    let offset = opts.offset;
    let shown: Vec<Hit<'a>> = hits.into_iter().skip(offset).take(limit).collect();
    let omitted = total.saturating_sub(offset.saturating_add(shown.len()));
    let next_offset = (omitted > 0).then(|| offset + shown.len());
    Ok(FindResult { total, offset, limit, shown, omitted, next_offset })
}

pub fn render_text(g: &Graph, res: &FindResult<'_>, opts: &FindOpts) -> String {
    let max_bytes = ON_BUDGET - 1;
    let mut filters = Vec::new();
    if !base::strip(&opts.query).is_empty() {
        filters.push(format!("질의 `{}`", cut(&opts.query, 60)));
    }
    if !opts.kinds.is_empty() {
        filters.push(format!("kind={}", opts.kinds.join(",")));
    }
    if !opts.statuses.is_empty() {
        filters.push(format!("status={}", opts.statuses.join(",")));
    }
    if let Some(u) = opts.under.as_deref() {
        filters.push(format!("under={u}"));
    }
    if let Some(rf) = opts.ref_substr.as_deref() {
        filters.push(format!("ref~{}", cut(rf, 40)));
    }
    if let Some(s) = opts.since.as_deref() {
        filters.push(format!("since={s}"));
    }
    if let Some(u) = opts.until.as_deref() {
        filters.push(format!("until={u}"));
    }
    let scope_desc = if filters.is_empty() { "전체".to_string() } else { filters.join(" · ") };

    if res.total == 0 {
        return format!("검색 결과 없음 ({scope_desc})");
    }
    if res.offset >= res.total {
        return format!(
            "검색 결과 {}건 — `--offset {}`이 결과 끝을 넘어 표시할 항목이 없습니다 ({scope_desc}; 유효 범위 0~{}, 처음부터는 `--offset 0`)",
            res.total,
            res.offset,
            res.total - 1
        );
    }

    let header = |rendered: usize| {
        if res.offset == 0 {
            format!("검색 결과 {}건 중 {rendered}건 표시 ({scope_desc}):", res.total)
        } else {
            format!("검색 결과 {}건 중 {rendered}건 표시 ({}번째부터, {scope_desc}):", res.total, res.offset + 1)
        }
    };
    let footer = |hidden: usize, next: usize| {
        format!("… {hidden}건 더 — 다음 페이지는 `--offset {next}` (조건을 좁히거나 `rgraph show <id>`로 확인하세요)")
    };
    let mut entry_lines: Vec<String> = Vec::new();
    let mut rendered_hits = 0usize;
    // Worst-case header and footer (largest counts) stay reserved, so the final clamp never cuts the
    // `--offset` line a caller pages with.
    let reserve_head_and_footer =
        size(&header(res.total)) + 1 + size(&footer(res.total, res.offset.saturating_add(res.total))) + 1 + 16;
    let mut body_bytes = 0usize;

    for hit in &res.shown {
        let r = hit.record;
        let branch = if r.kind == "Question" {
            r.under.as_deref().and_then(|u| g.resolve(u)).map(|p| format!(" (상위 `{p}`)")).unwrap_or_default()
        } else {
            g.home(&r.id).map(|h| format!(" (`{h}`)")).unwrap_or_default()
        };
        let ev = if r.kind == "Claim" {
            let (s, w) = g.supports_weakens(&r.id);
            if s > 0 || w > 0 {
                format!(" (지지 {s} · 반박 {w})")
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let replaced = if let Some(by) = g.replaced_by.get(&r.id) {
            format!(" [대체됨→`{by}`]")
        } else {
            String::new()
        };
        let mut entry = format!(
            "- [{} {}] {}{branch} ({}) {}{ev}{replaced}",
            r.kind,
            r.status,
            label(r),
            r.latest_date(),
            cut(&r.text, 100)
        );
        if let Some(snip) = hit.snippet.as_deref() {
            entry.push_str(&format!("\n  ↳ {snip}"));
        } else if r.kind == "Work" {
            if let Some((idx, last)) = r.outcomes.iter().enumerate().last() {
                entry.push_str(&format!("\n  ↳ 최근 `{}` ({}): {}", last.qualified_ref(&r.id, idx), last.at, first_sentence(&last.text, 95)));
            } else if let Some(exp) = r.expect.as_deref().filter(|s| !s.is_empty()) {
                entry.push_str(&format!("\n  ↳ expect: {}", cut(exp, 95)));
            }
        }
        let add_bytes = if entry_lines.is_empty() { size(&entry) } else { 1 + size(&entry) };
        if rendered_hits > 0 && body_bytes + add_bytes + reserve_head_and_footer > max_bytes {
            break;
        }
        body_bytes += add_bytes;
        entry_lines.push(entry);
        rendered_hits += 1;
    }

    let mut out_lines = Vec::with_capacity(entry_lines.len() + 2);
    out_lines.push(header(rendered_hits));
    out_lines.extend(entry_lines);
    // Paging follows what was rendered, not `res.shown`: the byte budget may print fewer than `limit`.
    let hidden = res.total.saturating_sub(res.offset.saturating_add(rendered_hits));
    if hidden > 0 {
        out_lines.push(footer(hidden, res.offset + rendered_hits));
    } else {
        out_lines.push("상세 확인: `rgraph show <id>`".to_string());
    }
    let text = out_lines.join("\n");
    if size(&text) <= max_bytes {
        text
    } else {
        clamp_utf8(&text, max_bytes).to_string()
    }
}

pub fn render_json(g: &Graph, res: &FindResult<'_>) -> Value {
    let items: Vec<Value> = res
        .shown
        .iter()
        .map(|hit| {
            let r = hit.record;
            let mut m = Map::new();
            m.insert("id".into(), json!(r.id));
            m.insert("kind".into(), json!(r.kind));
            m.insert("title".into(), json!(r.title));
            m.insert("status".into(), json!(r.status));
            m.insert("at".into(), json!(r.at));
            m.insert("latest_date".into(), json!(r.latest_date()));
            m.insert("under".into(), json!(r.under.as_deref().and_then(|u| g.resolve(u))));
            m.insert("text".into(), json!(r.text));
            if let Some(snip) = &hit.snippet {
                m.insert("matched".into(), json!(snip));
            }
            if r.kind == "Claim" {
                let (s, w) = g.supports_weakens(&r.id);
                m.insert("supports".into(), json!(s));
                m.insert("weakens".into(), json!(w));
            }
            if let Some(by) = g.replaced_by.get(&r.id) {
                m.insert("replaced_by".into(), json!(by));
            }
            if !r.refs.is_empty() {
                m.insert("ref".into(), json!(r.refs));
            }
            if let Some((idx, o)) = r.outcomes.iter().enumerate().last() {
                m.insert(
                    "latest_outcome".into(),
                    json!({
                        "ref": o.qualified_ref(&r.id, idx),
                        "at": o.at,
                        "text": o.text,
                    }),
                );
            }
            Value::Object(m)
        })
        .collect();
    json!({
        "total": res.total,
        "offset": res.offset,
        "limit": res.limit,
        "shown": res.shown.len(),
        "omitted": res.omitted,
        "next_offset": res.next_offset,
        "graph_hash": g.fingerprint,
        "results": items,
    })
}
