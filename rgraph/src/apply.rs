//! Shared write/validation primitives and the atomic batch transaction engine (`rgraph apply`
//! and MCP `rgraph_apply`).
//!
//! One `apply` payload runs under a single `.graph/lock`: optional `expect_hash` check, optional
//! `request_id` idempotency check, full in-memory execution across all ops, cross-record
//! validation via `check::check`, and one atomic rename — zero bytes written if any op fails.

use crate::base::{self, Error, Result};
use crate::check;
use crate::graph::{self, load, Bear, Cover, Dated, Graph, Outcome, Record, Replace, Show};
use crate::sessions;
use crate::splice;
use crate::text;
use indexmap::{IndexMap, IndexSet};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

const MAX_APPLIED_IDS: usize = 1000;

// --- shared mutation & parsing helpers (used by both single CLI verbs and `apply`) ------------

pub fn clean_id(raw: &str) -> String {
    base::strip(raw).trim_matches(['`', ',']).to_string()
}

pub fn append_detail_line(rec: &mut Record, line: &str) {
    let v = base::strip(line);
    if v.is_empty() {
        return;
    }
    match rec.detail.as_mut() {
        Some(existing) if !existing.is_empty() => {
            if !existing.lines().any(|l| base::strip(l) == v) {
                existing.push('\n');
                existing.push_str(v);
            }
        }
        _ => rec.detail = Some(v.to_string()),
    }
}

pub fn parse_replace(raw: &str) -> Result<Replace> {
    let s = base::strip(raw);
    let (id, why) = match s.split_once(':').or_else(|| s.split_once(" — ")) {
        Some((i, w)) => (clean_id(i), Some(base::strip(w).to_string()).filter(|x| !x.is_empty())),
        None => (clean_id(s), None),
    };
    if id.is_empty() {
        return Err(Error::cli(format!("--replaces 형식이 잘못됨: `{raw}` (`<id>` 또는 `<id>:<이유>`)")));
    }
    Ok(Replace { id, why })
}

pub fn parse_show(raw: &str) -> Result<Show> {
    let parts: Vec<&str> = raw.splitn(3, '|').map(base::strip).collect();
    if parts.len() < 2 || parts[1].is_empty() || !graph::SHOWS_DIRECTIONS.contains(&parts[0]) {
        let dirs = graph::SHOWS_DIRECTIONS.join("|");
        return Err(Error::cli(format!(
            "--shows 형식이 잘못됨: `{raw}` (`<{dirs}>|<경로>|<설명>`, 예: `supports|figs/plot.png|핵심 비교`)"
        )));
    }
    Ok(Show {
        dir: parts[0].to_string(),
        path: parts[1].to_string(),
        caption: parts.get(2).copied().unwrap_or("").to_string(),
    })
}

pub fn push_unique(vec: &mut Vec<String>, items: &[String], clean: bool) {
    for raw in items {
        for part in raw.split(',') {
            let v = if clean { clean_id(part) } else { base::strip(part).to_string() };
            if !v.is_empty() && !vec.contains(&v) {
                vec.push(v);
            }
        }
    }
}

pub fn ref_exists_literally(raw: &str, graph_path: &str) -> bool {
    let p = Path::new(raw);
    if p.is_absolute() || (crate::workspace::evidence(graph_path)==Path::new(graph_path) && p.exists()) {
        return p.exists();
    }
    if let Some(gdir) = crate::workspace::evidence(graph_path).parent() {
        if gdir.join(p).exists() {
            return true;
        }
        if let Some(root) = gdir.parent() {
            if root.join(p).exists() {
                return true;
            }
        }
    }
    false
}

/// Appends unique `--ref` paths, splitting comma-joined lists (`a.json,b.json`) unless the
/// comma-containing string exists literally as a single file on disk.
pub fn push_refs(target: &mut Vec<String>, items: &[String], graph_path: &str) {
    for raw in items {
        let trimmed = base::strip(raw);
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains(',') && !ref_exists_literally(trimmed, graph_path) {
            let parts: Vec<&str> = trimmed.split(',').map(base::strip).filter(|s| !s.is_empty()).collect();
            if parts.len() >= 2 {
                for part in parts {
                    let v = part.to_string();
                    if !target.contains(&v) {
                        target.push(v);
                    }
                }
                continue;
            }
        }
        let v = trimmed.to_string();
        if !target.contains(&v) {
            target.push(v);
        }
    }
}

/// Removes every `ref` entry exactly equal to each value (outer whitespace trimmed, never split on
/// commas: the entry to drop may itself be a legacy comma-joined string). Runs before any `--ref`
/// addition. Fails without changing anything when a value is empty or matches no entry.
pub fn remove_refs(rec: &mut Record, values: &[String], ctx: &str) -> Result<()> {
    let wanted: Vec<&str> = values.iter().map(|v| base::strip(v)).collect();
    for v in &wanted {
        if v.is_empty() {
            return Err(Error::cli(format!("{ctx} 값이 비어 있습니다 (지울 ref 항목을 그대로 지정하세요; {})", ref_listing(rec))));
        }
        if !rec.refs.iter().any(|r| r == v) {
            return Err(Error::cli(format!("{ctx}: `{}`의 ref에 `{v}`가 없습니다 ({})", rec.id, ref_listing(rec))));
        }
    }
    rec.refs.retain(|r| !wanted.contains(&r.as_str()));
    Ok(())
}

pub fn unlink_claims(g: &mut Graph, work_id: &str, idx: usize, claims: &[String], ctx: &str) -> Result<()> {
    let wanted: Vec<String> = claims.iter().map(|c| g.resolve(c).unwrap_or(c).to_string()).collect();
    let mut bears = g.records[work_id].outcomes[idx].bears.clone();
    for (given, claim) in claims.iter().zip(&wanted) {
        if !bears.iter().any(|b| g.resolve(&b.claim).unwrap_or(&b.claim) == claim) {
            return Err(Error::cli(format!("{ctx}: `{work_id}` outcome #{}는 `{given}`에 연결돼 있지 않습니다", idx + 1)));
        }
    }
    bears.retain(|b| !wanted.iter().any(|w| g.resolve(&b.claim).unwrap_or(&b.claim) == w));
    g.records.get_mut(work_id).unwrap().outcomes[idx].bears = bears;
    Ok(())
}

pub fn remove_uses(g: &mut Graph, id: &str, targets: &[String], ctx: &str) -> Result<()> {
    let wanted: Vec<String> = targets.iter().map(|t| g.resolve(t).unwrap_or(t).to_string()).collect();
    let mut uses = g.records[id].uses.clone();
    for (given, target) in targets.iter().zip(&wanted) {
        if !uses.iter().any(|u| g.resolve(u).unwrap_or(u) == target) {
            return Err(Error::cli(format!("{ctx}: `{id}`의 uses에 `{given}`가 없습니다")));
        }
    }
    uses.retain(|u| !wanted.iter().any(|w| g.resolve(u).unwrap_or(u) == w));
    g.records.get_mut(id).unwrap().uses = uses;
    Ok(())
}

fn ref_listing(rec: &Record) -> String {
    if rec.refs.is_empty() {
        return "현재 ref 없음".to_string();
    }
    let shown: Vec<String> = rec.refs.iter().take(8).map(|r| format!("`{r}`")).collect();
    let extra = rec.refs.len().saturating_sub(8);
    let tail = if extra > 0 { format!(" 외 {extra}건") } else { String::new() };
    format!("현재 ref: {}{tail}", shown.join(", "))
}

/// Absolute paths (`/…`, `\…`, `C:…`), home paths (`~…`) and URLs (`scheme://…`) name their own place.
fn names_own_place(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with('/') || p.starts_with('\\') || p.starts_with('~') || p.contains("://")
        || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

/// A relative path's components with `.` dropped and `..` folded into the one before it (a
/// leading `..` stays), purely lexically: the filesystem is never asked.
fn lexical_parts(p: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in Path::new(p).components() {
        match c {
            std::path::Component::Normal(s) => out.push(s.to_string_lossy().into_owned()),
            std::path::Component::ParentDir => {
                if out.last().is_some_and(|l| l != "..") {
                    out.pop();
                } else {
                    out.push("..".to_string());
                }
            }
            _ => {}
        }
    }
    out
}

/// The project-root-relative form (`<root>/<path>`, `<root>` = the graph folder's parent) of an
/// outcome `shows` path written relative to the graph folder (the legacy reading). `Some` only when
/// the file exists under the graph folder, not already at `<root>/<path>`, and the rewritten path
/// stays inside `<root>` and exists there. Absolute, `~`, URL and unknown paths are left alone.
pub fn normalize_show_path(raw: &str, graph_path: &str) -> Option<String> {
    if names_own_place(raw) {
        return None;
    }
    let evidence = crate::workspace::evidence(graph_path);
    let gdir = evidence.parent()?;
    let root = gdir.parent()?;
    let gname = gdir.file_name()?.to_str()?;
    let as_given = lexical_parts(raw);
    if as_given.first().is_none_or(|f| f != "..") && root.join(raw).exists() {
        return None;
    }
    if !gdir.join(raw).exists() {
        return None;
    }
    let canon = lexical_parts(&format!("{gname}/{raw}"));
    if canon.first().is_none_or(|f| f == "..") {
        return None;
    }
    let c = canon.join("/");
    (c != raw && root.join(&c).exists()).then_some(c)
}

/// Normalizes incoming `shows` paths in place (see [`normalize_show_path`]) and returns one note per
/// rewritten path, for the command's output.
pub fn normalize_shows(shows: &mut [Show], graph_path: &str) -> Vec<String> {
    let mut notes = Vec::new();
    for s in shows.iter_mut() {
        if let Some(c) = normalize_show_path(&s.path, graph_path) {
            let note = format!("참고: shows 경로를 프로젝트 루트 기준으로 정규화: `{}` → `{c}`", s.path);
            if !notes.contains(&note) {
                notes.push(note);
            }
            s.path = c;
        }
    }
    notes
}

/// Appends `shows` entries not already present (after normalization, so two spellings of one file
/// land once).
pub fn push_shows(target: &mut Vec<Show>, incoming: Vec<Show>) {
    for sh in incoming {
        if !target.contains(&sh) {
            target.push(sh);
        }
    }
}

/// Which position `--amend` / `position_amend.target` names: a 1-based number or `latest`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionTarget {
    Number(usize),
    Latest,
}

/// `latest` (any case) or a positive integer (`3` or `#3`); anything else is `None`.
pub fn parse_position_target(raw: &str) -> Option<PositionTarget> {
    let s = base::strip(raw);
    if s.eq_ignore_ascii_case("latest") {
        return Some(PositionTarget::Latest);
    }
    let digits = s.strip_prefix('#').unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<usize>().ok().filter(|n| *n >= 1).map(PositionTarget::Number)
}

pub struct PositionAmended {
    /// 1-based position number.
    pub num: usize,
    pub at: String,
    pub old_text: String,
    pub new_text: String,
    pub new_hash: String,
    pub changed: bool,
}

/// Rewrites the `text` of one position of Question `qid` in place — its `at`, `ts`, `reviewed_*`
/// and `covers` stay as they were, so amending wording is never a fresh review. `latest` needs a
/// single position or `expect_hash`; `expect_hash` (>= 4 hex) must prefix the position's `[hash]`.
/// The replaced wording is archived in the Question's `detail` unless `keep_detail` is false.
pub fn amend_position(
    g: &mut Graph,
    qid: &str,
    target: PositionTarget,
    text: &str,
    expect_hash: Option<&str>,
    keep_detail: bool,
) -> Result<PositionAmended> {
    let len = g.records[qid].positions.len();
    if len == 0 {
        return Err(Error::cli(format!(
            "`{qid}`에 수정할 position이 없습니다 — 먼저 `rgraph position {qid} \"…\"`로 입장을 기록하세요"
        )));
    }
    let idx = match target {
        PositionTarget::Latest => {
            if len > 1 && expect_hash.is_none() {
                return Err(Error::cli(format!(
                    "`{qid}`에 position이 {len}건 있습니다. 동시 수정 충돌을 막으려면 번호(1~{len}, `rgraph show {qid} --full` 확인) 또는 expect-hash를 지정하세요"
                )));
            }
            len - 1
        }
        PositionTarget::Number(n) if n <= len => n - 1,
        PositionTarget::Number(n) => {
            return Err(Error::cli(format!("`{qid}` position #{n}이 없습니다 (유효 범위: 1~{len}, `rgraph show {qid} --full` 확인)")));
        }
    };
    let cur_hash = graph::position_hash(&g.records[qid].positions[idx]);
    if let Some(want) = expect_hash {
        if want.len() < 4 || !cur_hash.starts_with(want) {
            return Err(Error::cli(format!(
                "`{qid}` position #{} 내용이 그동안 바뀌었습니다 (기대 `{want}`, 현재 `{cur_hash}`) — `rgraph show {qid} --full`로 다시 확인하세요",
                idx + 1
            )));
        }
    }
    let rec = g.records.get_mut(qid).expect("caller resolved the Question");
    let p = &mut rec.positions[idx];
    let at = p.at.clone();
    let old_text = p.text.clone();
    let changed = old_text != text;
    if changed {
        p.text = text.to_string();
    }
    let new_hash = graph::position_hash(p);
    if changed && keep_detail {
        append_detail_line(rec, &format!("[{at} position #{} 원문] {old_text}", idx + 1));
    }
    Ok(PositionAmended { num: idx + 1, at, old_text, new_text: text.to_string(), new_hash, changed })
}

pub fn push_unique_bears(target: &mut Vec<Bear>, incoming: Vec<Bear>, g: &Graph) {
    for b in incoming {
        let norm_claim = g.resolve(&b.claim).unwrap_or(&b.claim);
        let dup = target
            .iter()
            .any(|e| e.dir == b.dir && g.resolve(&e.claim).unwrap_or(&e.claim) == norm_claim);
        if !dup {
            target.push(b);
        }
    }
}

/// Parses a comma-separated list of IDs from an explicit option, failing if the explicit flag
/// contained zero valid IDs (prevents `--supported-by ""` or `--weakened-by ",,"` silent drops).
pub fn parse_nonempty_id_list(raws: &[String], flag: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for raw in raws {
        let items: Vec<String> = raw.split(',').map(clean_id).filter(|s| !s.is_empty()).collect();
        if items.is_empty() {
            return Err(Error::cli(format!("{flag} 값이 비어 있습니다 (유효한 id를 지정하세요)")));
        }
        out.extend(items);
    }
    Ok(out)
}

/// Attaches evidence specs (`work` or `work#oN` or `work#N`) onto a Claim's supporting/weakening
/// Work outcomes. Validates ALL targets before mutating any record.
pub fn attach_claim_evidence_specs(
    g: &mut Graph,
    claim_id: &str,
    supported_by: &[String],
    weakened_by: &[String],
) -> Result<Vec<(String, usize, Option<String>, &'static str)>> {
    let mut specs: Vec<(String, &'static str)> = Vec::new();
    for w in supported_by {
        specs.push((w.clone(), "supports"));
    }
    for w in weakened_by {
        specs.push((w.clone(), "weakens"));
    }
    if specs.is_empty() {
        return Ok(Vec::new());
    }
    if g.records[claim_id].kind != "Claim" {
        return Err(Error::cli(
            "--supported-by/--weakened-by는 Claim에만 사용합니다 (Work에는 `rgraph outcome --supports/--weakens`를 쓰세요)",
        ));
    }
    let mut resolved: Vec<(String, usize, &'static str)> = Vec::new();
    for (raw_spec, dir) in specs {
        let flag = if dir == "supports" { "--supported-by" } else { "--weakened-by" };
        let (want_work, want_out) = match raw_spec.split_once('#') {
            Some((w, o)) => (clean_id(w), Some(base::strip(o).to_string())),
            None => (clean_id(&raw_spec), None),
        };
        if want_work.is_empty() {
            return Err(Error::cli(format!("{flag} 값이 비어 있습니다")));
        }
        let wid = g
            .resolve(&want_work)
            .ok_or_else(|| Error::cli(format!("{flag}의 `{want_work}`가 그래프에 없습니다")))?
            .to_string();
        let wrec = &g.records[&wid];
        if wrec.kind != "Work" {
            return Err(Error::cli(format!("{flag}의 `{wid}`는 Work가 아닙니다 ({})", wrec.kind)));
        }
        if wrec.outcomes.is_empty() {
            return Err(Error::cli(format!(
                "{flag}의 Work `{wid}`에 아직 outcome이 없습니다 — 먼저 `rgraph outcome {wid} \"…\"`로 결과를 기록한 뒤 다시 연결하세요"
            )));
        }
        let out_idx = match want_out.as_deref() {
            Some(ospec) => wrec.find_outcome_index(ospec).ok_or_else(|| {
                Error::cli(format!(
                    "{flag}의 `{wid}#{ospec}`에 해당하는 outcome이 없습니다 (`rgraph show {wid} --full` 확인)"
                ))
            })?,
            None => wrec.outcomes.len() - 1,
        };
        resolved.push((wid, out_idx, dir));
    }

    let mut linked = Vec::new();
    for (wid, out_idx, dir) in resolved {
        let existing = g.records[&wid].outcomes[out_idx].bears.clone();
        let mut merged = existing;
        push_unique_bears(
            &mut merged,
            vec![Bear { dir: dir.to_string(), claim: claim_id.to_string() }],
            g,
        );
        let wrec = g.records.get_mut(&wid).unwrap();
        let oid = wrec.outcomes[out_idx].id.clone();
        wrec.outcomes[out_idx].bears = merged;
        linked.push((wid, out_idx + 1, oid, dir));
    }
    Ok(linked)
}

/// Inserts a new Record right after the last record under the same `under` Question, or at the end.
pub fn insert_record(g: &mut Graph, r: Record) {
    let home = r.under.clone();
    let mut list: Vec<Record> = std::mem::take(&mut g.records).into_values().collect();
    let spot = list.iter().rposition(|x| home.as_ref().is_some_and(|h| &x.id == h || x.under.as_ref() == Some(h)));
    list.insert(spot.map_or(list.len(), |k| k + 1), r);
    let mut new_map = IndexMap::new();
    for (i, mut rec) in list.into_iter().enumerate() {
        rec.line = i + 2;
        new_map.insert(rec.id.clone(), rec);
    }
    g.records = new_map;
    g.reindex();
}

/// Guard against overwriting pre-registered `expect` after a Work already has observed outcomes.
pub fn check_expect_immutable(rec: &Record, incoming_expect: Option<&str>) -> Result<()> {
    let Some(new_exp) = incoming_expect else { return Ok(()) };
    if rec.kind == "Work" && !rec.outcomes.is_empty() {
        let cur = rec.expect.as_deref().unwrap_or("");
        if base::strip(new_exp) != base::strip(cur) {
            return Err(Error::cli(format!(
                "Work `{}`에는 이미 outcome({})이 있어 사전 기준(expect)을 사후 수정할 수 없습니다. 새 기준의 실험은 새 Work로 나누고, 해석 보충은 `--append-detail`을 쓰세요.",
                rec.id,
                rec.outcomes.len()
            )));
        }
    }
    Ok(())
}

/// Validates and canonicalizes explicit `covers` entries into `<work>#<oN|N>@<hash8>` tokens so
/// bare Work IDs never silently cover future outcomes and amended outcomes automatically re-flag.
pub fn resolve_covers(g: &Graph, question: &str, raw_items: &[String], ctx: &str) -> Result<Vec<String>> {
    if raw_items == ["none"] { return Ok(Vec::new()); }
    let mut out = Vec::new();
    for raw in raw_items {
        let s = base::strip(raw);
        if s.is_empty() {
            continue;
        }
        let (work_out, want_hash) = match s.split_once('@') {
            Some((wo, h)) => (wo, Some(base::strip(h))),
            None => (s, None),
        };
        let Some((want_w, want_o)) = work_out.split_once('#') else {
            return Err(Error::cli(format!(
                "{ctx}: covers 항목 `{s}`는 정확한 outcome 참조(`<work-id>#<oN|번호>`)여야 합니다"
            )));
        };
        let wid_raw = clean_id(want_w);
        let wid = g
            .resolve(&wid_raw)
            .ok_or_else(|| Error::cli(format!("{ctx}: covers의 Work `{wid_raw}`가 그래프에 없습니다")))?
            .to_string();
        let wrec = &g.records[&wid];
        if wrec.kind != "Work" {
            return Err(Error::cli(format!("{ctx}: covers의 `{wid}`는 Work가 아닙니다 ({})", wrec.kind)));
        }
        if g.home(&wid) != Some(question) {
            return Err(Error::cli(format!("{ctx}: `{wid}`는 `{question}`의 직접 작업이 아닙니다")));
        }
        let idx = wrec.find_outcome_index(want_o).ok_or_else(|| {
            Error::cli(format!("{ctx}: covers의 `{wid}#{want_o}`에 해당하는 outcome이 없습니다"))
        })?;
        let o = &wrec.outcomes[idx];
        let cur_h = graph::outcome_hash(o);
        if let Some(wh) = want_hash {
            if wh.is_empty() || !cur_h.starts_with(wh) {
                return Err(Error::cli(format!(
                    "{ctx}: covers `{s}`의 해시가 현재 outcome `{wid}#{want_o}` ([{cur_h}])와 다릅니다"
                )));
            }
        }
        let canon = format!("{}@{cur_h}", o.qualified_ref(&wid, idx));
        if !out.contains(&canon) {
            out.push(canon);
        }
    }
    Ok(out)
}

/// Merges canonical `<work>#<oN|N>@<hash8>` entries into an existing `covers` list, replacing any
/// older hash entry for the same outcome prefix rather than leaving stale duplicates behind.
pub fn merge_covers(existing: &mut Vec<String>, incoming: Vec<String>) {
    for c in incoming {
        let prefix = c.split_once('@').map_or(c.as_str(), |(p, _)| p);
        existing.retain(|e| e.split_once('@').map_or(e.as_str(), |(p, _)| p) != prefix);
        existing.push(c);
    }
}

/// Make implicit whole-question review visible to the caller.
pub fn coverage_note(id: &str, refs: &[String]) -> String {
    let sample = refs.iter().take(5).cloned().collect::<Vec<_>>().join(",");
    format!("`{id}` 직접 결과 전체 {}건 검토 처리: {sample}{}", refs.len(), if refs.len()>5 {" …"} else {""})
}

pub fn parent_review_hint(g: &Graph, work_id: &str) -> Option<String> {
    let qid = g.home(work_id)?;
    let q = g.get(qid).filter(|r| r.kind == "Question" && r.status == "open")?;
    let refs = g.review_refs(q);
    let id = &q.id;
    Some(match q.position() {
        Some(p) => format!("참고: 상위 질문 `{id}` 현재 입장({})과 대조해 보세요 — 변화가 없으면 `rgraph position {id} --hold --covers {refs}`, 바뀌었으면 같은 범위로 새 입장을 기록하세요.",p.effective_at()),
        None => format!("참고: 상위 질문 `{id}`에 아직 입장이 없습니다 — `rgraph position {id} \"…\" --covers {refs}`"),
    })
}

pub fn reopened_review_hint(g: &Graph, work_id: &str, idx: usize) -> Option<String> {
    let q = g.get(g.home(work_id)?).filter(|q| q.status == "open")?;
    let outcome = g.get(work_id)?.outcomes.get(idx)?;
    (q.position()?.cover(work_id, idx, outcome) == Cover::Amended).then(|| {
        format!(
            "참고: `{0}` 입장에서 이미 확인한 결과가 수정되어 다시 검토 대상입니다 — 입장이 그대로면 `rgraph position {0} --hold --covers {1}@{2}`, 바뀌었으면 같은 범위로 새 입장 기록",
            q.id, outcome.qualified_ref(work_id,idx), graph::outcome_hash(outcome)
        )
    })
}

pub fn missing_expect_hint<'a>(g: &Graph, started: impl IntoIterator<Item = &'a String>) -> Option<String> {
    let lacking: Vec<&str> = started
        .into_iter()
        .filter_map(|id| g.get(id))
        .filter(|w| w.kind == "Work" && w.status == "running" && w.expect.is_none() && w.outcomes.is_empty())
        .map(|w| w.id.as_str())
        .collect();
    let target = match lacking[..] {
        [] => return None,
        [only] => only,
        _ => "<id>",
    };
    Some(format!(
        "판정 기준 없음: `{}` — 통과·기각을 가를 기준이 있으면 결과를 보기 전에 남기세요 (단순 측정이면 그대로 두세요): `rgraph set {target} --expect \"…\"`",
        lacking.join("`, `")
    ))
}

pub fn contrary_counts(g: &Graph) -> HashMap<String, usize> {
    let bears = g.records.values().filter(|r| r.kind == "Work").flat_map(|r| &r.outcomes).flat_map(|o| &o.bears);
    let mut out = HashMap::new();
    for claim in bears.filter(|b| b.dir == "weakens").filter_map(|b| g.resolve(&b.claim)) {
        *out.entry(claim.to_string()).or_default() += 1;
    }
    out
}

pub fn new_contrary_hints(before: &HashMap<String, usize>, g: &Graph, status_set: &HashSet<String>) -> Vec<String> {
    let now = contrary_counts(g);
    g.records
        .values()
        .filter(|c| c.kind == "Claim" && c.status == "supported")
        .filter(|c| !status_set.contains(&c.id) && !g.replaced_by.contains_key(&c.id))
        .filter(|c| now.get(&c.id) > before.get(&c.id))
        .map(|c| {
            let (sup, wk) = g.supports_weakens(&c.id);
            format!(
                "권고: `{0}` supported인데 새 반박 근거가 붙음 (지지 {sup} · 약화 {wk}) — 근거를 비교해 주장이 약해졌으면 `rgraph set {0} --status weakened` (또는 `refuted`), 아니면 그대로 두세요",
                c.id
            )
        })
        .collect()
}

const RECENT_WORKS_OFFERED: usize = 5;
const BATCH_LINK_HINTS: usize = 2;

pub fn unlinked_outcome_hint(g: &Graph, work_id: &str, idx: usize) -> Option<String> {
    let work = g.get(work_id)?;
    let outcome = work.outcomes.get(idx).filter(|o| o.bears.is_empty())?;
    let question = g.home(work_id)?;
    let target = outcome.id.clone().unwrap_or_else(|| (idx + 1).to_string());
    let add = format!("rgraph add claim <id> --title \"…\" --text \"…\" --under {question}");
    let mut lines = vec![
        "연결 없음: 이 결과로 알게 된 것을 주장에 연결하세요 (단순 측정이면 그대로 두세요).".to_string(),
        format!("  새 주장: `{add} --supported-by {work_id}#{target}`"),
        format!("  통하지 않은 시도 (기대했던 바를 주장으로): `{add} --status refuted --weakened-by {work_id}#{target}`"),
        format!("  이미 있는 주장: `rgraph outcome {work_id} --amend {target} --supports|--weakens <claim>`"),
    ];
    let built_on = work.uses.iter().filter_map(|id| g.get(id));
    for c in built_on.filter(|c| c.kind == "Claim" && c.live() && !g.replaced_by.contains_key(&c.id)) {
        lines.push(format!("  - {} [{}] {}", text::label(c), c.status, text::cut(&c.text, 90)));
    }
    Some(lines.join("\n"))
}

pub fn unlinked_work_hint(g: &Graph, work_id: &str) -> Option<String> {
    let work = g.get(work_id).filter(|w| w.kind == "Work" && w.uses.is_empty())?;
    let mut earlier: Vec<&Record> =
        g.under(g.home(work_id)?).into_iter().filter(|w| w.kind == "Work" && w.id != work.id).collect();
    earlier.sort_by_key(|w| std::cmp::Reverse((w.latest_date(), w.latest_ts(), w.line)));
    if earlier.is_empty() {
        return None;
    }
    let mut lines = vec!["이어받은 앞 기록 없음: 이 작업을 하게 만든 결과가 있으면 연결하세요 (새 방향이면 그대로 두세요).".to_string()];
    lines.extend(earlier.iter().take(RECENT_WORKS_OFFERED).map(|w| format!("  - {} [{}]", text::label(w), w.status)));
    lines.push(format!("  연결: `rgraph set {work_id} --uses <id>`"));
    Some(lines.join("\n"))
}

// --- schema & idempotency ---------------------------------------------------------------------

pub fn ops_schema() -> Value {
    let mut item_props = Map::new();
    let str_prop = || json!({"type": "string"});
    let str_desc = |d: &str| json!({"type": "string", "description": d});
    let str_arr = || json!({"type": "array", "items": {"type": "string"}});
    item_props.insert(
        "op".into(),
        json!({"type": "string", "enum": ["add", "outcome", "outcome_amend", "set", "position", "position_amend"]}),
    );
    item_props.insert("kind".into(), json!({"type": "string", "enum": ["question", "claim", "work", "decision"]}));
    for k in ["id", "work", "question", "title", "under", "status", "need", "expect", "by", "why", "body", "detail"] {
        item_props.insert(k.into(), str_prop());
    }
    item_props.insert("text".into(), str_desc("기록 문장 (position_amend: 바꿀 position 문장만 교체, at·covers 유지)"));
    item_props.insert(
        "target".into(),
        str_desc("outcome_amend: outcome id(예: o1)·1부터 번호·latest / position_amend: 1부터 position 번호(정수 또는 문자열)·latest"),
    );
    item_props.insert("expect_hash".into(), str_desc("outcome_amend·position_amend 대상의 [hash] 확인값 (`rgraph show <id> --full`)"));
    item_props.insert("at".into(), str_desc("YYYY-MM-DD (생략 시 로컬 오늘 날짜)"));
    for k in ["on", "uses", "was", "replaces", "append_detail", "covers", "supports", "weakens", "unlink", "supported_by", "weakened_by", "remove_uses"] {
        item_props.insert(k.into(), str_arr());
    }
    item_props.insert(
        "ref".into(),
        json!({"type": "array", "items": {"type": "string"}, "description": "참고 보고서/로그 경로 (프로젝트 루트 기준, 기존 ref 뒤에 추가)"}),
    );
    item_props.insert(
        "remove_ref".into(),
        json!({
            "type": "array",
            "minItems": 1,
            "items": {"type": "string", "minLength": 1},
            "description": "set 전용: ref에서 지울 항목 (정확히 일치, 쉼표로 나누지 않음; 추가보다 먼저 적용)"
        }),
    );
    item_props.insert("done".into(), json!({"type": "boolean"}));
    item_props.insert(
        "no_keep_detail".into(),
        json!({"type": "boolean", "description": "outcome_amend·position_amend: 문장 교체 시 원문을 detail에 보존하지 않음"}),
    );
    item_props.insert("hold".into(), json!({"type": "boolean", "description": "position 전용: true면 기존 입장이 최신 결과를 검토 후 유지됨을 기록"}));
    item_props.insert(
        "shows".into(),
        json!({
            "type": "array",
            "items": {
                "type": "object",
                "required": ["dir", "path"],
                "properties": {
                    "dir": {"type": "string", "enum": ["supports", "weakens", "context"]},
                    "path": {
                        "type": "string",
                        "description": "프로젝트 루트(그래프 폴더의 상위) 기준 경로 — `--ref`와 같음; 그래프 폴더 기준 옛 경로는 자동 정규화"
                    },
                    "caption": {"type": "string"}
                }
            }
        }),
    );

    json!({
        "type": "object",
        "required": ["ops"],
        "properties": {
            "request_id": str_desc("선택: 재시도 중복 방지 키 (동일 그래프에서 1회만 적용)"),
            "expect_hash": str_desc("선택: 12자리 SHA-1 지문 확인값 (동시 변경 충돌 방지)"),
            "ops": {
                "type": "array",
                "minItems": 1,
                "items": {
                    "type": "object",
                    "required": ["op"],
                    "description": "set의 문자열 필드(title·text·status·under·need·expect·by·why·body·detail·at)는 덮어쓰고, 목록 필드(on·uses·was·replaces·ref·append_detail)는 기존 값 뒤에 추가합니다 — 삭제는 remove_ref·remove_uses, 결과와 주장의 연결 해제는 outcome_amend의 unlink",
                    "properties": Value::Object(item_props)
                }
            }
        }
    })
}

pub fn schema_help() -> String {
    let example = json!({
        "request_id": "wave-01-wrap",
        "ops": [
            {"op": "outcome", "work": "w1", "text": "오차가 3.1에서 1.2로 줄었다.", "done": true, "supports": ["c1"], "ref": ["logs/w1.md"]},
            {"op": "set", "id": "c1", "status": "supported"},
            {"op": "position", "question": "q1", "hold": true}
        ]
    });
    format!(
        "rgraph apply JSON 스키마 (stdin 또는 파일 경로):\n{}\n\n최소 예시:\n{}",
        serde_json::to_string_pretty(&ops_schema()).unwrap_or_default(),
        serde_json::to_string_pretty(&example).unwrap_or_default()
    )
}

fn applied_log_path(graph_path: &str) -> std::path::PathBuf {
    sessions::state_dir(graph_path).join("applied.jsonl")
}

enum AppliedMatch {
    SamePayload(String, bool),
    DifferentPayload,
}

enum EntryState {
    Committed { ph: String, summary: String, after: String },
    Pending { ph: String, before: String, after: String, summary: String },
}

// The journal travels with its containing directory. Sibling filenames are distinct stores.
fn same_store(left: &str, right: &str) -> bool {
    left == right || (Path::new(left).is_absolute() && Path::new(left).file_name() == Path::new(right).file_name())
}

fn find_applied_request(
    graph_path: &str,
    graph_key: &str,
    request_id: &str,
    payload_hash: &str,
    dry_run: bool,
) -> Result<Option<AppliedMatch>> {
    let p = applied_log_path(graph_path);
    let text = match fs::read_to_string(&p) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Error::os(&e, &p)),
    };
    let mut latest: Option<EntryState> = None;
    let mut before_hash = String::new();
    let mut effects=Value::Null;
    for (idx, line) in base::split_jsonl_lines(&text).into_iter().enumerate() {
        let trimmed = base::strip(line);
        if trimmed.is_empty() {
            continue;
        }
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(trimmed) else {
            return Err(Error::graph(format!(
                "멱등성 로그({}) {}행이 손상되어 쓰기를 중단했습니다.",
                p.display(),
                idx + 1
            )));
        };
        let Some(entry_rid) = o.get("request_id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            return Err(Error::graph(format!(
                "멱등성 로그({}) {}행에 request_id가 없어 쓰기를 중단했습니다.",
                p.display(),
                idx + 1
            )));
        };
        let Some(entry_graph) = o.get("graph").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            return Err(Error::graph(format!(
                "멱등성 로그({}) {}행에 graph 경로가 없어 쓰기를 중단했습니다.",
                p.display(),
                idx + 1
            )));
        };
        let Some(entry_ph) = o.get("payload_hash").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            return Err(Error::graph(format!(
                "멱등성 로그({}) {}행에 payload_hash가 없어 쓰기를 중단했습니다.",
                p.display(),
                idx + 1
            )));
        };
        if entry_rid == request_id && same_store(entry_graph, graph_key) {
            let state = o.get("state").and_then(Value::as_str);
            let aborted = o.get("aborted").and_then(Value::as_bool) == Some(true) || state == Some("aborted");
            if aborted {
                effects=Value::Null;
                before_hash.clear();
                latest = None;
            } else if state == Some("pending") {
                before_hash = o.get("before_hash").and_then(Value::as_str).unwrap_or("").to_owned();
                effects=o.get("effects").cloned().unwrap_or(Value::Null);
                latest = Some(EntryState::Pending {
                    ph: entry_ph.to_string(),
                    before: o.get("before_hash").and_then(Value::as_str).unwrap_or("").to_string(),
                    after: o.get("hash").and_then(Value::as_str).unwrap_or("").to_string(),
                    summary: o.get("summary").and_then(Value::as_str).unwrap_or("적용됨").to_string(),
                });
            } else {
                if let Some(b)=o.get("before_hash").and_then(Value::as_str){before_hash=b.to_owned();}
                if let Some(v)=o.get("effects"){effects=v.clone();}
                latest = Some(EntryState::Committed {
                    after: o.get("hash").and_then(Value::as_str).unwrap_or("").to_owned(),
                    ph: entry_ph.to_string(),
                    summary: o.get("summary").and_then(Value::as_str).unwrap_or("적용됨").to_string(),
                });
            }
        }
    }
    match latest {
        None => Ok(None),
        Some(EntryState::Committed { ph, summary, after }) => {
            if ph != payload_hash {
                Ok(Some(AppliedMatch::DifferentPayload))
            } else {
                if !after.is_empty() && graph::file_fingerprint(graph_path).as_deref() != Some(&after) {
                    if !before_hash.is_empty() && graph::file_fingerprint(graph_path).as_deref() == Some(&before_hash) {
                        return Err(Error::graph("요청 이전 상태로 되돌아간 그래프입니다. 자동 재적용하지 않습니다"));
                    }
                    if let Some(records)=effects.as_object(){
                        let ids:Vec<_>=records.keys().cloned().collect();
                        let current=load(graph_path)?;
                        if crate::workspace::record_hashes(&current,&ids)==effects{
                            return Ok(Some(AppliedMatch::SamePayload(summary,false)))
                        }
                        if ids.iter().any(|id|current.get(id).is_none()){
                            return Err(Error::graph("적용 기록이 현재 그래프에서 사라졌습니다. 재검증 필요"))
                        }
                    }
                    return Ok(Some(AppliedMatch::SamePayload(format!("과거 적용 이력만 확인 · 현재 그래프 변경됨, 결과 재검증 필요 · {summary}"),true)));
                }
                Ok(Some(AppliedMatch::SamePayload(summary,false)))
            }
        }
        Some(EntryState::Pending { ph, before, after, summary }) => {
            let cur_hash = graph::file_fingerprint(graph_path).unwrap_or_default();
            if !after.is_empty() && after != before && cur_hash == after {
                if !dry_run {
                    append_committed_entry(&p, graph_key, request_id, &ph, &summary, &after)?;
                }
                if ph != payload_hash {
                    Ok(Some(AppliedMatch::DifferentPayload))
                } else {
                    Ok(Some(AppliedMatch::SamePayload(summary,false)))
                }
            } else if !before.is_empty() && cur_hash == before {
                // Graph never moved past `before_hash`: the earlier attempt failed before rename.
                Ok(None)
            } else {
                Err(Error::graph(format!(
                    "멱등성 로그({})에 미완료 pending 요청 `{request_id}`가 남아 있고 그래프 지문({cur_hash})이 바뀌어 쓰기를 중단했습니다.",
                    p.display()
                )))
            }
        }
    }
}

/// Pre-flight check against `RLIMIT_FSIZE` so we fail closed with `EFBIG` BEFORE writing a single
/// partial byte (critical both when `current_len > RLIMIT_FSIZE`, where `ftruncate` would also fail
/// with `EFBIG`, and on `UF_APPEND` append-only logs where truncation is forbidden).
fn check_fsize_budget(path: &Path, current_len: u64, add_len: usize) -> Result<()> {
    #[cfg(unix)]
    {
        let mut rl = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: `rl` is a valid stack-allocated `libc::rlimit`.
        if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut rl) } == 0 && rl.rlim_cur != libc::RLIM_INFINITY {
            let limit = rl.rlim_cur as u64;
            if current_len.saturating_add(add_len as u64) > limit {
                return Err(Error::os(&std::io::Error::from_raw_os_error(libc::EFBIG), path));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = (path, current_len, add_len);
    Ok(())
}

/// Before mutating `graph_path`, seals or aborts any earlier unsealed `pending` WAL entry whose
/// `before_hash`/`after_hash` matches the current graph on disk. Propagates write failures cleanly
/// without corrupting `applied.jsonl` or advancing `graph.jsonl`.
fn reconcile_pending_entries(graph_path: &str, graph_key: &str, cur_hash: &str) -> Result<()> {
    if cur_hash.is_empty() {
        return Ok(());
    }
    let p = applied_log_path(graph_path);
    let Ok(text) = fs::read_to_string(&p) else { return Ok(()) };
    let mut states: IndexMap<String, Option<(String, String, String, String)>> = IndexMap::new();
    for line in base::split_jsonl_lines(&text) {
        let trimmed = base::strip(line);
        let Ok(Value::Object(o)) = serde_json::from_str::<Value>(trimmed) else { continue };
        let Some(rid) = o.get("request_id").and_then(Value::as_str) else { continue };
        let Some(gk) = o.get("graph").and_then(Value::as_str) else { continue };
        if !same_store(gk, graph_key) {
            continue;
        }
        let state = o.get("state").and_then(Value::as_str);
        let aborted = o.get("aborted").and_then(Value::as_bool) == Some(true) || state == Some("aborted");
        if aborted || state != Some("pending") {
            states.insert(rid.to_string(), None);
        } else {
            let ph = o.get("payload_hash").and_then(Value::as_str).unwrap_or("").to_string();
            let before = o.get("before_hash").and_then(Value::as_str).unwrap_or("").to_string();
            let after = o.get("hash").and_then(Value::as_str).unwrap_or("").to_string();
            let summary = o.get("summary").and_then(Value::as_str).unwrap_or("적용됨").to_string();
            states.insert(rid.to_string(), Some((ph, before, after, summary)));
        }
    }
    for (rid, pend) in states {
        if let Some((ph, before, after, summary)) = pend {
            if !after.is_empty() && after != before && cur_hash == after {
                append_committed_entry(&p, graph_key, &rid, &ph, &summary, &after)?;
            } else if !before.is_empty() && cur_hash == before {
                append_aborted_entry(&p, graph_key, &rid, &ph)?;
            } else {
                return Err(Error::graph(format!("미완료 요청 {rid}의 전후 상태가 모두 불일치 · 기록 보존 후 쓰기 중단")));
            }
        }
    }
    Ok(())
}

/// Opens `.graph/applied.jsonl` for append BEFORE committing the staged graph rename (so unwritable
/// dirs, read-only files, directory collisions, or `EFBIG`/`RLIMIT_FSIZE` write failures abort with
/// 0 mutations to `graph.jsonl`, while `UF_APPEND` append-only logs succeed via pure append).
fn open_applied_for_append(graph_path: &str) -> Result<(fs::File, std::path::PathBuf, u64, bool)> {
    let p = applied_log_path(graph_path);
    sessions::make_dir(graph_path, &p)?;
    if p.is_dir() {
        return Err(Error::cli(format!("멱등성 로그 경로가 폴더여서 기록할 수 없습니다: {}", p.display())));
    }
    let needs_leading_nl = fs::read(&p).ok().is_some_and(|b| !b.is_empty() && !b.ends_with(b"\n"));
    let fh = OpenOptions::new().create(true).append(true).open(&p).map_err(|e| Error::os(&e, &p))?;
    let old_len = fh.metadata().map(|m| m.len()).unwrap_or(0);
    Ok((fh, p, old_len, needs_leading_nl))
}

fn format_wal_line(needs_leading_nl: bool, obj: &Value) -> String {
    let entry = base::dumps(obj, false);
    let mut buf = String::with_capacity(entry.len() + 2);
    if needs_leading_nl {
        buf.push('\n');
    }
    buf.push_str(&entry);
    buf.push('\n');
    buf
}

fn append_pending_entry(
    mut fh: fs::File,
    path: &Path,
    old_len: u64,
    needs_leading_nl: bool,
    graph_key: &str,
    request_id: &str,
    payload_hash: &str,
    summary: &str,
    before_hash: &str,
    after_hash: &str,
    effects: &Value,
) -> Result<String> {
    let ts = base::now_iso();
    let pending_buf = format_wal_line(
        needs_leading_nl,
        &json!({
            "t": ts,
            "graph": graph_key,
            "request_id": request_id,
            "payload_hash": payload_hash,
            "before_hash": before_hash,
            "effects": effects,
            "hash": after_hash,
            "summary": summary,
            "state": "pending"
        }),
    );
    let committed_buf = format_wal_line(
        false,
        &json!({
            "t": ts,
            "graph": graph_key,
            "request_id": request_id,
            "payload_hash": payload_hash,
            "hash": after_hash,
            "summary": summary,
            "before_hash": before_hash,
            "effects": effects,
            "state": "committed"
        }),
    );
    // Reserve space for BOTH pending + committed lines up front so we never write a partial line
    // or leave an unsealable pending entry under RLIMIT_FSIZE.
    check_fsize_budget(path, old_len, pending_buf.len() + committed_buf.len())?;
    if let Err(e) = fh.write_all(pending_buf.as_bytes()).and_then(|_| fh.sync_all()) {
        let _ = fh.set_len(old_len);
        return Err(Error::os(&e, path));
    }
    Ok(committed_buf)
}

fn write_wal_buf(path: &Path, buf: &str) -> Result<()> {
    let mut fh = OpenOptions::new().create(true).append(true).open(path).map_err(|e| Error::os(&e, path))?;
    let old_len = fh.metadata().map(|m| m.len()).unwrap_or(0);
    check_fsize_budget(path, old_len, buf.len())?;
    if let Err(e) = fh.write_all(buf.as_bytes()).and_then(|_| fh.sync_all()) {
        let _ = fh.set_len(old_len);
        return Err(Error::os(&e, path));
    }
    Ok(())
}

fn append_committed_entry(
    path: &Path,
    graph_key: &str,
    request_id: &str,
    payload_hash: &str,
    summary: &str,
    after_hash: &str,
) -> Result<()> {
    let needs_leading_nl = fs::read(path).ok().is_some_and(|b| !b.is_empty() && !b.ends_with(b"\n"));
    let buf = format_wal_line(
        needs_leading_nl,
        &json!({
            "t": base::now_iso(),
            "graph": graph_key,
            "request_id": request_id,
            "payload_hash": payload_hash,
            "hash": after_hash,
            "summary": summary,
            "state": "committed"
        }),
    );
    write_wal_buf(path, &buf)
}

fn append_aborted_entry(path: &Path, graph_key: &str, request_id: &str, payload_hash: &str) -> Result<()> {
    let needs_nl = fs::read(path).ok().is_some_and(|b| !b.is_empty() && !b.ends_with(b"\n"));
    let buf = format_wal_line(
        needs_nl,
        &json!({
            "t": base::now_iso(),
            "graph": graph_key,
            "request_id": request_id,
            "payload_hash": payload_hash,
            "state": "aborted",
            "aborted": true
        }),
    );
    write_wal_buf(path, &buf)
}

fn rollback_applied_entry(path: &Path, old_len: u64, graph_key: &str, request_id: &str, payload_hash: &str) {
    if let Ok(fh) = OpenOptions::new().write(true).open(path) {
        if fh.set_len(old_len).is_ok() {
            return;
        }
    }
    // Under UF_APPEND where truncate is forbidden, record a compensating abort marker (guarded by
    // `check_fsize_budget` so it never writes a truncated JSON line).
    let _ = append_aborted_entry(path, graph_key, request_id, payload_hash);
}

fn prune_applied_log(path: &Path) {
    // Best-effort bounded pruning when the log grows large (skipped silently if e.g. UF_APPEND prevents rename).
    if let Ok(text) = fs::read_to_string(path) {
        let raw_lines: Vec<&str> = base::split_jsonl_lines(&text).into_iter().filter(|l| !base::strip(l).is_empty()).collect();
        if raw_lines.len() > MAX_APPLIED_IDS * 2 {
            // Keep only the latest committed entry per (graph, request_id) up to MAX_APPLIED_IDS.
            let mut latest_by_key: IndexMap<(String, String), String> = IndexMap::new();
            for line in &raw_lines {
                let Ok(Value::Object(o)) = serde_json::from_str::<Value>(line) else { return };
                let Some(gk) = o.get("graph").and_then(Value::as_str) else { return };
                let Some(rid) = o.get("request_id").and_then(Value::as_str) else { return };
                let state = o.get("state").and_then(Value::as_str);
                let aborted = o.get("aborted").and_then(Value::as_bool) == Some(true) || state == Some("aborted");
                let key = (gk.to_string(), rid.to_string());
                if aborted {
                    latest_by_key.shift_remove(&key);
                } else {
                    latest_by_key.shift_remove(&key);
                    latest_by_key.insert(key, (*line).to_string());
                }
            }
            let all: Vec<String> = latest_by_key.into_values().collect();
            let start = all.len().saturating_sub(MAX_APPLIED_IDS);
            let kept = &all[start..];
            let pruned = format!("{}\n", kept.join("\n"));
            let tmp = path.parent().unwrap().join(format!(".applied.prune.{}", std::process::id()));
            if check_fsize_budget(&tmp, 0, pruned.len()).is_ok() && fs::write(&tmp, &pruned).is_ok() {
                if fs::rename(&tmp, path).is_err() {
                    let _ = fs::remove_file(&tmp);
                }
            } else {
                let _ = fs::remove_file(&tmp);
            }
        }
    }
}

fn reject_unknown_fields(o: &Map<String, Value>, allowed: &[&str], ctx: &str, extra_hint: &str) -> Result<()> {
    for k in o.keys() {
        if !allowed.contains(&k.as_str()) {
            let tail = if extra_hint.is_empty() { String::new() } else { format!(" — {extra_hint}") };
            return Err(Error::cli(format!("{ctx}: 알 수 없는 필드 `{k}` (허용: {}){tail}", allowed.join(", "))));
        }
    }
    Ok(())
}

// --- JSON field extractors --------------------------------------------------------------------

fn get_str(o: &Map<String, Value>, k: &str, ctx: &str) -> Result<Option<String>> {
    match o.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(base::strip(s).to_string()).filter(|x| !x.is_empty())),
        Some(_) => Err(Error::cli(format!("{ctx}.{k}: 문자열이어야 합니다"))),
    }
}

fn get_str_strict_nonempty(o: &Map<String, Value>, k: &str, ctx: &str) -> Result<Option<String>> {
    match o.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let t = base::strip(s);
            if t.is_empty() {
                return Err(Error::cli(format!("{ctx}.{k}: 빈 문자열은 허용되지 않습니다")));
            }
            Ok(Some(t.to_string()))
        }
        Some(_) => Err(Error::cli(format!("{ctx}.{k}: 문자열이어야 합니다"))),
    }
}

fn get_bool(o: &Map<String, Value>, k: &str, ctx: &str) -> Result<bool> {
    match o.get(k) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(Error::cli(format!("{ctx}.{k}: 불리언(true/false)이어야 합니다"))),
    }
}

fn get_str_list(o: &Map<String, Value>, k: &str, ctx: &str, require_nonempty_if_present: bool) -> Result<Vec<String>> {
    match o.get(k) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(s)) => {
            let parts: Vec<String> = s.split(',').map(base::strip).filter(|x| !x.is_empty()).map(str::to_string).collect();
            if require_nonempty_if_present && parts.is_empty() {
                return Err(Error::cli(format!("{ctx}.{k}: 비어 있습니다")));
            }
            Ok(parts)
        }
        Some(Value::Array(a)) => {
            let mut out = Vec::new();
            for (idx, item) in a.iter().enumerate() {
                let Some(s) = item.as_str() else {
                    return Err(Error::cli(format!("{ctx}.{k}[{idx}]: 문자열이어야 합니다")));
                };
                let t = base::strip(s);
                if !t.is_empty() {
                    out.push(t.to_string());
                }
            }
            if require_nonempty_if_present && out.is_empty() {
                return Err(Error::cli(format!("{ctx}.{k}: 유효한 항목이 하나 이상 필요합니다")));
            }
            Ok(out)
        }
        Some(_) => Err(Error::cli(format!("{ctx}.{k}: 문자열 또는 문자열 배열이어야 합니다"))),
    }
}

/// `remove_ref`: a non-empty array of non-empty strings, each kept whole (unlike `get_str_list`,
/// never split on commas — the entry to drop may itself be a legacy comma-joined string).
fn get_remove_ref(o: &Map<String, Value>, ctx: &str) -> Result<Vec<String>> {
    let Some(v) = o.get("remove_ref") else { return Ok(Vec::new()) };
    let Some(arr) = v.as_array() else {
        return Err(Error::cli(format!(
            "{ctx}.remove_ref: 지울 ref 항목의 배열이어야 합니다 (예: [\"logs/a.md\"], 쉼표로 나누지 않음)"
        )));
    };
    if arr.is_empty() {
        return Err(Error::cli(format!("{ctx}.remove_ref: 비어 있습니다 (지울 항목을 하나 이상 지정하세요)")));
    }
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(s) = item.as_str() else {
            return Err(Error::cli(format!("{ctx}.remove_ref[{idx}]: 문자열이어야 합니다")));
        };
        let t = base::strip(s);
        if t.is_empty() {
            return Err(Error::cli(format!("{ctx}.remove_ref[{idx}]: 빈 문자열은 허용되지 않습니다")));
        }
        out.push(t.to_string());
    }
    Ok(out)
}

fn get_shows(o: &Map<String, Value>, ctx: &str) -> Result<Vec<Show>> {
    let Some(v) = o.get("shows").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let Some(arr) = v.as_array() else {
        return Err(Error::cli(format!("{ctx}.shows: 배열이어야 합니다")));
    };
    let mut out = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        match item {
            Value::String(s) => out.push(parse_show(s)?),
            Value::Object(m) => {
                let sctx = format!("{ctx}.shows[{idx}]");
                let dir = get_str(m, "dir", &sctx)?
                    .ok_or_else(|| Error::cli(format!("{sctx}.dir: supports|weakens|context 중 하나가 필요합니다")))?;
                if !graph::SHOWS_DIRECTIONS.contains(&dir.as_str()) {
                    return Err(Error::cli(format!("{sctx}.dir: `{dir}`는 supports|weakens|context 중 하나여야 합니다")));
                }
                let path = get_str(m, "path", &sctx)?
                    .ok_or_else(|| Error::cli(format!("{sctx}.path: 경로가 필요합니다")))?;
                let caption = get_str(m, "caption", &sctx)?.unwrap_or_default();
                out.push(Show { dir, path, caption });
            }
            _ => return Err(Error::cli(format!("{ctx}.shows[{idx}]: 객체 또는 `dir|path|caption` 문자열이어야 합니다"))),
        }
    }
    Ok(out)
}

fn get_replaces(o: &Map<String, Value>, ctx: &str) -> Result<Vec<Replace>> {
    let Some(v) = o.get("replaces").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let Some(arr) = v.as_array() else {
        return Err(Error::cli(format!("{ctx}.replaces: 배열이어야 합니다")));
    };
    let mut out = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        match item {
            Value::String(s) => out.push(parse_replace(s)?),
            Value::Object(m) => {
                let rctx = format!("{ctx}.replaces[{idx}]");
                let id = get_str(m, "id", &rctx)?
                    .map(|s| clean_id(&s))
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| Error::cli(format!("{rctx}.id: 대체할 id가 필요합니다")))?;
                let why = get_str(m, "why", &rctx)?;
                out.push(Replace { id, why });
            }
            _ => return Err(Error::cli(format!("{ctx}.replaces[{idx}]: 문자열 또는 {{\"id\":…}} 객체여야 합니다"))),
        }
    }
    Ok(out)
}

// --- transactional execution ------------------------------------------------------------------

pub struct ApplyResult {
    pub duplicate: bool,
    pub unverified: bool,
    pub dry_run: bool,
    pub lines: Vec<String>,
    pub warnings: Vec<String>,
    pub hints: Vec<String>,
    pub touched_ids: Vec<String>,
    pub primary_id: Option<String>,
    pub outcomes: Vec<String>,
    pub after_hash: Option<String>,
}

pub fn execute(graph_path: &str, payload: &Value, dry_run: bool, in_conv: Option<&str>) -> Result<ApplyResult> {
    execute_with_origin(graph_path,payload,dry_run,in_conv,None)
}

pub fn execute_with_origin(graph_path:&str,payload:&Value,dry_run:bool,in_conv:Option<&str>,origin:Option<Map<String,Value>>)->Result<ApplyResult>{
    let Some(root) = payload.as_object() else {
        return Err(Error::cli("apply 입력은 최상위 JSON 객체여야 합니다 (`rgraph apply --schema` 참고)"));
    };
    reject_unknown_fields(root, &["request_id", "expect_hash", "ops"], "payload", "`rgraph apply --schema` 참고")?;
    let request_id = get_str_strict_nonempty(root, "request_id", "payload")?;
    let expect_hash = get_str_strict_nonempty(root, "expect_hash", "payload")?;
    let ops = root
        .get("ops")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::cli("`ops` 배열이 필요합니다 (`rgraph apply --schema` 참고)"))?;
    if ops.is_empty() {
        return Err(Error::cli("`ops` 배열이 비어 있습니다 (하나 이상의 연산을 지정하세요)"));
    }

    let graph_key = base::realpath(Path::new(graph_path)).to_string_lossy().into_owned();
    let payload_hash = base::sha1_hex(base::dumps(&Value::Array(ops.clone()), true).as_bytes())[..16].to_string();

    let origin=origin.unwrap_or_else(||if !dry_run && ops.iter().any(|v|matches!(v["op"].as_str(),Some("outcome"|"outcome_amend"))){crate::workspace::origin(graph_path)}else{Map::new()});
    // Pure read-only dry-run never touches disk (no `.graph/` creation or lock file).
    let _lock = if dry_run { None } else { Some(graph::lock_for(graph_path)?) };
    if let Some(ref rid) = request_id {
        match find_applied_request(graph_path, &graph_key, rid, &payload_hash, dry_run)? {
            Some(AppliedMatch::SamePayload(prev,unverified)) => {
                return Ok(ApplyResult {
                    duplicate: true,
                    unverified,
                    dry_run,
                    lines: vec![format!("이미 적용된 요청 `{rid}` — 중복 실행 생략 ({prev})")],
                    warnings: Vec::new(),
                    hints: Vec::new(),
                    touched_ids: Vec::new(),
                    primary_id: None,
                    outcomes: Vec::new(),
                    after_hash: graph::file_fingerprint(graph_path),
                });
            }
            Some(AppliedMatch::DifferentPayload) => {
                return Err(Error::cli(format!(
                    "request_id `{rid}`는 이 그래프에서 이미 다른 연산 본문으로 적용되었습니다. 새 request_id를 지정하세요."
                )));
            }
            None => {}
        }
    }
    if let Some(ref raw_h) = expect_hash {
        let want = splice::validate_fingerprint(raw_h, "expect_hash")?;
        let cur = graph::file_fingerprint(graph_path).unwrap_or_default();
        if cur != want {
            return Err(Error::cli(format!(
                "{} 내용이 그동안 바뀌었습니다 (기대 `{want}`, 현재 `{cur}`). 최신 상태를 다시 확인하세요.",
                base::pathstr(graph_path)
            )));
        }
    }

    let mut g = load(graph_path)?;
    g.ensure_clean()?;

    let mut lines: Vec<String> = Vec::new();
    let mut touched_set: IndexSet<String> = IndexSet::new();
    let mut primary_candidates: Vec<String> = Vec::new();
    let mut done_works: Vec<String> = Vec::new();
    let mut new_works: Vec<String> = Vec::new();
    let mut started_works: IndexSet<String> = IndexSet::new();
    let mut amended_outcomes: Vec<(String, usize)> = Vec::new();
    let mut new_outcomes: Vec<(String, usize)> = Vec::new();
    let mut positioned_questions: HashSet<String> = HashSet::new();
    let mut check_title_ids: HashSet<String> = HashSet::new();
    let mut check_text_ids: HashSet<String> = HashSet::new();
    let mut extra_warn_ids: IndexSet<String> = IndexSet::new();
    let mut compact_qs: IndexSet<String> = IndexSet::new();
    let mut amend_warns: Vec<String> = Vec::new();
    let contrary_before = contrary_counts(&g);
    let mut status_set: HashSet<String> = HashSet::new();

    for (idx, item) in ops.iter().enumerate() {
        let ctx = format!("ops[{idx}]");
        let Some(o) = item.as_object() else {
            return Err(Error::cli(format!("{ctx}: JSON 객체여야 합니다")));
        };
        let op = get_str(o, "op", &ctx)?.ok_or_else(|| {
            Error::cli(format!("{ctx}.op: add|outcome|outcome_amend|set|position|position_amend 중 하나가 필요합니다"))
        })?;
        let now_ts = base::now_iso();
        let today = base::today();

        match op.as_str() {
            "add" => {
                reject_unknown_fields(
                    o,
                    &[
                        "op", "kind", "id", "title", "text", "under", "status", "at", "need", "expect",
                        "by", "why", "on", "uses", "was", "replaces", "ref", "body", "detail",
                        "append_detail", "supported_by", "weakened_by",
                    ],
                    &ctx,
                    "",
                )?;
                let raw_kind = get_str(o, "kind", &ctx)?
                    .ok_or_else(|| Error::cli(format!("{ctx}.kind: question|claim|work|decision 중 하나가 필요합니다")))?;
                let spec = graph::kind(&raw_kind)
                    .ok_or_else(|| Error::cli(format!("{ctx}.kind: 알 수 없는 종류 `{raw_kind}`")))?;
                let id = clean_id(
                    &get_str(o, "id", &ctx)?
                        .ok_or_else(|| Error::cli(format!("{ctx}.id: 소문자 kebab-case id가 필요합니다")))?,
                );
                if g.resolve(&id).is_some() {
                    return Err(Error::cli(format!("{ctx}.id: `{id}`는 이미 그래프에 있습니다 (`op: \"set\"`을 쓰세요)")));
                }
                let mut r = Record::empty(spec.name, &id);
                r.status = get_str(o, "status", &ctx)?.unwrap_or_else(|| spec.default_status.to_string());
                r.at = get_str(o, "at", &ctx)?.unwrap_or_else(|| today.clone());
                r.ts = Some(now_ts);
                if let Some(conv) = in_conv {
                    r.in_conv = Some(conv.to_string());
                }
                r.title = get_str(o, "title", &ctx)?;
                r.text = get_str(o, "text", &ctx)?.unwrap_or_default();
                r.under = get_str(o, "under", &ctx)?.map(|u| clean_id(&u)).filter(|s| !s.is_empty());
                r.need = get_str(o, "need", &ctx)?;
                r.expect = get_str(o, "expect", &ctx)?;
                r.by = get_str(o, "by", &ctx)?;
                r.why = get_str(o, "why", &ctx)?;
                r.body = get_str(o, "body", &ctx)?;
                r.detail = get_str(o, "detail", &ctx)?;
                for raw in get_str_list(o, "append_detail", &ctx, false)? {
                    let line = if raw.starts_with('[') { raw } else { format!("[{today}] {raw}") };
                    append_detail_line(&mut r, &line);
                }
                push_unique(&mut r.on, &get_str_list(o, "on", &ctx, false)?, true);
                push_unique(&mut r.uses, &get_str_list(o, "uses", &ctx, false)?, true);
                push_unique(&mut r.was, &get_str_list(o, "was", &ctx, false)?, true);
                push_refs(&mut r.refs, &get_str_list(o, "ref", &ctx, false)?, graph_path);
                r.replaces = get_replaces(o, &ctx)?;
                let explicit_status = get_str(o, "status", &ctx)?.is_some();
                if explicit_status {
                    status_set.insert(id.clone());
                }

                if r.kind == "Work" {
                    new_works.push(id.clone());
                    started_works.insert(id.clone());
                }
                insert_record(&mut g, r);

                let sup_by = get_str_list(o, "supported_by", &ctx, true)?;
                let wk_by = get_str_list(o, "weakened_by", &ctx, true)?;
                let linked = attach_claim_evidence_specs(&mut g, &id, &sup_by, &wk_by)
                    .map_err(|e| Error::cli(format!("{ctx}: {}", e.msg)))?;
                if !explicit_status && !linked.is_empty() {
                    match g.supports_weakens(&id) {
                        (s, 0) if s > 0 => g.records.get_mut(&id).unwrap().status = "supported".to_string(),
                        (0, w) if w > 0 => g.records.get_mut(&id).unwrap().status = "weakened".to_string(),
                        _ => {}
                    }
                }
                let final_status = g.records[&id].status.clone();
                touched_set.insert(id.clone());
                primary_candidates.push(id.clone());
                check_title_ids.insert(id.clone());
                check_text_ids.insert(id.clone());
                lines.push(format!("추가함: {} `{id}` [{final_status}]", spec.name));
                for (wid, out_num, oid, dir) in linked {
                    touched_set.insert(wid.clone());
                    let otag = oid.map_or_else(|| format!("#{out_num}"), |x| format!("#{out_num}({x})"));
                    lines.push(format!("  근거 연결: Work `{wid}` outcome {otag} → {dir} `{id}`"));
                }
            }
            "outcome" => {
                let hint = if o.contains_key("status") {
                    "완료 표시는 `\"done\": true`를 쓰세요"
                } else {
                    ""
                };
                reject_unknown_fields(
                    o,
                    &["op", "work", "text", "at", "done", "supports", "weakens", "shows", "ref", "detail"],
                    &ctx,
                    hint,
                )?;
                let want = clean_id(
                    &get_str(o, "work", &ctx)?
                        .ok_or_else(|| Error::cli(format!("{ctx}.work: Work id가 필요합니다")))?,
                );
                let body = get_str(o, "text", &ctx)?
                    .ok_or_else(|| Error::cli(format!("{ctx}.text: outcome 문장이 필요합니다")))?;
                let id = g
                    .resolve(&want)
                    .ok_or_else(|| Error::cli(format!("{ctx}.work: `{want}`가 그래프에 없습니다")))?
                    .to_string();
                if g.records[&id].kind != "Work" {
                    return Err(Error::cli(format!("{ctx}.work: `{id}`는 Work가 아닙니다 ({})", g.records[&id].kind)));
                }
                let at = get_str(o, "at", &ctx)?.unwrap_or_else(|| today.clone());
                let sup = get_str_list(o, "supports", &ctx, true)?;
                let wk = get_str_list(o, "weakens", &ctx, true)?;
                let mut incoming_bears = Vec::new();
                for c in sup {
                    incoming_bears.push(Bear { dir: "supports".to_string(), claim: clean_id(&c) });
                }
                for c in wk {
                    incoming_bears.push(Bear { dir: "weakens".to_string(), claim: clean_id(&c) });
                }
                let mut bears = Vec::new();
                push_unique_bears(&mut bears, incoming_bears, &g);
                let mut incoming_shows = get_shows(o, &ctx)?;
                let show_notes = normalize_shows(&mut incoming_shows, graph_path);
                let mut shows = Vec::new();
                push_shows(&mut shows, incoming_shows);
                let refs = get_str_list(o, "ref", &ctx, false)?;
                let detail = get_str(o, "detail", &ctx)?;
                let done = get_bool(o, "done", &ctx)?;

                let rec = g.records.get_mut(&id).unwrap();
                let oid = rec.next_outcome_id();
                let new_o = Outcome {
                    extra: crate::workspace::stamp(origin.clone()),
                    id: Some(oid.clone()),
                    at: at.clone(),
                    ts: Some(now_ts),
                    text: body.clone(),
                    bears: bears.clone(),
                    shows,
                };
                let new_h = graph::outcome_hash(&new_o);
                rec.outcomes.push(new_o);
                new_outcomes.push((id.clone(), rec.outcomes.len() - 1));
                push_refs(&mut rec.refs, &refs, graph_path);
                if let Some(d) = detail {
                    append_detail_line(rec, &format!("[{at}] {d}"));
                }
                if done {
                    rec.status = "done".to_string();
                    done_works.push(id.clone());
                }
                let status = rec.status.clone();
                let count = rec.outcomes.len();
                for b in &bears {
                    extra_warn_ids.insert(b.claim.clone());
                }
                touched_set.insert(id.clone());
                primary_candidates.push(id.clone());
                lines.push(format!("outcome 추가함: `{id}` [{status}] ({at}, #{count} `{oid}` [{new_h}])"));
                lines.extend(show_notes.into_iter().map(|n| format!("  {n}")));
            }
            "outcome_amend" => {
                let hint = if o.contains_key("status") {
                    "완료 표시는 `\"done\": true`를 쓰세요"
                } else {
                    ""
                };
                reject_unknown_fields(
                    o,
                    &[
                        "op", "work", "target", "expect_hash", "text", "at", "done",
                        "no_keep_detail", "supports", "weakens", "unlink", "shows", "ref", "detail",
                    ],
                    &ctx,
                    hint,
                )?;
                let want = clean_id(
                    &get_str(o, "work", &ctx)?
                        .ok_or_else(|| Error::cli(format!("{ctx}.work: Work id가 필요합니다")))?,
                );
                let target_spec = match o.get("target") {
                    Some(Value::String(s)) if !base::strip(s).is_empty() => base::strip(s).to_string(),
                    Some(Value::Number(n)) => n.to_string(),
                    _ => return Err(Error::cli(format!("{ctx}.target: 수정할 outcome id(예: `o1`) 또는 1부터 번호가 필요합니다"))),
                };
                let expect_h = get_str_strict_nonempty(o, "expect_hash", &ctx)?;
                let id = g
                    .resolve(&want)
                    .ok_or_else(|| Error::cli(format!("{ctx}.work: `{want}`가 그래프에 없습니다")))?
                    .to_string();
                if g.records[&id].kind != "Work" {
                    return Err(Error::cli(format!("{ctx}.work: `{id}`는 Work가 아닙니다 ({})", g.records[&id].kind)));
                }
                let len = g.records[&id].outcomes.len();
                if len == 0 {
                    return Err(Error::cli(format!("{ctx}.work: `{id}`에 수정할 outcome이 없습니다")));
                }
                let out_idx = if target_spec.eq_ignore_ascii_case("latest") {
                    if len > 1 && expect_h.is_none() {
                        return Err(Error::cli(format!(
                            "{ctx}.target: `{id}`에 outcome이 {len}건 있습니다. outcome id/번호 또는 `expect_hash`를 지정하세요"
                        )));
                    }
                    len - 1
                } else {
                    g.records[&id].find_outcome_index(&target_spec).ok_or_else(|| {
                        Error::cli(format!("{ctx}.target: `{id}`에 outcome `{target_spec}`가 없습니다"))
                    })?
                };
                if let Some(ref want_h) = expect_h {
                    let cur_h = graph::outcome_hash(&g.records[&id].outcomes[out_idx]);
                    if want_h.len() < 4 || !cur_h.starts_with(want_h.as_str()) {
                        return Err(Error::cli(format!(
                            "{ctx}.expect_hash: `{id}` outcome #{} 내용이 그동안 바뀌었습니다 (기대 `{want_h}`, 현재 `{cur_h}`)",
                            out_idx + 1
                        )));
                    }
                }
                let body_opt = get_str(o, "text", &ctx)?;
                let sup = get_str_list(o, "supports", &ctx, true)?;
                let wk = get_str_list(o, "weakens", &ctx, true)?;
                let mut incoming_bears = Vec::new();
                for c in sup {
                    incoming_bears.push(Bear { dir: "supports".to_string(), claim: clean_id(&c) });
                }
                for c in wk {
                    incoming_bears.push(Bear { dir: "weakens".to_string(), claim: clean_id(&c) });
                }
                let mut incoming_shows = get_shows(o, &ctx)?;
                let show_notes = normalize_shows(&mut incoming_shows, graph_path);
                let refs = get_str_list(o, "ref", &ctx, false)?;
                let detail = get_str(o, "detail", &ctx)?;
                let done = get_bool(o, "done", &ctx)?;
                let no_keep_detail = get_bool(o, "no_keep_detail", &ctx)?;
                let unlink: Vec<String> = get_str_list(o, "unlink", &ctx, true)?.iter().map(|c| clean_id(c)).collect();
                if body_opt.is_none()
                    && incoming_bears.is_empty()
                    && unlink.is_empty()
                    && incoming_shows.is_empty()
                    && refs.is_empty()
                    && detail.is_none()
                    && !done
                {
                    return Err(Error::cli(format!("{ctx}: outcome_amend에 수정할 필드가 없습니다")));
                }

                unlink_claims(&mut g, &id, out_idx, &unlink, &format!("{ctx}.unlink"))?;
                extra_warn_ids.extend(unlink.iter().filter_map(|c| g.resolve(c)).map(str::to_string));
                let mut merged = g.records[&id].outcomes[out_idx].bears.clone();
                push_unique_bears(&mut merged, incoming_bears, &g);

                let rec = g.records.get_mut(&id).unwrap();
                let target_o = &mut rec.outcomes[out_idx];
                let old_at = target_o.at.clone();
                let old_text = target_o.text.clone();
                let mut text_changed = false;
                if let Some(new_body) = body_opt {
                    if new_body != target_o.text {
                        text_changed = true;
                        crate::workspace::note_amendment(target_o, &origin);
                        target_o.text = new_body;
                    }
                }
                target_o.bears = merged.clone();
                push_shows(&mut target_o.shows, incoming_shows);
                let new_h = graph::outcome_hash(target_o);
                let oid = target_o.id.clone();
                if text_changed && !no_keep_detail {
                    append_detail_line(rec, &format!("[{old_at} outcome #{} 원문] {old_text}", out_idx + 1));
                }
                if text_changed {
                    amended_outcomes.push((id.clone(), out_idx));
                }
                push_refs(&mut rec.refs, &refs, graph_path);
                let detail_at = get_str(o, "at", &ctx)?.unwrap_or_else(|| old_at.clone());
                if let Some(d) = detail {
                    append_detail_line(rec, &format!("[{detail_at}] {d}"));
                }
                if done {
                    rec.status = "done".to_string();
                    done_works.push(id.clone());
                }
                let status = rec.status.clone();
                for b in &merged {
                    extra_warn_ids.insert(b.claim.clone());
                }
                touched_set.insert(id.clone());
                primary_candidates.push(id.clone());
                let otag = oid.map_or_else(|| format!("#{}", out_idx + 1), |x| format!("#{} `{x}`", out_idx + 1));
                lines.push(format!("outcome 수정함: `{id}` [{status}] ({otag} [{new_h}])"));
                lines.extend(show_notes.into_iter().map(|n| format!("  {n}")));
            }
            "set" => {
                reject_unknown_fields(
                    o,
                    &[
                        "op", "id", "title", "text", "under", "status", "at", "need", "expect",
                        "by", "why", "on", "uses", "was", "replaces", "ref", "remove_ref", "remove_uses", "body", "detail",
                        "append_detail", "supported_by", "weakened_by",
                    ],
                    &ctx,
                    "",
                )?;
                let want = clean_id(
                    &get_str(o, "id", &ctx)?
                        .ok_or_else(|| Error::cli(format!("{ctx}.id: 수정할 기록 id가 필요합니다")))?,
                );
                let remove_ref = get_remove_ref(o, &ctx)?;
                let rm_uses: Vec<String> = get_str_list(o, "remove_uses", &ctx, true)?.iter().map(|u| clean_id(u)).collect();
                let id = g
                    .resolve(&want)
                    .ok_or_else(|| Error::cli(format!("{ctx}.id: `{want}`가 그래프에 없습니다")))?
                    .to_string();
                for k in o.keys().filter(|k| k.as_str() != "op" && k.as_str() != "id") {
                    if o[k].is_null() {
                        return Err(Error::cli(format!("{ctx}.{k}: null은 허용되지 않습니다")));
                    }
                }
                let incoming_expect = get_str_strict_nonempty(o, "expect", &ctx)?;
                check_expect_immutable(&g.records[&id], incoming_expect.as_deref())
                    .map_err(|e| Error::cli(format!("{ctx}.expect: {}", e.msg)))?;

                let title = get_str_strict_nonempty(o, "title", &ctx)?;
                let text_v = get_str_strict_nonempty(o, "text", &ctx)?;
                let under = get_str_strict_nonempty(o, "under", &ctx)?;
                let status = get_str_strict_nonempty(o, "status", &ctx)?;
                let at = get_str_strict_nonempty(o, "at", &ctx)?;
                let need = get_str_strict_nonempty(o, "need", &ctx)?;
                let by = get_str_strict_nonempty(o, "by", &ctx)?;
                let why = get_str_strict_nonempty(o, "why", &ctx)?;
                let body = get_str_strict_nonempty(o, "body", &ctx)?;
                let detail = get_str_strict_nonempty(o, "detail", &ctx)?;
                let append_details = get_str_list(o, "append_detail", &ctx, o.contains_key("append_detail"))?;
                let on = get_str_list(o, "on", &ctx, o.contains_key("on"))?;
                let uses = get_str_list(o, "uses", &ctx, o.contains_key("uses"))?;
                let was = get_str_list(o, "was", &ctx, o.contains_key("was"))?;
                let refs = get_str_list(o, "ref", &ctx, o.contains_key("ref"))?;
                let replaces = get_replaces(o, &ctx)?;
                if o.contains_key("replaces") && replaces.is_empty() {
                    return Err(Error::cli(format!("{ctx}.replaces: 비어 있습니다")));
                }
                let sup_by = get_str_list(o, "supported_by", &ctx, o.contains_key("supported_by"))?;
                let wk_by = get_str_list(o, "weakened_by", &ctx, o.contains_key("weakened_by"))?;
                let has_effective_change = title.is_some()
                    || text_v.is_some()
                    || under.is_some()
                    || status.is_some()
                    || at.is_some()
                    || need.is_some()
                    || incoming_expect.is_some()
                    || by.is_some()
                    || why.is_some()
                    || body.is_some()
                    || detail.is_some()
                    || !append_details.is_empty()
                    || !on.is_empty()
                    || !uses.is_empty()
                    || !was.is_empty()
                    || !refs.is_empty()
                    || !remove_ref.is_empty()
                    || !rm_uses.is_empty()
                    || !replaces.is_empty()
                    || !sup_by.is_empty()
                    || !wk_by.is_empty();
                if !has_effective_change {
                    return Err(Error::cli(format!("{ctx}: set 연산에 유효한 수정 필드가 없습니다")));
                }
                remove_uses(&mut g, &id, &rm_uses, &format!("{ctx}.remove_uses"))?;

                {
                    let rec = g.records.get_mut(&id).unwrap();
                    if let Some(v) = title.clone() {
                        rec.title = Some(v);
                        check_title_ids.insert(id.clone());
                    }
                    if let Some(v) = text_v.clone() {
                        rec.text = v;
                        check_text_ids.insert(id.clone());
                    }
                    if let Some(v) = under {
                        let u = clean_id(&v);
                        if u.is_empty() {
                            return Err(Error::cli(format!("{ctx}.under: 유효한 상위 질문 id가 필요합니다")));
                        }
                        rec.under = Some(u);
                    }
                    if let Some(v) = status {
                        if v == "running" && rec.status != v {
                            started_works.insert(id.clone());
                        }
                        status_set.insert(id.clone());
                        rec.status = v;
                    }
                    if let Some(v) = at {
                        rec.at = v;
                    }
                    if let Some(v) = need {
                        rec.need = Some(v);
                    }
                    if let Some(v) = incoming_expect {
                        rec.expect = Some(v);
                    }
                    if let Some(v) = by {
                        rec.by = Some(v);
                    }
                    if let Some(v) = why {
                        rec.why = Some(v);
                    }
                    if let Some(v) = body {
                        rec.body = Some(v);
                    }
                    if let Some(v) = detail {
                        rec.detail = Some(v);
                    }
                    for raw in append_details {
                        let line = if raw.starts_with('[') { raw } else { format!("[{today}] {raw}") };
                        append_detail_line(rec, &line);
                    }
                    push_unique(&mut rec.on, &on, true);
                    push_unique(&mut rec.uses, &uses, true);
                    push_unique(&mut rec.was, &was, true);
                    remove_refs(rec, &remove_ref, &format!("{ctx}.remove_ref"))?;
                    push_refs(&mut rec.refs, &refs, graph_path);
                    for rep in replaces {
                        if let Some(existing) = rec.replaces.iter_mut().find(|x| x.id == rep.id) {
                            if rep.why.is_some() {
                                existing.why = rep.why;
                            }
                        } else {
                            rec.replaces.push(rep);
                        }
                    }
                }
                g.reindex();
                let linked = attach_claim_evidence_specs(&mut g, &id, &sup_by, &wk_by)
                    .map_err(|e| Error::cli(format!("{ctx}: {}", e.msg)))?;
                let rec_kind = g.records[&id].kind.clone();
                let rec_status = g.records[&id].status.clone();
                if rec_kind == "Work" && rec_status == "done" {
                    done_works.push(id.clone());
                }
                touched_set.insert(id.clone());
                primary_candidates.push(id.clone());
                lines.push(format!("수정함: {rec_kind} `{id}` [{rec_status}]"));
                for (wid, out_num, oid, dir) in linked {
                    touched_set.insert(wid.clone());
                    let otag = oid.map_or_else(|| format!("#{out_num}"), |x| format!("#{out_num}({x})"));
                    lines.push(format!("  근거 연결: Work `{wid}` outcome {otag} → {dir} `{id}`"));
                }
            }
            "position" => {
                reject_unknown_fields(o, &["op", "question", "text", "hold", "at", "covers"], &ctx, "")?;
                let want = clean_id(
                    &get_str(o, "question", &ctx)?
                        .ok_or_else(|| Error::cli(format!("{ctx}.question: Question id가 필요합니다")))?,
                );
                let id = g
                    .resolve(&want)
                    .ok_or_else(|| Error::cli(format!("{ctx}.question: `{want}`가 그래프에 없습니다")))?
                    .to_string();
                if g.records[&id].kind != "Question" {
                    return Err(Error::cli(format!("{ctx}.question: `{id}`는 Question이 아닙니다 ({})", g.records[&id].kind)));
                }
                let at = get_str(o, "at", &ctx)?.unwrap_or_else(|| today.clone());
                let hold = get_bool(o, "hold", &ctx)?;
                let body_opt = get_str(o, "text", &ctx)?;
                if hold && body_opt.is_some() {
                    return Err(Error::cli(format!(
                        "{ctx}: `hold: true`와 `text`를 동시에 지정할 수 없습니다 (유지는 `hold: true`만, 변경은 `text`만 지정)"
                    )));
                }
                let raw_covers = get_str_list(o, "covers", &ctx, o.contains_key("covers"))?;
                let covers = if raw_covers.is_empty() {
                    g.direct_outcome_refs(&id)
                } else {
                    resolve_covers(&g, &id, &raw_covers, &ctx)?
                };
                if raw_covers.is_empty() && !covers.is_empty() {
                    lines.push(coverage_note(&id, &covers));
                }
                if hold {
                    let rec = g.records.get_mut(&id).unwrap();
                    let Some(last) = rec.positions.last_mut() else {
                        return Err(Error::cli(format!(
                            "{ctx}: `{id}`에 유지할 기존 position이 없습니다 — 먼저 `text`로 입장을 기록하세요"
                        )));
                    };
                    last.reviewed_at = Some(at.clone());
                    last.reviewed_ts = Some(now_ts);
                    merge_covers(&mut last.covers, covers);
                    g.finish_hold(&id);
                    lines.push(format!("position 유지 확인함: `{id}` (확인 {at}, 기존 입장 유지)"));
                } else {
                    let body = body_opt
                        .ok_or_else(|| Error::cli(format!("{ctx}.text: position 문장이 필요합니다 (기존 입장 유지는 `\"hold\": true`)")))?;
                    g.add_position(&id, Dated::new(at.clone(), Some(now_ts), body, covers), !raw_covers.is_empty());
                    let count = g.records[&id].positions.len();
                    lines.push(format!("position 추가함: `{id}` ({at}, 총 {count}건)"));
                }
                positioned_questions.insert(id.clone());
                compact_qs.insert(id.clone());
                touched_set.insert(id.clone());
                primary_candidates.push(id);
            }
            "position_amend" => {
                let hint = if ["hold", "covers", "at"].iter().any(|k| o.contains_key(*k)) {
                    "position_amend는 문장만 고칩니다 (재검토·날짜는 `\"op\": \"position\", \"hold\": true`)"
                } else {
                    ""
                };
                reject_unknown_fields(o, &["op", "question", "target", "text", "expect_hash", "no_keep_detail"], &ctx, hint)?;
                let want = clean_id(
                    &get_str(o, "question", &ctx)?
                        .ok_or_else(|| Error::cli(format!("{ctx}.question: Question id가 필요합니다")))?,
                );
                let target = match o.get("target") {
                    Some(Value::Number(n)) => n.as_u64().and_then(|v| usize::try_from(v).ok()).filter(|v| *v >= 1).map(PositionTarget::Number),
                    Some(Value::String(s)) => parse_position_target(s),
                    _ => None,
                }
                .ok_or_else(|| {
                    Error::cli(format!("{ctx}.target: 1부터 시작하는 position 번호(예: 3 또는 \"3\") 또는 \"latest\"가 필요합니다"))
                })?;
                let body = get_str(o, "text", &ctx)?
                    .ok_or_else(|| Error::cli(format!("{ctx}.text: 새 position 문장이 필요합니다")))?;
                let expect_h = get_str_strict_nonempty(o, "expect_hash", &ctx)?;
                let no_keep_detail = get_bool(o, "no_keep_detail", &ctx)?;
                let id = g
                    .resolve(&want)
                    .ok_or_else(|| Error::cli(format!("{ctx}.question: `{want}`가 그래프에 없습니다")))?
                    .to_string();
                if g.records[&id].kind != "Question" {
                    return Err(Error::cli(format!("{ctx}.question: `{id}`는 Question이 아닙니다 ({})", g.records[&id].kind)));
                }
                let am = amend_position(&mut g, &id, target, &body, expect_h.as_deref(), !no_keep_detail)
                    .map_err(|e| Error::cli(format!("{ctx}: {}", e.msg)))?;
                if am.changed {
                    lines.push(format!("position #{} 수정함: `{id}` ({}, [{}])", am.num, am.at, am.new_hash));
                } else {
                    lines.push(format!("position #{} 변경 없음: `{id}` ({}, [{}])", am.num, am.at, am.new_hash));
                }
                let body_len = base::len(&am.new_text);
                if am.changed && body_len > check::TEXT_MAX_CHARS {
                    amend_warns.push(format!(
                        "권고: `{id}` position이 {body_len}자입니다 ({}자 이하 권장, 핵심 결론을 첫 문장에 두세요)",
                        check::TEXT_MAX_CHARS
                    ));
                }
                // Amending wording is not a fresh review: never counted in `positioned_questions`.
                // The same sentence touches nothing, as `position --amend` writes nothing then.
                if am.changed {
                    compact_qs.insert(id.clone());
                    touched_set.insert(id.clone());
                    primary_candidates.push(id);
                }
            }
            other => {
                return Err(Error::cli(format!(
                    "{ctx}.op: 알 수 없는 연산 `{other}` (add, outcome, outcome_amend, set, position, position_amend 중 하나)"
                )));
            }
        }
    }

    g.reindex();
    for qid in &compact_qs {
        g.compact_position_covers(qid);
    }
    let touched_ids: Vec<String> = touched_set.into_iter().collect();
    let problems = check::check(&g, Some(&touched_ids));
    if !problems.is_empty() {
        let msgs: Vec<String> = problems.iter().map(ToString::to_string).collect();
        return Err(Error::cli(format!("apply 저장 거부 (변경 0건): {}", msgs.join("; "))));
    }

    let mut warnings_out = amend_warns;
    let mut warn_check_ids: IndexSet<String> = touched_ids.iter().cloned().collect();
    warn_check_ids.extend(extra_warn_ids);
    for wid in &warn_check_ids {
        let chk_t = check_title_ids.contains(wid);
        let chk_x = check_text_ids.contains(wid);
        for w in check::write_warnings(&g, std::slice::from_ref(wid), chk_t, chk_x) {
            warnings_out.push(format!("권고: {w}"));
        }
    }
    warnings_out.extend(new_contrary_hints(&contrary_before, &g, &status_set));

    let mut hints: Vec<String> = Vec::new();
    if !dry_run {
        hints.extend(new_works.iter().filter_map(|wid| unlinked_work_hint(&g, wid)));
        hints.extend(new_outcomes.iter().filter_map(|(wid, idx)| unlinked_outcome_hint(&g, wid, *idx)));
        let more = hints.len().saturating_sub(BATCH_LINK_HINTS);
        if more > 0 {
            hints.truncate(BATCH_LINK_HINTS);
            hints.push(format!("연결 없는 기록 {more}건 더 있습니다 (`rgraph set <work> --uses <id>`, `rgraph add claim … --supported-by|--weakened-by <work>#oN`, `rgraph outcome <work> --amend <oN> --supports|--weakens <claim>`)."));
        }
    }
    let mut hinted_qs: HashSet<String> = HashSet::new();
    if !dry_run {
        hints.extend(missing_expect_hint(&g, &started_works));
        for (wid, idx) in &amended_outcomes {
            if let Some(hint) = reopened_review_hint(&g, wid, *idx) {
                if g.home(wid).is_some_and(|q| hinted_qs.insert(q.to_string())) {
                    hints.push(hint);
                }
            }
        }
    }
    for wid in &done_works {
        if let Some(qid) = g.home(wid).map(str::to_string) {
            if !positioned_questions.contains(&qid) && hinted_qs.insert(qid) {
                if let Some(h) = parent_review_hint(&g, wid) {
                    hints.push(h);
                }
            }
        }
    }

    let after_hash = if dry_run {
        lines.insert(0, format!("dry-run 통과 ({}개 연산, 디스크 변경 없음):", ops.len()));
        graph::file_fingerprint(graph_path)
    } else {
        // Two-phase WAL commit:
        // (1) reconcile any prior unsealed pending WAL row matching `before_hash`,
        // (2) stage new graph to tmp,
        // (3) append `state:"pending"` (with `before_hash` + `planned_hash`) BEFORE replacing graph.jsonl,
        // (4) atomic rename tmp -> graph.jsonl (rolling back applied.jsonl on rename error),
        // (5) seal with `state:"committed"` and best-effort prune.
        let before_hash = graph::file_fingerprint(graph_path).unwrap_or_default();
        reconcile_pending_entries(graph_path, &graph_key, &before_hash)?;
        let (tmp_graph, planned_hash) = g.stage_atomic(graph_path)?;
        let summary = text::cut(&lines.join(" / "), 160);
        let mut applied_info: Option<(std::path::PathBuf, u64, String)> = None;
        if let Some(rid) = request_id.as_deref() {
            let opened = open_applied_for_append(graph_path);
            let (fh, path, old_len, needs_nl) = match opened {
                Ok(v) => v,
                Err(e) => {
                    let _ = fs::remove_file(&tmp_graph);
                    return Err(e);
                }
            };
            let committed_buf = match append_pending_entry(
                fh,
                &path,
                old_len,
                needs_nl,
                &graph_key,
                rid,
                &payload_hash,
                &summary,
                &before_hash,
                &planned_hash,
                &crate::workspace::record_hashes(&g,&touched_ids),
            ) {
                Ok(buf) => buf,
                Err(e) => {
                    let _ = fs::remove_file(&tmp_graph);
                    return Err(e);
                }
            };
            applied_info = Some((path, old_len, committed_buf));
        }
        if let Err(e) = fs::rename(&tmp_graph, Path::new(graph_path)) {
            let _ = fs::remove_file(&tmp_graph);
            if let (Some(rid), Some((path, old_len, _))) = (request_id.as_deref(), applied_info.as_ref()) {
                rollback_applied_entry(path, *old_len, &graph_key, rid, &payload_hash);
            }
            return Err(Error::os(&e, Path::new(graph_path)));
        }
        if let Some((path, _, committed_buf)) = applied_info.as_ref() {
            let _ = write_wal_buf(path, committed_buf);
            prune_applied_log(path);
        }
        Some(graph::file_fingerprint(graph_path).unwrap_or(planned_hash))
    };

    // Pick the primary focus record: latest non-rollup write in `primary_candidates`.
    let homes_in_batch: HashSet<String> = primary_candidates
        .iter()
        .filter_map(|id| g.home(id).map(str::to_string))
        .collect();
    let primary_id = primary_candidates
        .iter()
        .rev()
        .find(|id| {
            g.get(id).is_some_and(|r| {
                !(r.kind == "Question" && g.descendants(&r.id).iter().any(|d| homes_in_batch.contains(d)))
            })
        })
        .cloned()
        .or_else(|| primary_candidates.last().cloned());

    Ok(ApplyResult {
        duplicate: false,
        unverified:false,
        dry_run,
        lines,
        warnings: warnings_out,
        hints,
        touched_ids,
        primary_id,
        outcomes: new_outcomes.iter().chain(&amended_outcomes).map(|(id,i)| {
            let o = &g.records[id].outcomes[*i];
            format!("{}@{}", o.qualified_ref(id,*i), graph::outcome_hash(o))
        }).collect(),
        after_hash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexical_parts_folds_dots_without_touching_the_disk() {
        assert_eq!(lexical_parts("research/../runs/./a.png"), vec!["runs", "a.png"]);
        assert_eq!(lexical_parts("../../escape.png"), vec!["..", "..", "escape.png"]);
        assert_eq!(lexical_parts("a/../../b"), vec!["..", "b"]);
    }

    #[test]
    fn own_place_paths_are_never_rewritten() {
        for p in ["/abs/x.png", "\\\\share\\x.png", "C:\\figs\\x.png", "c:/figs/x.png", "~/x.png", "https://example.org/x.png"] {
            assert!(names_own_place(p), "{p}");
            assert_eq!(normalize_show_path(p, "/nowhere/research/graph.jsonl"), None);
        }
        assert!(!names_own_place("runs/x.png"));
    }

    #[test]
    fn show_paths_move_to_the_project_root_only_when_the_file_is_there() {
        let base = std::env::temp_dir().join(format!("rgraph-shows-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("proj");
        let gdir = root.join("research");
        std::fs::create_dir_all(gdir.join("figs")).unwrap();
        std::fs::create_dir_all(root.join("runs")).unwrap();
        std::fs::create_dir_all(root.join("both")).unwrap();
        std::fs::create_dir_all(gdir.join("both")).unwrap();
        for f in ["research/figs/a.png", "runs/b.png", "both/c.png", "research/both/c.png"] {
            std::fs::write(root.join(f), b"x").unwrap();
        }
        std::fs::write(base.join("outside.png"), b"x").unwrap();
        let graph = gdir.join("graph.jsonl");
        let gp = graph.to_str().unwrap();
        // Graph-folder-relative only: rewritten to the root-relative form.
        assert_eq!(normalize_show_path("figs/a.png", gp).as_deref(), Some("research/figs/a.png"));
        assert_eq!(normalize_show_path("./figs/a.png", gp).as_deref(), Some("research/figs/a.png"));
        // Legacy `../` spelling of a root file: lexically folded to the root form.
        assert_eq!(normalize_show_path("../runs/b.png", gp).as_deref(), Some("runs/b.png"));
        // Already root-relative, present in both places, missing everywhere: untouched.
        assert_eq!(normalize_show_path("runs/b.png", gp), None);
        assert_eq!(normalize_show_path("research/figs/a.png", gp), None);
        assert_eq!(normalize_show_path("both/c.png", gp), None);
        assert_eq!(normalize_show_path("figs/missing.png", gp), None);
        // A path that leaves the project stays as written.
        assert_eq!(normalize_show_path("../../outside.png", gp), None);

        let mut shows = vec![
            Show { dir: "supports".into(), path: "figs/a.png".into(), caption: "A.".into() },
            Show { dir: "supports".into(), path: "figs/a.png".into(), caption: "Again.".into() },
            Show { dir: "context".into(), path: "runs/b.png".into(), caption: "B.".into() },
        ];
        let notes = normalize_shows(&mut shows, gp);
        assert_eq!(notes, vec!["참고: shows 경로를 프로젝트 루트 기준으로 정규화: `figs/a.png` → `research/figs/a.png`"]);
        assert_eq!(shows[0].path, "research/figs/a.png");
        assert_eq!(shows[1].path, "research/figs/a.png");
        assert_eq!(shows[2].path, "runs/b.png");
        let mut target = vec![Show { dir: "supports".into(), path: "research/figs/a.png".into(), caption: "A.".into() }];
        push_shows(&mut target, shows);
        assert_eq!(target.len(), 3, "the normalized duplicate lands once; a different caption is a different entry");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn position_targets_are_latest_or_a_positive_number() {
        assert_eq!(parse_position_target("latest"), Some(PositionTarget::Latest));
        assert_eq!(parse_position_target(" LATEST "), Some(PositionTarget::Latest));
        assert_eq!(parse_position_target("3"), Some(PositionTarget::Number(3)));
        assert_eq!(parse_position_target("#12"), Some(PositionTarget::Number(12)));
        for bad in ["0", "#0", "-1", "", "#", "1.5", "three", "새 문장", "3a"] {
            assert_eq!(parse_position_target(bad), None, "{bad}");
        }
    }
}
