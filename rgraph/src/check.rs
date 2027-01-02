//! Rule violations (exit 1) and advisory warnings (exit 0, `권고:`) in a v3 `graph.jsonl`.

use crate::base;
use crate::graph::{self, Graph, Record, StaleReason, BEARS_DIRECTIONS, KINDS, SHOWS_DIRECTIONS};
use std::collections::HashSet;
use std::fmt;

const STALE_RUNNING_DAYS: f64 = 14.0;
const GRAIN_OUTCOMES_MAX: usize = 5;
pub const TEXT_MAX_CHARS: usize = 160;
pub const OUTCOME_LENGTH_ADVICE: &str =
    "핵심 결론을 첫 문장에 두고, 판정·라벨·비교 기준은 남긴 채 세부 수치만 `--detail`로 옮기세요";
pub const TITLE_MAX_CHARS: usize = 40;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct Violation {
    pub line: usize,
    pub id: Option<String>,
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.id {
            Some(id) => write!(f, "{}: `{id}` {}", self.line, self.message),
            None => write!(f, "{}: {}", self.line, self.message),
        }
    }
}

/// Returns hard violations for any `Question` `under` cycles (resolving `was` aliases).
pub fn question_cycles(g: &Graph) -> Vec<Violation> {
    let mut out = Vec::new();
    for r in g.records.values().filter(|r| r.kind == "Question") {
        let Some(parent) = r.under.as_deref().and_then(|u| g.get(u)).filter(|p| p.kind == "Question") else {
            continue;
        };
        if parent.id == r.id {
            out.push(Violation { line: r.line, id: Some(r.id.clone()), message: "자기 자신을 under로 가리킬 수 없음".to_string() });
            continue;
        }
        let mut seen = HashSet::from([r.id.as_str()]);
        let mut chain = vec![r.id.as_str()];
        let mut cur = Some(parent);
        while let Some(node) = cur {
            if node.id == r.id {
                chain.push(r.id.as_str());
                out.push(Violation {
                    line: r.line,
                    id: Some(r.id.clone()),
                    message: format!("under 경로에 순환이 있음 ({})", chain.join(" -> ")),
                });
                break;
            }
            if !seen.insert(node.id.as_str()) {
                break;
            }
            chain.push(node.id.as_str());
            cur = node.under.as_deref().and_then(|nu| g.get(nu)).filter(|p| p.kind == "Question");
        }
    }
    out.sort();
    out
}

/// Hard violations (exit 1). Also used by write commands before committing to disk.
pub fn check(g: &Graph, ids: Option<&[String]>) -> Vec<Violation> {
    let wanted: Option<HashSet<&str>> = ids.map(|ids| ids.iter().map(|i| g.resolve(i).unwrap_or(i)).collect());
    let want = |id: &str| wanted.as_ref().is_none_or(|w| w.contains(id));
    let mut out = Vec::new();
    if wanted.is_none() {
        for (n, text) in &g.bad_lines {
            out.push(Violation { line: *n, id: None, message: format!("읽을 수 없는 JSONL 줄: {text}") });
        }
    }
    for d in &g.duplicates {
        if want(&d.id) {
            let first = g.records[&d.id].line;
            out.push(Violation { line: d.line, id: Some(d.id.clone()), message: format!("같은 id가 {first}행에 이미 있음") });
        }
    }
    for r in g.records.values() {
        if want(&r.id) {
            out.extend(record(g, r));
        }
    }
    out.sort();
    out
}

fn record(g: &Graph, r: &Record) -> Vec<Violation> {
    let v = |message: String| Violation { line: r.line, id: Some(r.id.clone()), message };
    let mut out = Vec::new();
    if !graph::valid_id(&r.id) {
        out.push(v("id는 소문자 kebab-case여야 함".to_string()));
    }
    match graph::kind(&r.kind) {
        None => {
            let names: Vec<&str> = KINDS.iter().map(|k| k.name).collect();
            out.push(v(format!("알 수 없는 종류 `{}` ({} 중 하나)", r.kind, names.join(", "))));
        }
        Some(spec) if !spec.statuses.contains(&r.status.as_str()) => {
            let got = if r.status.is_empty() { "없음".to_string() } else { format!("`{}`", r.status) };
            out.push(v(format!("{}의 status {got} ({} 중 하나)", r.kind, spec.statuses.join(", "))));
        }
        Some(_) => {}
    }
    if r.text.is_empty() {
        out.push(v("text 없음".to_string()));
    }
    if r.at.is_empty() {
        out.push(v("at 없음 (YYYY-MM-DD)".to_string()));
    } else if !graph::valid_date(&r.at) {
        out.push(v(format!("at `{}`이 YYYY-MM-DD가 아님", r.at)));
    }
    match r.under.as_deref() {
        Some(u) => match g.get(u) {
            None => out.push(v(format!("under의 `{u}`가 그래프에 없음"))),
            Some(parent) if parent.kind != "Question" => out.push(v(format!("under `{u}`는 Question이 아님 ({})", parent.kind))),
            Some(parent) if parent.id == r.id => out.push(v("자기 자신을 under로 가리킬 수 없음".to_string())),
            Some(parent) => {
                if r.kind == "Question" {
                    let mut seen = HashSet::from([r.id.as_str()]);
                    let mut chain = vec![r.id.as_str()];
                    let mut cur = Some(parent);
                    while let Some(node) = cur {
                        if node.id == r.id {
                            chain.push(r.id.as_str());
                            out.push(v(format!("under 경로에 순환이 있음 ({})", chain.join(" -> "))));
                            break;
                        }
                        if !seen.insert(node.id.as_str()) {
                            break;
                        }
                        chain.push(node.id.as_str());
                        cur = node.under.as_deref().and_then(|nu| g.get(nu)).filter(|p| p.kind == "Question");
                    }
                }
            }
        },
        None if r.kind != "Question" => out.push(v("under 없음 (속한 Question id)".to_string())),
        None => {}
    }
    for rep in &r.replaces {
        match g.get(&rep.id) {
            None => out.push(v(format!("replaces의 `{}`가 그래프에 없음", rep.id))),
            Some(old) if old.id == r.id => out.push(v("자기 자신을 replaces로 가리킬 수 없음".to_string())),
            Some(old) if old.kind != r.kind => {
                out.push(v(format!("replaces의 `{}`는 {}가 아님 ({})", rep.id, r.kind, old.kind)));
            }
            Some(_) => {}
        }
    }
    for u in &r.uses {
        if g.resolve(u).is_none() {
            out.push(v(format!("uses의 `{u}`가 그래프에 없음")));
        }
    }
    for target in &r.on {
        if g.resolve(target).is_none() {
            out.push(v(format!("on의 `{target}`가 그래프에 없음")));
        }
    }
    for old in &r.was {
        if let Some(other) = g.records.values().find(|x| x.id != r.id && (x.id == *old || x.was.contains(old))) {
            out.push(v(format!("was의 `{old}`가 `{}`와 겹침", other.id)));
        }
    }
    for p in &r.positions {
        if !graph::valid_date(&p.at) {
            out.push(v(format!("position의 at `{}`이 YYYY-MM-DD가 아님", p.at)));
        }
        if let Some(ra) = p.reviewed_at.as_deref() {
            if !graph::valid_date(ra) {
                out.push(v(format!("position의 reviewed_at `{ra}`이 YYYY-MM-DD가 아님")));
            }
        }
        if p.text.is_empty() {
            out.push(v("position에 text 없음".to_string()));
        }
    }
    let mut seen_outcome_ids: HashSet<&str> = HashSet::new();
    for o in &r.outcomes {
        if let Some(oid) = o.id.as_deref() {
            if !graph::valid_outcome_id(oid) {
                out.push(v(format!(
                    "outcome의 id `{oid}`는 소문자 kebab-case여야 하며 숫자 전용이거나 `latest`일 수 없음"
                )));
            } else if !seen_outcome_ids.insert(oid) {
                out.push(v(format!("outcome의 id `{oid}`가 중복됨")));
            }
        }
        if !graph::valid_date(&o.at) {
            out.push(v(format!("outcome의 at `{}`이 YYYY-MM-DD가 아님", o.at)));
        }
        if o.text.is_empty() {
            out.push(v("outcome에 text 없음".to_string()));
        }
        for b in &o.bears {
            if !BEARS_DIRECTIONS.contains(&b.dir.as_str()) {
                out.push(v(format!("bears의 dir `{}`은 supports|weakens 중 하나여야 함", b.dir)));
            }
            match g.get(&b.claim) {
                None => out.push(v(format!("bears의 `{}`가 그래프에 없음", b.claim))),
                Some(t) if t.kind != "Claim" => out.push(v(format!("bears의 `{}`는 Claim이 아님 ({})", b.claim, t.kind))),
                Some(_) => {}
            }
        }
        for s in &o.shows {
            if !SHOWS_DIRECTIONS.contains(&s.dir.as_str()) {
                out.push(v(format!("shows의 dir `{}`은 supports|weakens|context 중 하나여야 함", s.dir)));
            }
            if s.path.is_empty() {
                out.push(v("shows에 path 없음".to_string()));
            }
        }
    }
    if r.kind == "Work" && r.status == "done" && r.outcomes.is_empty() {
        out.push(v(format!(
            "done인데 outcome 없음 (`--status running`으로 둔 뒤 `rgraph outcome {} \"결과 문장\" --done`, JSON: outcome 연산에 `\"done\": true`)",
            r.id
        )));
    }
    if r.kind == "Decision" && r.status == "made" && r.why.as_deref().unwrap_or("").is_empty() {
        out.push(v("made인데 why 없음 (CLI: --why 사유, JSON: why)".to_string()));
    }
    out
}

/// Advisory warnings (do not fail exit code): title/text/latest-position/latest-outcome length,
/// blank/stale open parent positions, Claim status vs `bears` mismatch, stale `running` work
/// (>14d), and Work outcome grain (>5).
pub fn warnings(g: &Graph, ids: Option<&[String]>) -> Vec<Violation> {
    warnings_opts(g, ids, true, true, true)
}

/// Advisory warnings for write commands without repeating old length warnings on untouched fields.
pub fn write_warnings(g: &Graph, ids: &[String], check_title: bool, check_text: bool) -> Vec<Violation> {
    warnings_opts(g, Some(ids), check_title, check_text, false)
}

fn warnings_opts(g: &Graph, ids: Option<&[String]>, check_title: bool, check_text: bool, check_latest_body: bool) -> Vec<Violation> {
    let wanted: Option<HashSet<&str>> = ids.map(|ids| ids.iter().map(|i| g.resolve(i).unwrap_or(i)).collect());
    let want = |id: &str| wanted.as_ref().is_none_or(|w| w.contains(id));
    let mut out = Vec::new();
    for r in g.records.values() {
        if !want(&r.id) {
            continue;
        }
        let w = |message: String| Violation { line: r.line, id: Some(r.id.clone()), message };
        if check_title {
            if let Some(t) = r.title.as_deref().filter(|s| base::len(s) > TITLE_MAX_CHARS) {
                out.push(w(format!("title이 {}자입니다 ({TITLE_MAX_CHARS}자 이하 권장)", base::len(t))));
            }
        }
        if check_text && base::len(&r.text) > TEXT_MAX_CHARS {
            out.push(w(format!("text가 {}자입니다 ({TEXT_MAX_CHARS}자 이하 권장)", base::len(&r.text))));
        }
        if check_latest_body {
            if let Some(p) = r.position().filter(|p| base::len(&p.text) > TEXT_MAX_CHARS) {
                out.push(w(format!("최신 position이 {}자입니다 ({TEXT_MAX_CHARS}자 이하 권장, 핵심 결론을 첫 문장에 두세요)", base::len(&p.text))));
            }
            if let Some(o) = r.outcomes.last().filter(|o| base::len(&o.text) > TEXT_MAX_CHARS) {
                out.push(w(format!("최근 outcome이 {}자입니다 ({TEXT_MAX_CHARS}자 이하 권장, {OUTCOME_LENGTH_ADVICE})", base::len(&o.text))));
            }
        }
        if r.kind == "Question" && r.status == "open" {
            let desc = g.descendants(&r.id);
            let has_work = std::iter::once(r.id.as_str())
                .chain(desc.iter().map(String::as_str))
                .any(|q| g.under(q).iter().any(|u| u.kind == "Work"));
            if r.positions.is_empty() && has_work {
                out.push(w("하위 작업이 있는 open 질문인데 position 없음".to_string()));
            } else if let Some(reason) = g.effective_stale(r) {
                let newer = reason.date();
                let cur = r.position().map_or("", |p| if reason.is_direct() { p.at.as_str() } else { p.effective_at() });
                let refs = g.review_refs(r);
                out.push(w(match reason {
                    StaleReason::Amended(_) => {
                        format!("확인한 결과({newer})가 그 뒤 수정됨 — 입장이 그대로면 `rgraph position {} --hold --covers {refs}`", r.id)
                    }
                    StaleReason::Direct(_) if newer <= cur => format!(
                        "입장({cur}) 뒤에 기록한 결과({newer})를 반영하지 않음 — 입장이 그대로면 `rgraph position {} --hold --covers {refs}`",
                        r.id
                    ),
                    _ => format!(
                        "하위 최신 결과({newer})가 현재 입장({cur})보다 새로워 position 갱신 필요 (그대로면 `rgraph position {} --hold --covers {refs}`)",
                        r.id
                    ),
                }));
            }
        }
        for p in &r.refs {
            if looks_comma_joined_refs(p) {
                out.push(w(format!(
                    "ref에 쉼표로 묶인 경로가 있음: `{p}` — `rgraph set {} --rm-ref \"{p}\" --ref \"{p}\"`로 나누세요",
                    r.id
                )));
            }
        }
        if r.kind == "Claim" && !g.replaced_by.contains_key(&r.id) {
            let (sup, wk) = g.supports_weakens(&r.id);
            match r.status.as_str() {
                "supported" if sup == 0 => out.push(w("supported인데 supports bears가 없음".to_string())),
                "weakened" | "refuted" if wk == 0 => out.push(w(format!("{}인데 weakens bears가 없음", r.status))),
                "open" if sup > 0 || wk > 0 => {
                    // Evidence never promotes a Claim by itself: the hint names the command to run.
                    let hint = match (sup > 0, wk > 0) {
                        (true, false) => format!("supports 근거 있음 — 확정 시 `rgraph set {} --status supported`", r.id),
                        (false, true) => {
                            format!("weakens 근거 있음 — 하향 시 `rgraph set {} --status weakened` (또는 `refuted`)", r.id)
                        }
                        _ => format!(
                            "supports·weakens 근거 있음 — 판단 후 `rgraph set {} --status <supported|weakened|refuted>`",
                            r.id
                        ),
                    };
                    out.push(w(format!("open인데 {hint}")));
                }
                _ => {}
            }
        }
        if r.kind == "Work" {
            if r.status == "running" {
                let days = base::minutes_since(Some(r.latest_date())) / (60.0 * 24.0);
                if days.is_finite() && days > STALE_RUNNING_DAYS {
                    out.push(w(format!("{}일 이상 running 상태입니다 (완료/보류 여부 확인)", days.floor() as i64)));
                }
            }
            if r.outcomes.len() > GRAIN_OUTCOMES_MAX {
                out.push(w(format!("outcome이 {}개입니다 — 하위 Question으로 승격을 검토하세요", r.outcomes.len())));
            }
        }
    }
    out.sort();
    out
}

pub fn affected_by(g: &Graph, written: &[String]) -> HashSet<String> {
    let mut out = HashSet::new();
    for r in written.iter().filter_map(|id| g.get(id)) {
        out.insert(r.id.clone());
        if r.outcomes.is_empty() {
            continue;
        }
        let claims = r.outcomes.iter().flat_map(|o| &o.bears).filter_map(|b| g.resolve(&b.claim));
        out.extend(claims.map(str::to_string));
        out.extend(g.home(&r.id).into_iter().flat_map(|q| g.ancestors(q)).map(|q| q.id.clone()));
    }
    out
}

fn looks_comma_joined_refs(raw: &str) -> bool {
    if !raw.contains(',') {
        return false;
    }
    let parts: Vec<&str> = raw.split(',').map(base::strip).filter(|s| !s.is_empty()).collect();
    parts.len() >= 2 && parts.iter().all(|p| p.contains('/') || p.contains('.'))
}

fn stale_newest_date(msg: &str) -> Option<&str> {
    let rest = msg.strip_prefix("하위 최신 결과(").or_else(|| msg.strip_prefix("확인한 결과("))?;
    let (date, _) = rest.split_once(")가 ")?;
    Some(date)
}

const OPEN_CLAIM_CATEGORY: &str = "open Claim에 bears 근거 있음 (상태 갱신 검토)";
const COMMA_REF_CATEGORY: &str = "ref에 쉼표로 묶인 경로";

fn group_category(msg: &str) -> Option<&'static str> {
    if msg == "supported인데 supports bears가 없음" {
        Some("supported인데 supports bears가 없음")
    } else if msg.ends_with("인데 weakens bears가 없음") {
        Some("weakened/refuted인데 weakens bears가 없음")
    } else if msg.starts_with("open인데 ") && msg.contains("근거 있음") {
        Some(OPEN_CLAIM_CATEGORY)
    } else if msg.starts_with("ref에 쉼표로 묶인 경로가 있음:") {
        Some(COMMA_REF_CATEGORY)
    } else if msg.starts_with("최근 outcome이 ") && msg.contains("자입니다") {
        Some("최근 outcome 길이 초과(160자)")
    } else if msg.starts_with("최신 position이 ") && msg.contains("자입니다") {
        Some("최신 position 길이 초과(160자)")
    } else if msg.starts_with("text가 ") && msg.contains("자입니다") {
        Some("text 길이 초과(160자)")
    } else if msg.starts_with("title이 ") && msg.contains("자입니다") {
        Some("title 길이 초과(40자)")
    } else {
        None
    }
}

/// Formats advisory warnings for `rgraph check`. With `all == true`, every warning is printed
/// individually. By default (`all == false`), ancestor stale chains pointing to the same outcome
/// date fold onto the deepest open question, and repetitive categories with >= 5 warnings collapse
/// into one summary line (keeping active-branch IDs first, never hiding any category or violation).
pub fn render_warnings(g: &Graph, warns: &[Violation], all: bool) -> Vec<String> {
    if all {
        return warns.iter().map(|w| format!("권고: {w}")).collect();
    }

    // 1. Detect ancestor stale chains with identical newest outcome dates.
    let mut stale_by_id: std::collections::HashMap<&str, (&str, &Violation)> = std::collections::HashMap::new();
    for w in warns {
        if let (Some(id), Some(date)) = (w.id.as_deref(), stale_newest_date(&w.message)) {
            stale_by_id.insert(id, (date, w));
        }
    }
    let mut folded_ancestors: HashSet<&str> = HashSet::new();
    let mut attached_to_deepest: std::collections::HashMap<&str, Vec<&str>> = std::collections::HashMap::new();
    for (&qid, &(date, _)) in &stale_by_id {
        // Never fold a Question whose own direct Work outcome is stale onto a child's warning.
        if g.get(qid).and_then(|q| g.effective_stale(q)).is_some_and(|r| r.is_direct()) {
            continue;
        }
        let desc = g.descendants(qid);
        // Find the deepest descendant that ALSO has a stale warning for the exact same outcome date.
        let mut deepest: Option<(&str, usize)> = None;
        for d in &desc {
            if let Some(&(ddate, _)) = stale_by_id.get(d.as_str()) {
                if ddate == date {
                    let depth = g.ancestors(d).len();
                    if deepest.is_none_or(|(_, best)| depth > best) {
                        deepest = Some((stale_by_id.get_key_value(d.as_str()).unwrap().0, depth));
                    }
                }
            }
        }
        if let Some((leaf, _)) = deepest {
            folded_ancestors.insert(qid);
            attached_to_deepest.entry(leaf).or_default().push(qid);
        }
    }

    // 2. Count repetitive categories so only large (>= 5) groups fold.
    let mut cat_items: indexmap::IndexMap<&'static str, Vec<&Violation>> = indexmap::IndexMap::new();
    for w in warns {
        if let Some(cat) = group_category(&w.message) {
            cat_items.entry(cat).or_default().push(w);
        }
    }
    let folded_cats: HashSet<&'static str> = cat_items
        .iter()
        .filter(|(_, list)| list.len() >= 5)
        .map(|(&k, _)| k)
        .collect();

    let mut emitted_cats: HashSet<&'static str> = HashSet::new();
    let mut out = Vec::new();
    for w in warns {
        if let Some(id) = w.id.as_deref() {
            if stale_newest_date(&w.message).is_some() && folded_ancestors.contains(id) {
                continue;
            }
            if let Some(ancs) = attached_to_deepest.get(id) {
                if stale_newest_date(&w.message).is_some() {
                    let mut names: Vec<&str> = ancs.clone();
                    names.sort();
                    let listed: Vec<String> = names.iter().map(|a| format!("`{a}`")).collect();
                    out.push(format!(
                        "권고: {w} (상위 {}개도 같은 결과로 낡음: {} — --all로 전체 보기)",
                        listed.len(),
                        listed.join(", ")
                    ));
                    continue;
                }
            }
        }
        if let Some(cat) = group_category(&w.message) {
            if folded_cats.contains(cat) {
                if emitted_cats.insert(cat) {
                    let list = &cat_items[cat];
                    // Prioritize IDs inside open branches for the sample preview.
                    let mut ranked: Vec<(bool, usize, &str)> = list
                        .iter()
                        .filter_map(|v| {
                            let id = v.id.as_deref()?;
                            let open = g
                                .home(id)
                                .map(|h| g.ancestors(h))
                                .is_some_and(|anc| !anc.is_empty() && anc.iter().all(|q| q.status == "open"));
                            Some((!open, v.line, id))
                        })
                        .collect();
                    ranked.sort();
                    let sample: Vec<String> = ranked.iter().take(3).map(|(_, _, id)| format!("`{id}`")).collect();
                    let more = list.len().saturating_sub(sample.len());
                    let action = match cat {
                        OPEN_CLAIM_CATEGORY => " — `rgraph set <id> --status <supported|weakened|refuted>`",
                        COMMA_REF_CATEGORY => " — `rgraph set <id> --rm-ref \"<묶인 값>\" --ref \"<묶인 값>\"`",
                        _ => "",
                    };
                    out.push(format!(
                        "권고: {cat} {}건: {} 외 {more}건 (--all로 전체 보기){action}",
                        list.len(),
                        sample.join(", ")
                    ));
                }
                continue;
            }
        }
        out.push(format!("권고: {w}"));
    }
    out
}
