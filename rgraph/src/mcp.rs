//! Optional stdio MCP server (`rgraph mcp`) built directly into the static `rgraph` binary.
//!
//! Exposes three schema-pinned tools (`rgraph_brief`, `rgraph_find`, `rgraph_apply`) directly
//! over the shared Rust engine with optional Git provenance, common validation rules and strict
//! per-request graph & session attribution (never relying on startup CWD or global pointers).

use crate::apply;
use crate::base::{self, Error, Result};
use crate::check;
use crate::conv::Key;
use crate::find::{self, FindOpts};
use crate::graph::{self, load};
use crate::sessions::{self, New};
use crate::text;
use crate::where_cmd;
use serde_json::{json, Map, Value};
use std::io::{self, BufRead, Write};
use std::path::Path;

fn resolve_mcp_graph(args: &Map<String, Value>) -> Result<String> {
    let raw_graph = match args.get("graph") {
        None => None,
        Some(Value::String(s)) => {
            let t = base::strip(s);
            if t.is_empty() {
                return Err(Error::cli("`graph` 값이 비어 있습니다 (절대 경로를 지정하세요)"));
            }
            Some(t)
        }
        Some(_) => return Err(Error::cli("`graph`는 문자열(절대 경로)이어야 합니다")),
    };
    let raw_dir = match args.get("project_dir") {
        None => None,
        Some(Value::String(s)) => {
            let t = base::strip(s);
            if t.is_empty() {
                return Err(Error::cli("`project_dir` 값이 비어 있습니다 (절대 경로를 지정하세요)"));
            }
            Some(t)
        }
        Some(_) => return Err(Error::cli("`project_dir`는 문자열(절대 경로)이어야 합니다")),
    };
    if raw_graph.is_some() && raw_dir.is_some() {
        return Err(Error::cli("`graph`와 `project_dir`는 동시에 지정할 수 없습니다 (하나만 지정하세요)"));
    }
    if let Some(p) = raw_graph {
        let path = Path::new(p);
        if !path.is_absolute() {
            return Err(Error::cli(format!(
                "MCP `graph`는 절대 경로여야 합니다 (서버 작업 디렉터리 의존 방지): `{p}`"
            )));
        }
        crate::workspace::client(&base::realpath(path));
        let real = crate::workspace::resolve(path);
        if !real.is_file() {
            return Err(Error::cli(format!("지정한 graph 파일이 없습니다: {}", real.display())));
        }
        return Ok(real.to_string_lossy().into_owned());
    }
    if let Some(dir) = raw_dir {
        let path = Path::new(dir);
        if !path.is_absolute() {
            return Err(Error::cli(format!(
                "MCP `project_dir`는 절대 경로여야 합니다 (서버 작업 디렉터리 의존 방지): `{dir}`"
            )));
        }
        let root = base::realpath(path);
        if !root.is_dir() {
            return Err(Error::cli(format!("지정한 project_dir이 폴더가 아닙니다: {}", root.display())));
        }
        crate::workspace::client(&root);
        let found = graph::find_under(&root);
        return match found.as_slice() {
            [one] => Ok(base::realpath(one).to_string_lossy().into_owned()),
            [] => Err(Error::cli(format!("{} 아래에서 graph.jsonl을 찾지 못했습니다.", root.display()))),
            many => {
                let listed: Vec<String> = many.iter().map(|p| p.strip_prefix(&root).unwrap_or(p).display().to_string()).collect();
                Err(Error::cli(format!(
                    "graph.jsonl이 여러 개입니다 ({}). 모호한 쓰기를 막기 위해 `graph`에 정확한 절대 경로를 지정하세요.",
                    listed.join(", ")
                )))
            }
        };
    }
    Err(Error::cli(
        "MCP 호출에는 대상 그래프의 절대 경로를 명시해야 합니다 (`graph`: graph.jsonl 절대 경로, 또는 단일 그래프가 있는 `project_dir` 절대 경로).",
    ))
}

fn opt_str_strict(args: &Map<String, Value>, k: &str) -> Result<Option<String>> {
    match args.get(k) {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(base::strip(s).to_string()).filter(|x| !x.is_empty())),
        Some(_) => Err(Error::cli(format!("`{k}`는 문자열이어야 합니다"))),
    }
}

fn opt_bool_strict(args: &Map<String, Value>, k: &str) -> Result<bool> {
    match args.get(k) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(Error::cli(format!("`{k}`는 불리언(true/false)이어야 합니다"))),
    }
}

fn opt_str_list_strict(args: &Map<String, Value>, k: &str) -> Result<Vec<String>> {
    match args.get(k) {
        None => Ok(Vec::new()),
        Some(Value::String(s)) => Ok(s.split(',').map(base::strip).filter(|x| !x.is_empty()).map(str::to_string).collect()),
        Some(Value::Array(a)) => {
            let mut out = Vec::with_capacity(a.len());
            for (idx, item) in a.iter().enumerate() {
                let Some(s) = item.as_str() else {
                    return Err(Error::cli(format!("`{k}[{idx}]`는 문자열이어야 합니다")));
                };
                let t = base::strip(s);
                if !t.is_empty() {
                    out.push(t.to_string());
                }
            }
            Ok(out)
        }
        Some(_) => Err(Error::cli(format!("`{k}`는 문자열 배열이어야 합니다"))),
    }
}

fn reject_unknown_keys(args: &Map<String, Value>, allowed: &[&str], tool: &str) -> Result<()> {
    for k in args.keys() {
        if !allowed.contains(&k.as_str()) {
            return Err(Error::cli(format!("{tool}: 알 수 없는 인자 `{k}` (허용: {})", allowed.join(", "))));
        }
    }
    Ok(())
}

fn tools_list() -> Value {
    let mut apply_props = match apply::ops_schema() {
        Value::Object(mut m) => m.remove("properties").and_then(|v| v.as_object().cloned()).unwrap_or_default(),
        _ => Map::new(),
    };
    apply_props.insert("graph".into(), json!({"type": "string", "description": "대상 graph.jsonl 경로 (다중 worktree/그래프 환경 권장)"}));
    apply_props.insert("project_dir".into(), json!({"type": "string", "description": "단일 graph.jsonl이 있는 프로젝트 폴더 (모호하면 거부)"}));
    apply_props.insert("maintenance".into(), json!({"type":"boolean","description":"현재 연구 방향을 유지하는 정리 작업"}));
    apply_props.insert("dry_run".into(), json!({"type": "boolean", "description": "true면 검증만 수행하고 디스크에 쓰지 않음"}));
    apply_props.insert("session_key".into(), json!({"type": "string", "description": "선택: 기록 귀속 대화 키 (예: t3:<thread>, claude:<sid>)"}));

    json!({
        "tools": [
            {
                "name": "rgraph_brief",
                "description": "연구 그래프(graph.jsonl)를 읽기 전용으로 조회합니다. 기본 mode='brief'는 `question`이 있으면 그 가지(입장·실험 흐름·시도와 결과·주장과 근거·연결된 기록)를, 없으면 프로젝트 전체 현황을 반환합니다.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "graph": { "type": "string", "description": "graph.jsonl 파일 경로" },
                        "project_dir": { "type": "string", "description": "단일 graph.jsonl이 있는 프로젝트 폴더" },
                        "mode": { "type": "string", "enum": ["brief", "scope", "outline", "show", "where", "check"], "default": "brief" },
                        "question": { "type": "string", "description": "brief/scope 대상 질문 id 또는 키워드" },
                        "ids": { "type": "array", "items": { "type": "string" }, "description": "show/check 대상 기록 id 목록" },
                        "full": { "type": "boolean", "description": "scope/show/check에서 생략 없이 전체 출력" }
                    }
                }
            },
            {
                "name": "rgraph_find",
                "description": "graph.jsonl에서 키워드·종류·상태·분기·ref 경로·기간으로 결정론적 검색을 수행합니다 (raw JSONL 직접 파싱 불필요).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "graph": { "type": "string", "description": "graph.jsonl 파일 경로" },
                        "project_dir": { "type": "string", "description": "단일 graph.jsonl이 있는 프로젝트 폴더" },
                        "query": { "type": "string", "description": "공백 구분 키워드 (AND 매칭)" },
                        "kind": { "type": "array", "items": { "type": "string", "enum": ["question", "claim", "work", "decision"] } },
                        "status": { "type": "array", "items": { "type": "string" } },
                        "under": { "type": "string", "description": "특정 Question과 그 하위 분기로 제한" },
                        "ref": { "type": "string", "description": "ref/shows 경로 부분 일치" },
                        "since": { "type": "string", "description": "YYYY-MM-DD 이후" },
                        "until": { "type": "string", "description": "YYYY-MM-DD 이전" },
                        "limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 20 },
                        "offset": { "type": "integer", "minimum": 0, "default": 0, "description": "건너뛸 결과 수 (다음 페이지는 JSON의 next_offset)" },
                        "json": { "type": "boolean", "description": "true면 구조화 JSON 문자열 반환" }
                    }
                }
            },
            {
                "name": "rgraph_apply",
                "description": "실험 결과·주장·입장(유지 확인 포함)·결정을 단일 lock과 사전 검증으로 원자적 일괄 기록합니다. 하나라도 실패하면 변경 0건.",
                "inputSchema": {
                    "type": "object",
                    "required": ["ops"],
                    "properties": Value::Object(apply_props)
                }
            }
        ]
    })
}

fn call_brief(args: &Map<String, Value>) -> Result<String> {
    reject_unknown_keys(args, &["graph", "project_dir", "mode", "question", "ids", "full"], "rgraph_brief")?;
    let graph_path = resolve_mcp_graph(args)?;
    let g = load(&graph_path)?;
    let mode = opt_str_strict(args, "mode")?.unwrap_or_else(|| "brief".to_string());
    let full = opt_bool_strict(args, "full")?;
    if mode != "check" {
        if let Some(guard) = text::integrity_guard(&g) { return Err(Error::cli(guard)); }
    }
    match mode.as_str() {
        "brief" => {
            if let Some(q) = opt_str_strict(args, "question")? {
                let qid = g
                    .get(&q)
                    .and_then(|r| g.home(&r.id))
                    .ok_or_else(|| Error::cli(format!("질문 `{q}`를 그래프에서 찾지 못했습니다 (`mode: \"outline\"` 또는 `rgraph_find` 참고)")))?;
                Ok(text::scope(&g, qid, Some(text::SCOPE_BUDGET))?.0)
            } else {
                let ol = text::outline(&g, 3200.min(text::OUTLINE_BUDGET), text::MapView::Stances);
                let rem = (text::ON_BUDGET - 1).saturating_sub(text::size(&ol) + 2);
                let pb = text::project_brief(&g, &[], rem);
                Ok(text::join_within_budget(&[ol, pb], text::ON_BUDGET - 1))
            }
        }
        "scope" => {
            let want = opt_str_strict(args, "question")?.ok_or_else(|| Error::cli("mode='scope'에는 `question`이 필요합니다"))?;
            let r = g.get(&want).ok_or_else(|| Error::cli(format!("`{want}`가 그래프에 없습니다")))?;
            let budget = if full { None } else { Some(text::SCOPE_BUDGET) };
            let (out, _) = text::scope(&g, g.home(&r.id).unwrap_or(&r.id), budget)?;
            Ok(out)
        }
        "outline" => Ok(text::outline(&g, text::OUTLINE_BUDGET, text::MapView::Stances)),
        "show" => {
            let ids = opt_str_list_strict(args, "ids")?;
            if ids.is_empty() {
                return Err(Error::cli("mode='show'에는 `ids` 배열이 필요합니다"));
            }
            let (out, _) = text::show(&g, &ids, full);
            Ok(out)
        }
        "where" => Ok(where_cmd::render_json_compact(&g, None)),
        "check" => {
            let ids = opt_str_list_strict(args, "ids")?;
            let id_filter = (!ids.is_empty()).then_some(ids);
            let problems = check::check(&g, id_filter.as_deref());
            let warns = if id_filter.is_none() || full { check::warnings(&g, id_filter.as_deref()) } else { Vec::new() };
            let mut out: Vec<String> = problems.iter().map(ToString::to_string).collect();
            out.extend(check::render_warnings(&g, &warns, full));
            out.push(if problems.is_empty() { "위반 없음".to_string() } else { format!("위반 {}건", problems.len()) });
            Ok(out.join("\n"))
        }
        other => Err(Error::cli(format!("알 수 없는 mode `{other}` (brief|scope|outline|show|where|check)"))),
    }
}

fn call_find(args: &Map<String, Value>) -> Result<String> {
    reject_unknown_keys(
        args,
        &["graph", "project_dir", "query", "kind", "status", "under", "ref", "since", "until", "limit", "offset", "json"],
        "rgraph_find",
    )?;
    let graph_path = resolve_mcp_graph(args)?;
    let g = load(&graph_path)?;
    let limit = match args.get("limit") {
        None => find::DEFAULT_LIMIT,
        Some(Value::Number(n)) => {
            let v = n.as_u64().ok_or_else(|| Error::cli("`limit`은 양의 정수여야 합니다"))? as usize;
            if v == 0 || v > find::MAX_LIMIT {
                return Err(Error::cli(format!("`limit`은 1~{} 범위여야 합니다", find::MAX_LIMIT)));
            }
            v
        }
        Some(_) => return Err(Error::cli("`limit`은 정수여야 합니다")),
    };
    let offset = match args.get("offset") {
        None => 0,
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| Error::cli("`offset`은 0 이상의 정수여야 합니다"))?,
        Some(_) => return Err(Error::cli("`offset`은 0 이상의 정수여야 합니다")),
    };
    let as_json = opt_bool_strict(args, "json")?;
    let opts = FindOpts {
        query: opt_str_strict(args, "query")?.unwrap_or_default(),
        kinds: opt_str_list_strict(args, "kind")?,
        statuses: opt_str_list_strict(args, "status")?,
        under: opt_str_strict(args, "under")?,
        ref_substr: opt_str_strict(args, "ref")?,
        since: opt_str_strict(args, "since")?,
        until: opt_str_strict(args, "until")?,
        limit,
        offset,
    };
    let res = find::query(&g, &opts)?;
    if as_json {
        Ok(base::dumps(&find::render_json(&g, &res), false))
    } else {
        Ok(find::render_text(&g, &res, &opts))
    }
}

fn call_apply(args: &Map<String, Value>) -> Result<String> {
    reject_unknown_keys(
        args,
        &["graph", "project_dir", "dry_run", "maintenance", "session_key", "request_id", "expect_hash", "ops"],
        "rgraph_apply",
    )?;
    let graph_path = resolve_mcp_graph(args)?;
    let maintenance = opt_bool_strict(args, "maintenance")?;
    let dry_run = opt_bool_strict(args, "dry_run")?;
    let session_key = match opt_str_strict(args, "session_key")? {
        Some(raw) => Some(Key::parse(&raw).ok_or_else(|| Error::cli(format!("session_key 형식이 잘못됨: `{raw}`")))?),
        None => None,
    };
    let short_tag = session_key.as_ref().map(Key::short);
    // Strip MCP wrapper keys so `apply::execute` can strictly validate top-level payload keys.
    let mut apply_obj = Map::new();
    for k in ["request_id", "expect_hash", "ops"] {
        if let Some(v) = args.get(k) {
            apply_obj.insert(k.to_string(), v.clone());
        }
    }
    let payload = Value::Object(apply_obj);
    let res = apply::execute(&graph_path, &payload, dry_run, short_tag.as_deref()).map_err(|e| if dry_run {e} else {crate::workspace::defer(&graph_path,&payload,session_key.as_ref(),maintenance,e)})?;
    if !res.dry_run && !res.duplicate && !res.touched_ids.is_empty() {
        if let Some(ref key) = session_key {
            let _ = sessions::append(
                &graph_path,
                key,
                New::Write {
                    deferred: false,
                    maintenance,
                    outcomes: &res.outcomes,
                    ids: &res.touched_ids,
                    primary: res.primary_id.as_deref(),
                    hash: res.after_hash.as_deref(),
                },
            );
        }
    }
    let mut out = res.lines;
    out.extend(res.warnings);
    out.extend(res.hints);
    if let Some(h) = res.after_hash.filter(|_| !res.dry_run && !res.duplicate) {
        out.push(format!("지문: {h}"));
    }
    Ok(out.join("\n"))
}

fn is_valid_request_id(v: &Value) -> bool {
    match v {
        Value::String(_) => true,
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

fn handle_request(req: &Value) -> Option<Value> {
    let Some(obj) = req.as_object() else {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": Value::Null,
            "error": {"code": -32600, "message": "invalid request: expected JSON object"}
        }));
    };
    let raw_id = obj.get("id");
    if let Some(v) = raw_id {
        if !is_valid_request_id(v) {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {"code": -32600, "message": "invalid request: id must be a string or integer"}
            }));
        }
    }
    let id = raw_id.cloned();
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": id.unwrap_or(Value::Null),
            "error": {"code": -32600, "message": "invalid jsonrpc version: expected \"2.0\""}
        }));
    }
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Some(json!({
            "jsonrpc": "2.0",
            "id": id.unwrap_or(Value::Null),
            "error": {"code": -32600, "message": "invalid request: missing method"}
        }));
    };

    // Notifications (no `id`) must not emit a response per JSON-RPC 2.0.
    let id = id?;

    let ok = |result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
    let err = |code: i32, message: &str| json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}});

    let params = match obj.get("params") {
        None => None,
        Some(Value::Object(m)) => Some(m),
        Some(_) => return Some(err(-32602, "invalid params: expected JSON object")),
    };

    match method {
        "initialize" => {
            let proto = params
                .and_then(|p| p.get("protocolVersion"))
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            Some(ok(json!({
                "protocolVersion": proto,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "rgraph", "version": env!("CARGO_PKG_VERSION") }
            })))
        }
        "ping" => Some(ok(json!({}))),
        "tools/list" => Some(ok(tools_list())),
        "tools/call" => {
            let Some(p) = params else {
                return Some(err(-32602, "invalid params: tools/call requires params object"));
            };
            let Some(name) = p.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                return Some(err(-32602, "invalid params: missing tool name"));
            };
            let empty = Map::new();
            let args = match p.get("arguments") {
                None => &empty,
                Some(Value::Object(m)) => m,
                Some(_) => return Some(err(-32602, "invalid params: arguments must be a JSON object")),
            };
            let outcome = match name {
                "rgraph_brief" => call_brief(args),
                "rgraph_find" => call_find(args),
                "rgraph_apply" => call_apply(args),
                other => Err(Error::cli(format!("알 수 없는 MCP 도구 `{other}`"))),
            };
            let result = match outcome {
                Ok(text) => json!({"content": [{"type": "text", "text": text}], "isError": false}),
                Err(e) => json!({"content": [{"type": "text", "text": e.msg}], "isError": true}),
            };
            Some(ok(result))
        }
        _ => Some(err(-32601, &format!("method not found: {method}"))),
    }
}

pub fn serve() -> Result<i32> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_request(&req),
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {"code": -32700, "message": format!("parse error: {e}")}
            })),
        };
        if let Some(resp) = response {
            let _ = writeln!(stdout, "{}", base::dumps(&resp, false));
            let _ = stdout.flush();
        }
    }
    Ok(0)
}
