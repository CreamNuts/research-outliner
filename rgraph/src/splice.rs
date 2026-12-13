//! Merge JSONL record fragments into a draft `graph.jsonl`, by `id`.
//!
//! Each fragment is a JSONL file of v3 records (with or without a meta header line). Each record
//! replaces the draft record with the same `id`, or is inserted after the last record under the
//! same `under` question. Any draft record named in a fragment record's `was` is absorbed and
//! removed, carrying its own `was` aliases forward.

use crate::base::{self, Error, Result};
use crate::check;
use crate::graph::{self, load, parse, Record, SCHEMA};
use indexmap::IndexMap;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

fn read(path: &str) -> Result<String> {
    base::read_text(Path::new(path)).map_err(|e| Error::os(&e, Path::new(path)))
}

pub struct SpliceResult {
    pub lines: Vec<String>,
    pub touched_ids: Vec<String>,
    pub after_hash: Option<String>,
}

pub fn validate_fingerprint(raw: &str, flag: &str) -> Result<String> {
    let want = base::strip(raw).to_ascii_lowercase();
    if want.len() != 12 || !want.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::cli(format!(
            "{flag} 값이 잘못됨 (`{raw}`): 12자리 16진수 SHA-1 지문이 필요합니다 (`rgraph survey`로 확인)"
        )));
    }
    Ok(want)
}

pub fn splice(draft: &str, fragments: &[String], expect_hash: Option<&str>) -> Result<SpliceResult> {
    let _lock = graph::lock_for(draft)?;
    let shown = base::pathstr(draft);
    if let Some(raw) = expect_hash {
        let want = validate_fingerprint(raw, "--expect-hash")?;
        let cur = graph::file_fingerprint(draft).unwrap_or_default();
        if cur != want {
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

pub struct SwitchResult {
    pub lines: Vec<String>,
    pub touched_ids: Vec<String>,
    pub after_hash: Option<String>,
}

fn same_file(a: &Path, b: &Path) -> bool {
    if base::realpath(a) == base::realpath(b) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) {
            return ma.dev() == mb.dev() && ma.ino() == mb.ino();
        }
    }
    false
}

fn check_switch_paths(target_p: &Path, draft_p: &Path, backup_clean: Option<&str>) -> Result<()> {
    if same_file(target_p, draft_p) {
        return Err(Error::cli("초안과 대상 그래프가 같은 파일입니다"));
    }
    if let Some(bak) = backup_clean {
        let bak_p = Path::new(bak);
        if bak_p.is_dir() {
            return Err(Error::cli(format!("--backup 경로가 폴더여서 백업할 수 없습니다: {}", base::pathstr(bak))));
        }
        if same_file(bak_p, target_p) {
            return Err(Error::cli("--backup 경로가 대상 그래프와 같아 원본을 보존할 수 없습니다"));
        }
        if same_file(bak_p, draft_p) {
            return Err(Error::cli("--backup 경로가 초안 파일과 같아 충돌합니다"));
        }
    }
    Ok(())
}

/// Atomically promotes a validated draft `graph.draft.jsonl` into the target `graph.jsonl` under
/// `.graph/lock`, verifying either that `target` does not yet exist (`--expect-hash none`) or
/// that its on-disk SHA-1 fingerprint still matches `--expect-hash <12-hex>`.
pub fn switch_draft(
    target: &str,
    draft: &str,
    expect_hash: Option<&str>,
    backup: Option<&str>,
    keep_draft: bool,
) -> Result<SwitchResult> {
    let target_p = Path::new(target);
    let draft_p = Path::new(draft);
    if !draft_p.is_file() {
        return Err(Error::cli(format!("초안 파일이 없습니다: {}", base::pathstr(draft))));
    }
    let backup_clean = backup.map(base::strip).filter(|s| !s.is_empty());
    check_switch_paths(target_p, draft_p, backup_clean)?;

    // Lock both target and draft directories in deterministic order so cross-directory switches
    // respect draft writers and never deadlock — resolving even dangling `.graph` symlinks BEFORE
    // ordering so `a/.graph -> b/.graph` never hits `EEXIST` or self-deadlocks regardless of sort order.
    let real_target = base::realpath(target_p);
    let real_draft = base::realpath(draft_p);
    let t_str = real_target.to_string_lossy().into_owned();
    let d_str = real_draft.to_string_lossy().into_owned();
    let target_lock = graph::lock_path(&t_str)?;
    let draft_lock = graph::lock_path(&d_str)?;
    let (_lock1, _lock2) = if same_file(&target_lock, &draft_lock) {
        (graph::lock_for(&t_str)?, None)
    } else if target_lock < draft_lock {
        let l1 = graph::lock_for(&t_str)?;
        let l2 = if same_file(&graph::lock_path(&t_str)?, &graph::lock_path(&d_str)?) {
            None
        } else {
            Some(graph::lock_for(&d_str)?)
        };
        (l1, l2)
    } else {
        let l1 = graph::lock_for(&d_str)?;
        let l2 = if same_file(&graph::lock_path(&t_str)?, &graph::lock_path(&d_str)?) {
            None
        } else {
            Some(graph::lock_for(&t_str)?)
        };
        (l1, l2)
    };

    if !draft_p.is_file() {
        return Err(Error::cli(format!("초안 파일이 없습니다: {}", base::pathstr(draft))));
    }
    check_switch_paths(target_p, draft_p, backup_clean)?;
    let target_exists = target_p.exists();
    match expect_hash {
        Some(raw) if base::strip(raw).eq_ignore_ascii_case("none") => {
            if target_exists {
                let cur = graph::file_fingerprint(target).unwrap_or_default();
                return Err(Error::cli(format!(
                    "{}가 그동안 새로 생겼습니다 (현재 지문 `{cur}`). 덮어쓰기 전에 내용을 확인하고 `--expect-hash {cur}`로 다시 실행하세요.",
                    base::pathstr(target)
                )));
            }
        }
        Some(raw) => {
            let want = validate_fingerprint(raw, "--expect-hash")?;
            if !target_exists {
                return Err(Error::cli(format!(
                    "{}가 존재하지 않아 기대 지문 `{want}`와 일치하지 않습니다 (신규 교체는 `--expect-hash none`).",
                    base::pathstr(target)
                )));
            }
            let cur = graph::file_fingerprint(target).unwrap_or_default();
            if cur != want {
                return Err(Error::cli(format!(
                    "{} 내용이 그동안 바뀌었습니다 (기대 `{want}`, 현재 `{cur}`). 다른 대화의 변경을 덮어쓰지 않도록 중단했습니다.",
                    base::pathstr(target)
                )));
            }
        }
        None if target_exists => {
            let cur = graph::file_fingerprint(target).unwrap_or_default();
            return Err(Error::cli(format!(
                "기존 {}를 교체하려면 `--expect-hash {cur}`를 지정해 동시 변경이 없었는지 확인해야 합니다.",
                base::pathstr(target)
            )));
        }
        None => {}
    }

    let dg = load(draft)?;
    dg.ensure_clean()?;
    if dg.records.is_empty() {
        return Err(Error::cli("초안에 기록이 0건입니다 — 빈 초안으로 그래프를 교체할 수 없습니다"));
    }
    let problems = check::check(&dg, None);
    if !problems.is_empty() {
        let sample: Vec<String> = problems.iter().take(3).map(ToString::to_string).collect();
        return Err(Error::cli(format!(
            "초안에 구조 위반 {}건이 있어 교체를 중단했습니다: {} (`rgraph --graph {} check` 확인)",
            problems.len(),
            sample.join("; "),
            base::pathstr(draft)
        )));
    }

    let mut report = Vec::new();
    if let Some(bak) = backup_clean {
        if target_exists {
            let bak_p = Path::new(bak);
            let bak_dir = bak_p.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            fs::create_dir_all(bak_dir).map_err(|e| Error::os(&e, bak_dir))?;
            let bytes = fs::read(target_p).map_err(|e| Error::os(&e, target_p))?;
            let tmp_bak = bak_dir.join(format!(".{}.bak.{}.tmp", base::file_name(bak_p), std::process::id()));
            fs::write(&tmp_bak, &bytes).map_err(|e| Error::os(&e, &tmp_bak))?;
            if let Err(e) = fs::rename(&tmp_bak, bak_p) {
                let _ = fs::remove_file(&tmp_bak);
                return Err(Error::os(&e, bak_p));
            }
            report.push(format!("백업함: {}", base::pathstr(bak)));
        }
    }

    dg.write_atomic(target)?;
    if !keep_draft {
        let _ = fs::remove_file(draft_p);
    }
    let after_hash = graph::file_fingerprint(target);
    let touched_ids: Vec<String> = dg.records.keys().cloned().collect();
    let hash_note = after_hash.as_deref().map_or(String::new(), |h| format!(" · 지문 {h}"));
    report.push(format!(
        "교체함: {} ({}개 기록{hash_note})",
        base::pathstr(target),
        dg.records.len()
    ));
    Ok(SwitchResult { lines: report, touched_ids, after_hash })
}
