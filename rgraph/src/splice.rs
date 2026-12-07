//! Merge JSONL record fragments into a draft `graph.jsonl`, by `id`.
//!
//! Each fragment is a JSONL file of v3 records (with or without a meta header line). Each record
//! replaces the draft record with the same `id`, or is inserted after the last record under the
//! same `under` question. Any draft record named in a fragment record's `was` is absorbed and
//! removed, carrying its own `was` aliases forward.

use crate::base::{self, Error, Result};
use crate::graph::{self, parse, Record, SCHEMA};
use indexmap::IndexMap;
use std::collections::HashSet;
use std::path::Path;

fn read(path: &str) -> Result<String> {
    base::read_text(Path::new(path)).map_err(|e| Error::os(&e, Path::new(path)))
}

pub struct SpliceResult {
    pub lines: Vec<String>,
    pub touched_ids: Vec<String>,
    pub after_hash: Option<String>,
}

pub fn splice(draft: &str, fragments: &[String], expect_hash: Option<&str>) -> Result<SpliceResult> {
    let _lock = graph::lock_for(draft)?;
    let shown = base::pathstr(draft);
    if let Some(want) = expect_hash.map(base::strip).filter(|s| !s.is_empty()) {
        let cur = graph::file_fingerprint(draft).unwrap_or_default();
        if !cur.starts_with(want) {
            return Err(Error::cli(format!(
                "{shown} 내용이 그동안 바뀌었습니다 (기대 `{want}`, 현재 `{cur}`). 최신 상태를 다시 확인하세요."
            )));
        }
    }
    let g = parse(&read(draft)?, &shown);
    if !g.bad_lines.is_empty() {
        return Err(Error::graph(format!("{shown}: 읽을 수 없는 줄이 있습니다 ({}행)", g.bad_lines[0].0)));
    }
    if let Some(d) = g.duplicates.first() {
        return Err(Error::graph(format!("{shown}에 같은 id가 두 번 있습니다: {}", d.id)));
    }
    let schema = if g.schema.is_empty() { SCHEMA.to_string() } else { g.schema.clone() };
    let project = g.project.clone();
    let mut list: Vec<Record> = g.records.into_values().collect();
    let was_of: IndexMap<String, Vec<String>> = list.iter().map(|r| (r.id.clone(), r.was.clone())).collect();

    let (mut replaced, mut added, mut absorbed) = (Vec::new(), Vec::new(), Vec::<String>::new());
    let mut seen: HashSet<String> = HashSet::new();
    for frag in fragments {
        let fg = parse(&read(frag)?, &base::pathstr(frag));
        if !fg.duplicates.is_empty() || !fg.bad_lines.is_empty() {
            let what = fg.duplicates.first().map_or_else(|| fg.bad_lines[0].1.clone(), |d| d.id.clone());
            return Err(Error::graph(format!("{}: 읽을 수 없는 기록이 있습니다 ({what})", base::pathstr(frag))));
        }
        for mut r in fg.records.into_values() {
            if !seen.insert(r.id.clone()) {
                return Err(Error::graph(format!("{}가 조각 여러 곳에 있습니다", r.id)));
            }
            let home = r.under.clone();
            let mut carried: Vec<String> = Vec::new();
            for old in &r.was {
                if old != &r.id && !seen.contains(old) {
                    let before = list.len();
                    list.retain(|x| &x.id != old);
                    if list.len() < before {
                        absorbed.push(old.clone());
                        if let Some(old_was) = was_of.get(old) {
                            for x in old_was {
                                if !r.was.contains(x) && !carried.contains(x) {
                                    carried.push(x.clone());
                                }
                            }
                        }
                    }
                }
            }
            r.was.extend(carried);
            match list.iter().position(|x| x.id == r.id) {
                Some(at) => {
                    if r.title.is_none() {
                        r.title = list[at].title.clone();
                    }
                    for (k, v) in &list[at].extra {
                        r.extra.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                    replaced.push(r.id.clone());
                    list[at] = r;
                }
                None => {
                    let spot = list.iter().rposition(|x| home.as_ref().is_some_and(|h| &x.id == h || x.under.as_ref() == Some(h)));
                    added.push(r.id.clone());
                    list.insert(spot.map_or(list.len(), |k| k + 1), r);
                }
            }
        }
    }

    let mut records = IndexMap::new();
    for (i, mut r) in list.into_iter().enumerate() {
        r.line = i + 2;
        records.insert(r.id.clone(), r);
    }
    let out_graph = graph::Graph::build(&shown, schema, project, records, Vec::new(), Vec::new());
    out_graph.write_atomic(draft)?;
    let after_hash = graph::file_fingerprint(draft);
    let mut touched_ids = Vec::new();
    for id in replaced.iter().chain(added.iter()).chain(absorbed.iter()) {
        if !touched_ids.contains(id) {
            touched_ids.push(id.clone());
        }
    }
    let mut report = vec![format!("{shown}: 바꿈 {} · 새로 {} · 흡수되어 지움 {}", replaced.len(), added.len(), absorbed.len())];
    if !absorbed.is_empty() {
        report.push(format!("  지운 것: {}", absorbed.join(", ")));
    }
    Ok(SpliceResult { lines: report, touched_ids, after_hash })
}
