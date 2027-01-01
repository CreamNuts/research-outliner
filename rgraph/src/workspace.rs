//! A repository can opt into one live store. The tracked file remains a snapshot.
//! Never infer consent to migrate from the number of checkouts.
use crate::{
    apply,
    base::{self, Error, Result},
    check, graph,
};
use serde_json::{json, Map, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const SNAP: &str = "research/graph.jsonl";
const STORE: &str = "research-memory-v1";
pub fn git_command() -> Command {
    let mut cmd = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    cmd
}
fn git(root: &Path, args: &[&str]) -> Option<String> {
    let (ok, out) = base::output(
        git_command().arg("-C").arg(root).args(args),
        Duration::from_secs(2),
    )?;
    ok.then(|| {
        String::from_utf8(out)
            .ok()
            .map(|s| s.trim_end_matches('\n').to_owned())
    })
    .flatten()
}
fn root(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|p| p.join(".git").exists())
}
fn store(tree: &Path) -> Option<PathBuf> {
    let dot = tree.join(".git");
    if !dot.exists() {
        return None;
    }
    let gitdir = if dot.is_dir() {
        dot
    } else {
        let raw = fs::read_to_string(dot).ok()?;
        tree.join(
            raw.trim_end_matches(['\r', '\n'])
                .strip_prefix("gitdir: ")?,
        )
    };
    let common = match fs::read_to_string(gitdir.join("commondir")) {
        Ok(raw) => gitdir.join(raw.trim_end_matches(['\r', '\n'])),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => gitdir,
        _ => return None,
    };
    if !common.is_dir() {
        return None;
    }
    Some(base::realpath(&common).join(STORE))
}
// Discovery may see a checkout snapshot when registration is inaccessible.
// Both session lookup and graph reads must validate the target before use.
fn registration(tree: &Path) -> Result<Option<PathBuf>> {
    let dot = tree.join(".git");
    if !dot.try_exists().map_err(|e| Error::os(&e, &dot))? {
        return Ok(None);
    }
    let s = store(tree).ok_or_else(|| Error::cli("Git 공통 디렉터리를 확인할 수 없습니다"))?;
    if !s.try_exists().map_err(|e| Error::os(&e, &s))? {
        return Ok(None);
    }
    let live = s.join(SNAP);
    if s.is_symlink() || !live.is_file() || live.is_symlink() || s.join("research").is_symlink() {
        return Err(Error::cli(
            "공유 원본 확인 실패 · 이전 스냅샷으로 자동 전환하지 않습니다",
        ));
    }
    Ok(Some(live))
}
pub fn active(tree: &Path) -> Option<PathBuf> {
    registration(tree).ok().flatten()
}
pub fn check_target(p: &Path) -> Result<()> {
    if let Some(t) = p
        .parent()
        .and_then(Path::parent)
        .filter(|t| t.join(SNAP) == p)
    {
        if registration(t)?.is_some() {
            return Err(Error::cli("공유 전환 중 · 원본을 다시 확인하세요"));
        }
    }
    Ok(())
}
pub fn resolve(path: &Path) -> PathBuf {
    let p = base::realpath(path);
    p.parent()
        .and_then(Path::parent)
        .filter(|t| t.join(SNAP) == p)
        .and_then(active)
        .unwrap_or(p)
}
// MCP passes project_dir per request. Do not let the server's launch directory
// supply evidence paths or provenance for a different client.
thread_local! { static CLIENT: std::cell::RefCell<Option<PathBuf>>=const{std::cell::RefCell::new(None)}; }
pub fn client(p: &Path) {
    CLIENT.with(|c| c.replace(Some(p.to_owned())));
}
fn tree_for(path: &str) -> Option<PathBuf> {
    let start = CLIENT
        .with(|c| c.borrow().clone())
        .unwrap_or_else(base::cwd);
    if start.ends_with("research-memory-v1/research/graph.jsonl") {
        return None;
    }
    let t = root(&start)?;
    (t.join(SNAP) == Path::new(path) || active(t).as_deref() == Some(Path::new(path)))
        .then(|| t.to_owned())
}
pub fn evidence(path: &str) -> PathBuf {
    tree_for(path)
        .map(|t| t.join(SNAP))
        .unwrap_or_else(|| path.into())
}
fn code(t: &Path) -> Value {
    let head = git(t, &["rev-parse", "--verify", "HEAD"]);
    let dirty = git(
        t,
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--",
            ".",
            ":(exclude)research/graph.jsonl",
            ":(exclude)research/.graph/**",
        ],
    )
    .map(|s| !s.is_empty());
    json!({"head":head,"dirty":dirty,"branch":git(t,&["symbolic-ref","--short","HEAD"]),
       "tree":&base::sha1_hex(t.as_os_str().as_encoded_bytes())[..12]})
}
pub fn origin(path: &str) -> Map<String, Value> {
    let mut m = Map::new();
    if let Some(t) = tree_for(path) {
        m.insert("origin".into(), code(&t));
    }
    m
}
pub fn stamp(mut m: Map<String, Value>) -> Map<String, Value> {
    if !m.is_empty() {
        m.insert("uid".into(), json!(token()));
    }
    m
}
fn token() -> String {
    base::sha1_hex(
        format!(
            "{}:{}:{:?}",
            base::now_iso(),
            std::process::id(),
            base::cwd()
        )
        .as_bytes(),
    )
}
pub fn note_amendment(o: &mut graph::Outcome, origin: &Map<String, Value>) {
    let revision = json!({"at":base::now_iso(),"origin":origin.get("origin")});
    o.extra.insert("amended".into(), revision);
}

fn identity(t: &Path, head: &str) -> String {
    format!(
        "{}@{}",
        base::sha1_hex(t.as_os_str().as_encoded_bytes()),
        head
    )
}

pub fn checkout(path: &str) -> Option<String> {
    let t = tree_for(path)?;
    Some(identity(&t, &git(&t, &["rev-parse", "--verify", "HEAD"])?))
}

pub fn code_warning(path: &str, seen: Option<&str>) -> Option<&'static str> {
    let t = tree_for(path)?;
    let state = code(&t);
    let current = state["head"].as_str().map(|head| identity(&t, head));
    (current.is_none() || current.as_deref()!=seen || state["dirty"]!=false)
        .then_some("코드 상태가 달라졌거나 확인되지 않았습니다. 이전 결과를 재사용하기 전에 실행 환경과 근거를 대조하세요.")
}

fn pending_count(t: &Path) -> Result<usize> {
    let dir = pending(t);
    if dir.is_symlink() || dir.parent().unwrap().is_symlink() || t.join("research").is_symlink() {
        return Err(Error::cli("대기 폴더 링크 거부"));
    }
    match fs::read_dir(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(Error::os(&e, &dir)),
        Ok(mut entries) => {
            entries.try_fold(0, |n, e| e.map(|_| n + 1).map_err(|e| Error::os(&e, &dir)))
        }
    }
}

pub fn pending_notice(path: &str) -> Option<String> {
    let t = tree_for(path)?;
    let Ok(n) = pending_count(&t) else {
        return Some("대기 요청 확인 실패 · 작업 폴더 삭제 금지".into());
    };
    (n>0).then(||format!("미반영 요청 {n}건 · 작업 폴더 삭제 전 권한 있는 에이전트가 대기 파일 검토 후 workspace flush 및 결과 확인"))
}
fn pending(t: &Path) -> PathBuf {
    t.join("research/.graph/pending")
}
pub fn status(path: &str) -> Option<Value> {
    let t = tree_for(path)?;
    Some(status_for(&t, path, pending_count(&t).ok()))
}
fn status_for(t: &Path, path: &str, count: Option<usize>) -> Value {
    let shared = active(t).is_some();
    let snapshot = graph::file_fingerprint(&t.join(SNAP).to_string_lossy());
    json!({"code":code(t),"shared":shared,"snapshot_matches":snapshot.as_ref().map(|s|Some(s)==graph::file_fingerprint(path).as_ref()),
        "pending":count})
}
fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", token()));
    let mut f = fs::File::create_new(&tmp).map_err(|e| Error::os(&e, &tmp))?;
    if let Err(e) = f
        .write_all(bytes)
        .and_then(|_| f.sync_all())
        .and_then(|_| fs::rename(&tmp, path))
    {
        let _ = fs::remove_file(&tmp);
        return Err(Error::os(&e, path));
    }
    Ok(())
}
fn copy(src: &Path, dst: &Path) -> Result<()> {
    if src.is_symlink() {
        return Err(Error::cli("공유 전환 중 심볼릭 링크 발견 · 기존 원본 유지"));
    }
    if src.is_dir() {
        fs::create_dir(dst).map_err(|e| Error::os(&e, dst))?;
        for e in fs::read_dir(src).map_err(|e| Error::os(&e, src))? {
            let e = e.map_err(|e| Error::os(&e, src))?;
            if e.file_name() != "lock" {
                copy(&e.path(), &dst.join(e.file_name()))?;
            }
        }
    } else if src.is_file() {
        fs::copy(src, dst).map_err(|e| Error::os(&e, src))?;
    } else {
        return Err(Error::cli("일반 파일만 공유할 수 있습니다"));
    }
    Ok(())
}
fn read(p: &Path) -> Result<graph::Graph> {
    let g = graph::load_snapshot(&p.to_string_lossy())?;
    g.ensure_clean()?;
    if g.schema != graph::SCHEMA {
        return Err(Error::cli("그래프 스키마 불일치"));
    }
    Ok(g)
}
fn share(t: &Path, s: &Path) -> Result<()> {
    let snap = t.join(SNAP);
    if t.join("research").is_symlink()
        || snap.is_symlink()
        || t.join("research/.graph").is_symlink()
    {
        return Err(Error::cli("공유 전환 중 링크 경로 거부"));
    }
    let _guard = graph::lock_for(&snap.to_string_lossy())?;
    let _events = base::lock(&t.join("research/.graph/events.lock"))?;
    if s.exists() {
        return Err(Error::cli("공유 저장소가 이미 있습니다"));
    }
    let g = read(&snap)?;
    let list = git(t, &["worktree", "list", "--porcelain", "-z"])
        .ok_or_else(|| Error::cli("워크트리 목록 확인 실패"))?;
    for line in list.split('\0').filter_map(|l| l.strip_prefix("worktree ")) {
        let other = Path::new(line);
        if base::realpath(other) == t {
            continue;
        }
        let p = other.join(SNAP);
        if (p.try_exists().map_err(|e| Error::os(&e, &p))?
            && read(&p)?.fingerprint != g.fingerprint)
            || other.join("research/.graph").exists()
        {
            return Err(Error::cli(
                "다른 워크트리에 별도 연구 기록이 있습니다. 양쪽 원본을 유지합니다",
            ));
        }
    }
    let stage = s.with_extension(token());
    fs::create_dir(&stage).map_err(|e| Error::os(&e, &stage))?;
    let result = (|| {
        let folder = stage.join("research");
        fs::create_dir(&folder).map_err(|e| Error::os(&e, &folder))?;
        copy(&snap, &stage.join(SNAP))?;
        copy(&t.join("research/.graph"), &folder.join(".graph"))?;
        copy(&snap, &stage.join("base.jsonl"))?;
        if read(&stage.join(SNAP))?.fingerprint != g.fingerprint
            || read(&snap)?.fingerprint != g.fingerprint
        {
            return Err(Error::cli("전환 중 원본 변경"));
        }
        fs::rename(&stage, s).map_err(|e| Error::os(&e, s))
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}
// Only disjoint new records can be imported automatically. Never turn a
// missing row into an implicit deletion or resurrect a reverted decision.
fn exchange(t: &Path, s: &Path, export: bool) -> Result<()> {
    let snap = t.join(SNAP);
    let live = s.join(SNAP);
    if t.join("research/.graph").is_symlink() {
        return Err(Error::cli("스냅샷 상태 링크 경로 거부"));
    }
    let _a = graph::lock_for(&live.to_string_lossy())?;
    if snap.is_symlink() || t.join("research").is_symlink() {
        return Err(Error::cli("스냅샷 링크 경로 거부"));
    }
    let lock = graph::lock_path(&snap.to_string_lossy())?;
    crate::sessions::make_dir(&snap.to_string_lossy(), &lock)?;
    let _b = base::lock(&lock)?;
    let mut g = read(&live)?;
    let baseline = s.join(format!(
        "base-{}.jsonl",
        base::sha1_hex(t.as_os_str().as_encoded_bytes())
    ));
    let known = s.join(format!(
        "export-{}.jsonl",
        graph::file_fingerprint(&snap.to_string_lossy()).unwrap_or_default()
    ));
    let base = read(&if baseline.exists() {
        baseline.clone()
    } else if known.is_file() {
        known
    } else {
        s.join("base.jsonl")
    })?;
    if export {
        if snap.exists()
            && ![base.fingerprint, g.fingerprint.clone()].contains(&read(&snap)?.fingerprint)
        {
            return Err(Error::cli("스냅샷 변경 감지 · 덮어쓰지 않습니다"));
        }
        let bytes = fs::read(&live).map_err(|e| Error::os(&e, &live))?;
        write(&s.join(format!("export-{}.jsonl", g.fingerprint)), &bytes)?;
        write(&snap, &bytes)?;
        return write(&baseline, &bytes);
    }
    let bytes = fs::read(&snap).map_err(|e| Error::os(&e, &snap))?;
    let incoming = read(&snap)?;
    if base::sha1_hex(&bytes)[..12] != incoming.fingerprint {
        return Err(Error::cli("스냅샷 변경 감지"));
    }
    let header = |x: &graph::Graph| x.to_jsonl().lines().next().unwrap().to_owned();
    if header(&incoming) != header(&base) || header(&g) != header(&base) {
        return Err(Error::cli("서로 다른 프로젝트 헤더"));
    }
    for (id, r) in &base.records {
        let Some(next) = incoming.records.get(id) else {
            return Err(Error::cli(format!("스냅샷 삭제 발견: {id} · 원본 보존")));
        };
        if next.to_jsonl_line() == r.to_jsonl_line() {
            continue;
        }
        let old = g
            .records
            .get(id)
            .ok_or_else(|| Error::cli(format!("삭제·수정 충돌: {id}")))?;
        if old.to_jsonl_line() == next.to_jsonl_line() {
            continue;
        }
        // Accept append-only evidence and position histories on an untouched
        // record. A rewrite, decision change or concurrent edit needs review.
        let mut prefix = next.clone();
        prefix.positions.truncate(r.positions.len());
        prefix.outcomes.truncate(r.outcomes.len());
        if old.to_jsonl_line() != r.to_jsonl_line() || prefix.to_jsonl_line() != r.to_jsonl_line() {
            return Err(Error::cli(format!(
                "스냅샷 수정 충돌: {id} · 양쪽 원본 보존"
            )));
        }
        g.records.insert(id.clone(), next.clone());
    }
    for (id, r) in incoming.records {
        if base.records.contains_key(&id) {
            continue;
        }
        if let Some(old) = g.records.get(&id) {
            if old.to_jsonl_line() != r.to_jsonl_line() {
                return Err(Error::cli(format!("추가 기록 충돌: {id}")));
            }
        } else {
            g.records.insert(id, r);
        }
    }
    let merged = graph::parse(&g.to_jsonl(), &g.path);
    if let Some(v) = check::check(&merged, None).first() {
        return Err(Error::cli(v.message.clone()));
    }
    merged.write_atomic(&g.path)?;
    write(&baseline, &bytes)
}

pub fn record_hashes(g: &graph::Graph, ids: &[String]) -> Value {
    let mut map = Map::new();
    for id in ids {
        map.insert(
            id.clone(),
            json!(g
                .get(id)
                .map(|r| base::sha1_hex(r.to_jsonl_line().as_bytes()))),
        );
    }
    Value::Object(map)
}
pub fn defer(
    path: &str,
    payload: &Value,
    key: Option<&crate::conv::Key>,
    maintenance: bool,
    err: Error,
) -> Error {
    if err.kind != "PermissionError" {
        return err;
    }
    let Some(t) = tree_for(path).filter(|t| active(t).is_some()) else {
        return err;
    };
    let dir = pending(&t);
    if t.join("research").is_symlink() || dir.parent().unwrap().is_symlink() || dir.is_symlink() {
        return err;
    }
    let mut p = payload.clone();
    let Some(obj) = p.as_object_mut() else {
        return err;
    };
    obj.entry("request_id").or_insert(json!(token()));
    let Ok(g) = read(Path::new(path)) else {
        return err;
    };
    let Ok(r) = apply::execute(path, &p, true, key.map(|k| k.short()).as_deref()) else {
        return err;
    };
    if r.duplicate || r.touched_ids.is_empty() {
        return err;
    }
    let name = format!("{:.6}-{}", base::unix_now(), token());
    let dest = dir.join(name);
    if crate::sessions::make_dir(&t.join(SNAP).to_string_lossy(), &dest).is_err() {
        return err;
    }
    let data = json!({"payload":p,"key":key.map(|k|k.as_str()),"maintenance":maintenance,
       "base":g.fingerprint,"records":record_hashes(&g,&r.touched_ids),"origin":origin(path)});
    if write(&dest, data.to_string().as_bytes()).is_err() {
        return err;
    }
    Error::cli("공유 쓰기 권한 없음 · 로컬 대기 중. 워크트리 삭제 전 권한 있는 에이전트가 요청을 확인하고 workspace flush로 반영하세요")
}

fn replay(p: &Path, path: &str) -> Result<()> {
    if !p.is_file() || p.is_symlink() {
        return Err(Error::cli("잘못된 대기 파일"));
    }
    let v: Value = serde_json::from_slice(&fs::read(p).map_err(|e| Error::os(&e, p))?)
        .map_err(|e| Error::cli(e.to_string()))?;
    let mut payload = v["payload"].clone();
    let key = v["key"].as_str().and_then(crate::conv::Key::parse);
    let who = key.as_ref().map(|k| k.short());
    let g = read(Path::new(path))?;
    let ops = payload
        .get("ops")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::cli("손상된 대기 요청"))?;
    if payload.get("request_id").and_then(Value::as_str).is_none() {
        return Err(Error::cli("대기 요청 ID 없음"));
    }
    let dry = apply::execute(path, &payload, true, who.as_deref())?;
    if !dry.duplicate
        && v["base"] != g.fingerprint
        && (v["records"] != record_hashes(&g, &dry.touched_ids)
            || ops.iter().any(|op| op["op"] == "position"))
    {
        return Err(Error::cli("대기 요청의 대상 변경 · 원본과 요청 보존"));
    }
    payload
        .as_object_mut()
        .ok_or_else(|| Error::cli("손상된 대기 요청"))?
        .entry("expect_hash")
        .or_insert(json!(g.fingerprint));
    let result = apply::execute_with_origin(
        path,
        &payload,
        false,
        who.as_deref(),
        v["origin"].as_object().cloned(),
    )?;
    if result.unverified {
        return Err(Error::cli("기존 요청 결과 재검증 필요"));
    }
    if let Some(key) = key.filter(|_| !result.duplicate) {
        crate::sessions::append(
            path,
            &key,
            crate::sessions::New::Write {
                deferred: true,
                ids: &result.touched_ids,
                primary: result.primary_id.as_deref(),
                hash: result.after_hash.as_deref(),
                maintenance: v["maintenance"] == true,
                outcomes: &result.outcomes,
            },
        )?;
    }
    fs::remove_file(p).map_err(|e| Error::os(&e, p))
}
fn flush(t: &Path, path: &str) -> Result<()> {
    let dir = pending(t);
    if pending_count(t)? == 0 {
        return Ok(());
    }
    if dir.is_symlink() || dir.parent().unwrap().is_symlink() || t.join("research").is_symlink() {
        return Err(Error::cli("대기 폴더 링크 거부"));
    }
    let mut files = fs::read_dir(&dir)
        .map_err(|e| Error::os(&e, &dir))?
        .map(|r| r.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|e| Error::os(&e, &dir))?;
    files.sort();
    let mut failure = None;
    for p in files {
        if let Err(e) = replay(&p, path) {
            failure = Some(e)
        }
    }
    failure.map_or(Ok(()), Err)
}
pub fn run(action: &str) -> Result<i32> {
    let cwd = base::realpath(&base::cwd());
    let t = root(&cwd).ok_or_else(|| Error::cli("Git 작업 트리가 필요합니다"))?;
    let s = store(t).ok_or_else(|| Error::cli("Git 공통 디렉터리 확인 실패"))?;
    registration(t)?;
    let path = resolve(&t.join(SNAP));
    match action {
        "status" => (),
        "share" => share(t, &s)?,
        "import" | "export" if s.exists() => exchange(t, &s, action == "export")?,
        "flush" if s.exists() => flush(t, &path.to_string_lossy())?,
        _ => {
            return Err(Error::cli(
                "workspace status|share|import|export|flush · 공유 전환 여부를 확인하세요",
            ))
        }
    }
    println!(
        "{}",
        status_for(
            t,
            &resolve(&t.join(SNAP)).to_string_lossy(),
            Some(pending_count(t)?)
        )
    );
    Ok(0)
}

// Translate a denied single mutation to the same validated envelope as apply.
// Never save or execute shell commands from a checkout.
pub fn defer_single(a: &crate::Args, err: Error) -> Error {
    if err.kind != "PermissionError" || !matches!(a.cmd, "set" | "add" | "outcome" | "position") {
        return err;
    }
    let caller = crate::Caller::from_env();
    let Ok(path) = crate::resolve_graph(a.graph.as_deref(), &caller) else {
        return err;
    };
    // A denied lock can precede cmd_set's kind check. Recheck before queuing canonical --why.
    if a.reason_alias && a.cmd == "set" {
        let Ok(g) = read(Path::new(&path)) else { return err };
        let id = crate::clean_id(a.one("id").unwrap_or(""));
        if !g.resolve(&id).is_some_and(|k| g.records[k].kind == "Decision") {
            return err;
        }
    }
    let mut op = json!({"op":a.cmd});
    for (k, v) in &a.positionals {
        if let Some(s) = v.first() {
            op[*k] = json!(s)
        }
    }
    for flag in &a.flags {
        op[flag.trim_start_matches('-').replace('-', "_")] = json!(true)
    }
    for (k, v) in &a.options {
        let field = k
            .trim_start_matches('-')
            .replace('-', "_")
            .replace("rm_", "remove_");
        match field.as_str() {
            "amend" => {
                op["op"] = json!(format!("{}_amend", a.cmd));
                op["target"] = json!(v.last())
            }
            "shows" => {
                let mut shows = vec![];
                for raw in v {
                    let Ok(s) = apply::parse_show(raw) else {
                        return err;
                    };
                    shows.push(json!({"dir":s.dir,"path":s.path,"caption":s.caption}));
                }
                op[field] = json!(shows)
            }
            "ref" | "remove_ref" | "append_detail" | "replaces" => op[field] = json!(v),
            "supports" | "weakens" | "covers" | "on" | "uses" | "was" | "unlink"
            | "supported_by" | "weakened_by" | "remove_uses" => {
                op[field] = json!(v
                    .iter()
                    .flat_map(|s| s.split(','))
                    .map(str::trim)
                    .collect::<Vec<_>>())
            }
            _ if v.len() == 1 => op[field] = json!(v[0]),
            _ => return err,
        }
    }
    let key = crate::sessions::peek(&caller)
        .filter(|p| p.graph == path)
        .map(|p| p.session.key);
    defer(&path, &json!({"ops":[op]}), key.as_ref(), false, err)
}
pub fn local_session(path: &str, key: &crate::conv::Key) -> Option<PathBuf> {
    let t = tree_for(path).filter(|t| active(t).is_some())?;
    let dir = t.join("research/.graph/local-sessions");
    if dir.is_symlink() || t.join("research").is_symlink() || t.join("research/.graph").is_symlink()
    {
        return None;
    }
    Some(dir.join(format!("{}.jsonl", key.file_name())))
}
