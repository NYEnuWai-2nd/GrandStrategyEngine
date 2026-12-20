//! `gsg-mcp`: GrandStrategyEngine の MCP サーバー (M4c-2)。
//!
//! AI エージェント (Claude Code など) がシナリオの検証・短いシミュレーション・長期の勝率集計を
//! 道具として呼べるようにする。`gsg-core` には通信・非同期の依存を足さず、このクレートが
//! 標準入出力の JSON-RPC 2.0 (1 行 1 メッセージ) を受け持つ。集計は `gsg-cli observe` と同じ
//! [`gsg_cli::observe`] を呼ぶので、同じ引数なら CLI と同じ結果になる。
//!
//! # 道具
//! - `validate_assets`: シナリオを読み込み、`data_hash`・陣営・プロヴィンス数・決定とイベントの数を返す。
//! - `simulate`: シードと tick 数を指定して進め、`state_hash`・決着・陣営ごとの陸地・式の値を返す。
//!   コマンドは `"@<tick> <コンソール行>"` で予約できる (`gsg-cli run --cmd` と同じ書き方)。
//!   `diagnostics: true` (M5a) でスクリプトの診断 (`on_actions` の発火・効果の失敗) を JSON Lines の
//!   文字列 `diagnostics_jsonl` と件数 `diagnostic_counts` で返す (ファイルには書かない)。
//! - `observe`: 複数シードの AI 対 AI の集計 (`gsg-cli observe`)。バランスの基準の合否も返す。
//! - `list_decisions`: 決定と保留中のイベントの一覧 (コンソールの `decisions`)。
//!
//! # 安全
//! どの道具もアセットを読むだけで、ファイルを書かない。重い呼び出しを避けるため、`simulate` の
//! tick 数と `observe` のシード数に上限を置く。

use std::path::PathBuf;

use gsg_core::{
    format_hash, load_from_dir, parse_console_line, script::Bindings, ConsoleAction, Query,
    ReplayRecorder, World,
};
use serde_json::{json, Value};

/// サーバーの名前と版 (`initialize` の `serverInfo`)。
pub const SERVER_NAME: &str = "gsg-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// 対応する MCP の版 (クライアントが別の版を求めたら、こちらの版を返す)。
pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// `simulate` の tick 数の上限。
pub const MAX_SIM_TICKS: u64 = 2_000_000;
/// `observe` のシード数の上限 (CLI より小さくして、1 回の呼び出しが長くなりすぎないようにする)。
pub const MAX_OBSERVE_SEEDS: u64 = 1_000;
/// `simulate` の `diagnostics_jsonl` に入れる行数の上限 (超えた分は `diagnostics_truncated` に数える)。
pub const MAX_SIM_DIAGNOSTIC_LINES: usize = 1_000;

/// JSON-RPC のエラーコード。
mod code {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
}

/// MCP サーバーの状態 (道具は状態を持たないので、初期化の有無だけ)。
#[derive(Debug, Default)]
pub struct Server {
    initialized: bool,
}

impl Server {
    pub fn new() -> Self {
        Self::default()
    }

    /// 1 行を処理し、返す行があれば返す (通知には返さない)。
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return Some(error_reply(&Value::Null, code::PARSE_ERROR, &format!("JSON を読めません: {e}"))),
        };
        self.handle(&msg).map(|v| v.to_string())
    }

    /// 1 メッセージを処理する。
    pub fn handle(&mut self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            // 応答 (クライアントからの result/error) は無視する。
            return id
                .filter(|_| msg.get("result").is_none() && msg.get("error").is_none())
                .map(|id| error_value(&id, code::INVALID_REQUEST, "method がありません"));
        };
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let id = id?; // 通知 (`notifications/initialized` など) には返さない。
        let result = match method {
            "initialize" => {
                self.initialized = true;
                Ok(json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION },
                    "instructions": "GrandStrategyEngine のシナリオ (assets ディレクトリ) を検証・実行・集計する道具です。\
                        assets にはシナリオのディレクトリ (例: assets/prototype) を渡してください。\
                        結果はすべて決定論的で、同じ引数なら同じ値になります。"
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tool_definitions() })),
            "tools/call" => Ok(call_tool(&params)),
            other => Err((code::METHOD_NOT_FOUND, format!("不明なメソッドです: {other}"))),
        };
        Some(match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((c, m)) => error_value(&id, c, &m),
        })
    }

    /// `initialize` を受けたか。
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }
}

fn error_value(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn error_reply(id: &Value, code: i64, message: &str) -> String {
    error_value(id, code, message).to_string()
}

/// 道具の定義 (`tools/list`)。
pub fn tool_definitions() -> Value {
    let assets = json!({ "type": "string", "description": "シナリオのアセットディレクトリ (例: assets/prototype)" });
    json!([
        {
            "name": "validate_assets",
            "description": "シナリオを読み込んで検証し、data_hash・陣営・プロヴィンス数・決定とイベントの数を返す。読み込めなければ誤りを返す。",
            "inputSchema": { "type": "object", "properties": { "assets": assets }, "required": ["assets"] },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "simulate",
            "description": "シナリオを指定した tick 数だけ進め、state_hash・決着・陣営ごとの陸地の数・式の値を返す。gsg-cli run と同じ決定論。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "assets": assets,
                    "seed": { "type": "integer", "minimum": 0, "description": "乱数のシード (省略時は scenario.json の seed)" },
                    "ticks": { "type": "integer", "minimum": 1, "maximum": MAX_SIM_TICKS },
                    "ai_all": { "type": "boolean", "description": "全陣営を AI 担当にする (既定 true)" },
                    "commands": { "type": "array", "items": { "type": "string" },
                        "description": "\"@<tick> <コンソール行>\" の列。例: \"@0 war EJP WJP\"" },
                    "eval": { "type": "array", "items": { "type": "string" },
                        "description": "終了時に評価する式 (\"[@TAG:] <式>\")" },
                    "diagnostics": { "type": "boolean",
                        "description": "スクリプトの診断 (on_actions の発火・効果の失敗) を diagnostics_jsonl と diagnostic_counts で返す (既定 false)" }
                },
                "required": ["assets", "ticks"]
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "observe",
            "description": "複数シードで全陣営を AI にして対局させ、勝者・終局理由・決着日数・イベントと決定の回数を集計する (gsg-cli observe)。バランスの基準を渡すと合否を返す。",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "assets": assets,
                    "seeds": { "type": "string", "description": "\"<a>..<b>\" (両端を含む) または \"<n>\"" },
                    "days": { "type": "integer", "minimum": 1 },
                    "years": { "type": "integer", "minimum": 1, "maximum": 1000 },
                    "jobs": { "type": "integer", "minimum": 1, "maximum": 64 },
                    "timeline": { "type": "integer", "minimum": 1, "description": "陸地の数の推移を記録する間隔 (日)" },
                    "max_win_share": { "type": "integer", "minimum": 0, "maximum": 1000 },
                    "max_undecided": { "type": "integer", "minimum": 0, "maximum": 1000 },
                    "max_errors": { "type": "integer", "minimum": 0 },
                    "include_games": { "type": "boolean", "description": "局ごとの結果も返す (既定 false)" }
                },
                "required": ["assets", "seeds"]
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "list_decisions",
            "description": "シナリオの開始時点での決定 (政策) と保留中のイベントの一覧を陣営ごとに返す。",
            "inputSchema": {
                "type": "object",
                "properties": { "assets": assets, "realm": { "type": "string", "description": "国タグ (省略時は全陣営)" } },
                "required": ["assets"]
            },
            "annotations": { "readOnlyHint": true }
        }
    ])
}

/// `tools/call`。道具の失敗は JSON-RPC のエラーではなく `isError: true` の結果で返す。
pub fn call_tool(params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let empty = json!({});
    let args = params.get("arguments").unwrap_or(&empty);
    let result = match name {
        "validate_assets" => validate_assets(args),
        "simulate" => simulate(args),
        "observe" => observe(args),
        "list_decisions" => list_decisions(args),
        other => Err(format!("不明な道具です: {other}")),
    };
    match result {
        Ok(v) => json!({
            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }],
            "structuredContent": v,
            "isError": false
        }),
        Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
    }
}

fn assets_arg(args: &Value) -> Result<PathBuf, String> {
    match args.get("assets").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => Ok(PathBuf::from(s)),
        _ => Err("assets (シナリオのディレクトリ) を指定してください".to_string()),
    }
}

fn u64_arg(args: &Value, key: &str) -> Result<Option<u64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| format!("{key} には 0 以上の整数を指定してください")),
    }
}

fn load(args: &Value) -> Result<World, String> {
    let dir = assets_arg(args)?;
    load_from_dir(&dir).map_err(|e| format!("アセット読み込み失敗 ({}): {e}", dir.display()))
}

fn top_realm_tags(world: &World) -> Vec<String> {
    world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0 && r.parent.is_none())
        .map(|r| r.tag.clone())
        .collect()
}

fn validate_assets(args: &Value) -> Result<Value, String> {
    let dir = assets_arg(args)?;
    let (world, report) = gsg_cli::validate::validate_world(&dir)
        .map_err(|e| format!("アセット読み込み失敗 ({}): {e}", dir.display()))?;
    let scripted = world.scripted();
    Ok(json!({
        "ok": report.ok,
        "errors": report.errors,
        "warnings": report.warnings,
        "stats": report.stats,
        "data_hash": format_hash(world.asset_data_hash()),
        "state_hash": format_hash(world.state_hash()),
        "realms": top_realm_tags(&world),
        "provinces": report.stats.provinces,
        "units": world.units().len(),
        "decisions": scripted.decisions.len(),
        "events": scripted.events.len(),
    }))
}

fn lands(world: &World) -> serde_json::Map<String, Value> {
    let counts = world.side_land_counts();
    world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0 && r.parent.is_none())
        .map(|r| (r.tag.clone(), json!(counts.get(usize::from(r.id.0)).copied().unwrap_or(0))))
        .collect()
}

/// `"@<tick> <行>"` か `"<行>"` (開始 tick)。
fn parse_cmd(raw: &str, start_tick: u64) -> Result<(u64, String), String> {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('@') {
        let (tick, line) = rest
            .split_once(char::is_whitespace)
            .ok_or_else(|| format!("`{raw}`: `@<tick> <コンソール行>` の形で書いてください"))?;
        let tick = tick.parse::<u64>().map_err(|_| format!("`{raw}`: tick が整数ではありません"))?;
        Ok((tick, line.trim().to_string()))
    } else {
        Ok((start_tick, raw.to_string()))
    }
}

fn simulate(args: &Value) -> Result<Value, String> {
    let mut world = load(args)?;
    let ticks = u64_arg(args, "ticks")?.ok_or("ticks を指定してください")?;
    if ticks == 0 || ticks > MAX_SIM_TICKS {
        return Err(format!("ticks には 1〜{MAX_SIM_TICKS} を指定してください"));
    }
    let seed = u64_arg(args, "seed")?.unwrap_or(world.scenario().seed);
    let ai_all = args.get("ai_all").and_then(Value::as_bool).unwrap_or(true);
    let mut recorder = ReplayRecorder::start(&mut world, seed);
    let start_tick = world.clock().tick;
    let mut schedule: Vec<(u64, String)> = Vec::new();
    if ai_all {
        let lines: Vec<String> = world
            .realms
            .iter()
            .filter(|r| r.id.0 != 0 && !world.is_ai(r.id))
            .map(|r| format!("ai {} on", r.tag))
            .collect();
        schedule.extend(lines.into_iter().map(|l| (start_tick, l)));
    }
    for raw in args.get("commands").and_then(Value::as_array).into_iter().flatten() {
        let raw = raw.as_str().ok_or("commands は文字列の配列にしてください")?;
        schedule.push(parse_cmd(raw, start_tick)?);
    }
    // 同じ tick のものは書いた順 (安定ソート)。
    schedule.sort_by_key(|(t, _)| *t);
    let end_tick = start_tick + ticks;
    let mut rejected = Vec::new();
    let mut next = 0;
    while world.clock().tick < end_tick {
        let now = world.clock().tick;
        while next < schedule.len() && schedule[next].0 <= now {
            let (tick, line) = &schedule[next];
            next += 1;
            match parse_console_line(&world, line) {
                Ok(ConsoleAction::Sim(cmd)) => {
                    if let Err(e) = recorder.apply(&mut world, cmd) {
                        rejected.push(json!({ "tick": tick, "command": line, "error": e.to_string() }));
                    }
                }
                Ok(ConsoleAction::Query(_)) => rejected.push(json!({
                    "tick": tick, "command": line, "error": "状態を変えるコマンドではありません"
                })),
                Err(e) => rejected.push(json!({ "tick": tick, "command": line, "error": e.to_string() })),
            }
        }
        world.step();
    }
    let log = recorder.finish(&world);
    let evals: Vec<Value> = args
        .get("eval")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|spec| {
            let r = match parse_console_line(&world, &format!("eval {spec}")) {
                Ok(ConsoleAction::Query(Query::Eval { realm, expr })) => world
                    .eval_expr(&expr, realm.map(Bindings::realm).unwrap_or_default())
                    .map(|v| world.format_value(v))
                    .map_err(|e| e.to_string()),
                Ok(_) => Err("式として読めません".to_string()),
                Err(e) => Err(e.to_string()),
            };
            match r {
                Ok(v) => json!({ "expr": spec, "value": v }),
                Err(e) => json!({ "expr": spec, "error": e }),
            }
        })
        .collect();
    let outcome = world.match_outcome().map(|o| {
        let mut c = *world.clock();
        c.tick = o.tick;
        let outcome_day = c.day_index();
        json!({
            "winner": o.winner.and_then(|w| world.realm(w)).map(|r| r.tag.clone()),
            "reason": o.reason.as_str(),
            "tick": o.tick,
            "day": outcome_day,
        })
    });
    let diagnostics = args.get("diagnostics").and_then(Value::as_bool).unwrap_or(false).then(|| {
        let entries = world.take_diagnostics();
        let mut jsonl = String::new();
        for d in entries.iter().take(MAX_SIM_DIAGNOSTIC_LINES) {
            jsonl.push_str(&serde_json::to_string(d).unwrap_or_default());
            jsonl.push('\n');
        }
        let truncated = (entries.len().saturating_sub(MAX_SIM_DIAGNOSTIC_LINES) as u64)
            + world.diagnostics_dropped();
        (jsonl, truncated)
    });
    let mut out = json!({
        "data_hash": format_hash(world.asset_data_hash()),
        "seed": seed,
        "start_tick": start_tick,
        "end_tick": world.clock().tick,
        "day": world.clock().day_index(),
        "state_hash": format_hash(log.end_state_hash),
        "match_outcome": outcome,
        "lands": lands(&world),
        "pending_events": world.pending_events().len(),
        "rejected": rejected,
        "evals": evals,
    });
    if let Some((jsonl, truncated)) = diagnostics {
        out["diagnostics_jsonl"] = Value::String(jsonl);
        out["diagnostic_counts"] = json!(world.diagnostic_counts());
        out["diagnostics_truncated"] = json!(truncated);
    }
    Ok(out)
}

fn observe(args: &Value) -> Result<Value, String> {
    use gsg_cli::observe::{observe as run_observe, BalanceChecks, ObserveConfig};
    let dir = assets_arg(args)?;
    let seeds = args.get("seeds").and_then(Value::as_str).ok_or("seeds (\"<a>..<b>\") を指定してください")?;
    let (from, to) = parse_seeds(seeds)?;
    if to - from + 1 > MAX_OBSERVE_SEEDS {
        return Err(format!("seeds は 1 回に {MAX_OBSERVE_SEEDS} 個までです"));
    }
    let days = u64_arg(args, "days")?;
    let years = u64_arg(args, "years")?;
    let max_days = match (days, years) {
        (Some(_), Some(_)) => return Err("days と years は同時に指定できません".to_string()),
        (Some(d), None) => Some(d),
        (None, Some(y)) if (1..=1000).contains(&y) => Some(y * 365),
        (None, Some(_)) => return Err("years には 1〜1000 を指定してください".to_string()),
        (None, None) => None,
    };
    let permille = |key: &str| -> Result<Option<u64>, String> {
        match u64_arg(args, key)? {
            Some(v) if v > 1000 => Err(format!("{key} には 0〜1000 (千分率) を指定してください")),
            v => Ok(v),
        }
    };
    let config = ObserveConfig {
        seed_from: from,
        seed_to: to,
        max_days,
        timing: false,
        jobs: usize::try_from(u64_arg(args, "jobs")?.unwrap_or(1).clamp(1, 64)).unwrap_or(1),
        timeline_every: u64_arg(args, "timeline")?,
        checks: BalanceChecks {
            max_win_share_permille: permille("max_win_share")?,
            max_undecided_permille: permille("max_undecided")?,
            max_errors: u64_arg(args, "max_errors")?,
        },
        diagnostics: false,
    };
    let report = run_observe(&dir, &config)?;
    let passed = report.checks_passed();
    let mut v = serde_json::to_value(&report).map_err(|e| e.to_string())?;
    if !args.get("include_games").and_then(Value::as_bool).unwrap_or(false) {
        if let Some(obj) = v.as_object_mut() {
            obj.remove("games");
        }
    }
    if let Some(obj) = v.as_object_mut() {
        obj.insert("checks_passed".to_string(), json!(passed));
    }
    Ok(v)
}

fn parse_seeds(raw: &str) -> Result<(u64, u64), String> {
    let num = |s: &str| s.trim().parse::<u64>().map_err(|_| format!("seeds `{raw}` を読めません"));
    let (a, b) = match raw.split_once("..") {
        Some((a, b)) => (num(a)?, num(b.trim_start_matches('='))?),
        None => {
            let n = num(raw)?;
            (n, n)
        }
    };
    if a > b {
        return Err(format!("seeds `{raw}` の範囲が逆です"));
    }
    Ok((a, b))
}

fn list_decisions(args: &Value) -> Result<Value, String> {
    let world = load(args)?;
    let realm = match args.get("realm").and_then(Value::as_str) {
        None => None,
        Some(tag) => Some(
            world
                .realms
                .iter()
                .find(|r| r.tag.eq_ignore_ascii_case(tag))
                .map(|r| r.id)
                .ok_or_else(|| format!("国タグ {tag} が見つかりません"))?,
        ),
    };
    let s = world.scripted();
    Ok(json!({
        "decisions": s.decisions.iter().map(|d| json!({ "id": d.id, "name": d.name })).collect::<Vec<_>>(),
        "events": s.events.iter().map(|e| json!({ "id": e.id, "title": e.title })).collect::<Vec<_>>(),
        "lines": world.scripted_lines(realm),
    }))
}
