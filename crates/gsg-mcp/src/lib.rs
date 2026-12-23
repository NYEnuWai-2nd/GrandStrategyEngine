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
//! - `list_decisions`: 決定 (政策)・イベントの定義と陣営ごとの可否一覧 (コンソールの `decisions` 相当)。
//! - `list_projects`: M7d-1 のプロジェクトの定義と、陣営ごとの枠・始められる対象の一覧 (コンソールの `projects` 相当)。
//! - `list_buildings`: M7d-2 の施設の定義と、開始時点での場所ごとの枠・レベル、陣営ごとの合計 (コンソールの `buildings` 相当)。
//!
//! # 安全
//! どの道具もアセットを読むだけで、ファイルを書かない。重い呼び出しを避けるため、`simulate` の
//! tick 数と `observe` のシード数に上限を置く。

use std::collections::BTreeMap;
use std::path::PathBuf;

use gsg_core::{
    format_hash, load_from_dir, parse_console_line, script::Bindings, ConsoleAction, ParseError,
    Query, ReplayRecorder, World,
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
    pub const INVALID_PARAMS: i64 = -32602;
    pub const SERVER_NOT_INITIALIZED: i64 = -32002;
}

/// 道具呼び出しの失敗区分。
enum ToolError {
    /// 未知の道具名や引数の欠落・型・範囲・形式誤り (JSON-RPC `-32602`)。
    InvalidParams(String),
    /// アセット読込失敗・未知の国タグなど実行時の失敗 (`isError: true`)。
    Execution(String),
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
        if !self.initialized && method != "initialize" && method != "ping" {
            return Some(error_value(
                &id,
                code::SERVER_NOT_INITIALIZED,
                "initialize の前にこのメソッドは呼べません",
            ));
        }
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
            "tools/call" => match call_tool_checked(&params) {
                Ok(v) => Ok(v),
                Err(ToolError::InvalidParams(e)) => Err((code::INVALID_PARAMS, e)),
                Err(ToolError::Execution(e)) => {
                    Ok(json!({ "content": [{ "type": "text", "text": e }], "isError": true }))
                }
            },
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
    let day_stats_schema = json!({
        "type": ["object", "null"],
        "properties": {
            "min": { "type": "integer" },
            "p25": { "type": "integer" },
            "median": { "type": "integer" },
            "p75": { "type": "integer" },
            "max": { "type": "integer" },
            "mean_x10": { "type": "integer" }
        },
        "required": ["min", "p25", "median", "p75", "max", "mean_x10"]
    });
    let diplomacy_schema = json!({
        "type": "object",
        "properties": {
            "games_with_alliance": { "type": "integer" },
            "games_with_coalition": { "type": "integer" },
            "alliances_formed": { "type": "integer" },
            "alliances_formed_mean_x10": { "type": "integer" },
            "alliances_broken": { "type": "integer" },
            "alliance_calls_to_arms": { "type": "integer" },
            "coalitions_joined": { "type": "integer" },
            "coalitions_joined_mean_x10": { "type": "integer" },
            "coalitions_dissolved": { "type": "integer" },
            "coalition_wars_triggered": { "type": "integer" }
        },
        "required": [
            "games_with_alliance",
            "games_with_coalition",
            "alliances_formed",
            "alliances_formed_mean_x10",
            "alliances_broken",
            "alliance_calls_to_arms",
            "coalitions_joined",
            "coalitions_joined_mean_x10",
            "coalitions_dissolved",
            "coalition_wars_triggered"
        ]
    });
    json!([
        {
            "name": "validate_assets",
            "description": "シナリオを読み込んで検証し、data_hash・陣営・プロヴィンス数・決定とイベントの数を返す。読み込めなければ誤りを返す。",
            "inputSchema": { "type": "object", "properties": { "assets": assets }, "required": ["assets"] },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "ok": { "type": "boolean" },
                    "errors": { "type": "array", "items": { "type": "string" } },
                    "warnings": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "kind": { "type": "string" },
                                "province": { "type": "integer" },
                                "message": { "type": "string" }
                            },
                            "required": ["kind", "message"]
                        }
                    },
                    "stats": {
                        "type": "object",
                        "properties": {
                            "provinces": { "type": "integer" },
                            "land": { "type": "integer" },
                            "sea": { "type": "integer" },
                            "lake": { "type": "integer" },
                            "impassable": { "type": "integer" },
                            "states": { "type": "integer" },
                            "realms": { "type": "integer" },
                            "land_components": { "type": "integer" }
                        },
                        "required": ["provinces", "land", "sea", "lake", "impassable", "states", "realms", "land_components"]
                    },
                    "data_hash": { "type": "string" },
                    "state_hash": { "type": "string" },
                    "realms": { "type": "array", "items": { "type": "string" } },
                    "provinces": { "type": "integer" },
                    "units": { "type": "integer" },
                    "decisions": { "type": "integer" },
                    "events": { "type": "integer" }
                },
                "required": ["ok", "errors", "warnings", "stats", "data_hash", "state_hash", "realms", "provinces", "units", "decisions", "events"]
            },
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
                        "description": "\"@<tick> <コンソール行>\" の列。例: \"@0 war EJP WJP\" (start_tick より前の tick は開始時に即時実行)" },
                    "eval": { "type": "array", "items": { "type": "string" },
                        "description": "終了時に評価する式 (\"[@TAG:] <式>\")" },
                    "diagnostics": { "type": "boolean",
                        "description": "スクリプトの診断 (on_actions の発火・効果の失敗) を diagnostics_jsonl と diagnostic_counts で返す (既定 false)" }
                },
                "required": ["assets", "ticks"]
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "data_hash": { "type": "string" },
                    "seed": { "type": "integer" },
                    "start_tick": { "type": "integer" },
                    "end_tick": { "type": "integer" },
                    "day": { "type": "integer" },
                    "state_hash": { "type": "string" },
                    "match_outcome": {
                        "type": ["object", "null"],
                        "properties": {
                            "winner": { "type": ["string", "null"] },
                            "reason": { "type": "string" },
                            "tick": { "type": "integer" },
                            "day": { "type": "integer" }
                        },
                        "required": ["winner", "reason", "tick", "day"]
                    },
                    "lands": { "type": "object", "additionalProperties": { "type": "integer" } },
                    "pending_events": { "type": "integer" },
                    "rejected": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "tick": { "type": "integer" },
                                "command": { "type": "string" },
                                "error": { "type": "string" }
                            },
                            "required": ["tick", "command", "error"]
                        }
                    },
                    "evals": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "expr": { "type": "string" },
                                "value": { "type": "string" },
                                "error": { "type": "string" }
                            },
                            "required": ["expr"]
                        }
                    },
                    "diagnostics_jsonl": { "type": "string" },
                    "diagnostic_counts": { "type": "object", "additionalProperties": { "type": "integer" } },
                    "diagnostics_truncated": { "type": "integer" }
                },
                "required": ["data_hash", "seed", "start_tick", "end_tick", "day", "state_hash", "match_outcome", "lands", "pending_events", "rejected", "evals"]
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
            "outputSchema": {
                "type": "object",
                "properties": {
                    "data_hash": { "type": "string" },
                    "seeds": { "type": "array", "items": { "type": "integer" }, "minItems": 2, "maxItems": 2 },
                    "max_days": { "type": "integer" },
                    "summary": {
                        "type": "object",
                        "properties": {
                            "games": { "type": "integer" },
                            "decided": { "type": "integer" },
                            "winners": { "type": "object", "additionalProperties": { "type": "integer" } },
                            "reasons": { "type": "object", "additionalProperties": { "type": "integer" } },
                            "end_day": day_stats_schema,
                            "realms": { "type": "object", "additionalProperties": { "type": "object" } },
                            "ai_command_failed": { "type": "integer" },
                            "script_errors": { "type": "integer" },
                            "events_fired": { "type": "object", "additionalProperties": { "type": "integer" } },
                            "decisions_taken": { "type": "object", "additionalProperties": { "type": "integer" } },
                            "wars": { "type": "object" },
                            "diplomacy": diplomacy_schema
                        },
                        "required": ["games", "decided", "winners", "reasons", "end_day", "realms", "ai_command_failed", "wars"]
                    },
                    "games": { "type": "array", "items": { "type": "object" } },
                    "checks": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string" },
                                "limit": { "type": "integer" },
                                "value": { "type": "integer" },
                                "passed": { "type": "boolean" },
                                "detail": { "type": "string" }
                            },
                            "required": ["name", "limit", "value", "passed"]
                        }
                    },
                    "timing": { "type": ["object", "null"] },
                    "checks_passed": { "type": "boolean" }
                },
                "required": ["data_hash", "seeds", "max_days", "summary", "checks_passed"]
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "list_decisions",
            "description": "シナリオの決定 (政策)・イベントの定義と、開始時点での陣営ごとの可否一覧を返す。",
            "inputSchema": {
                "type": "object",
                "properties": { "assets": assets, "realm": { "type": "string", "description": "国タグ (省略時は全陣営)" } },
                "required": ["assets"]
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "decisions": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "name": { "type": "string" },
                                "desc": { "type": "string" },
                                "cooldown_days": { "type": "integer" },
                                "once": { "type": "boolean" },
                                "cost": { "type": ["string", "object", "null"] },
                                "available": { "type": ["string", "null"] },
                                "visible": { "type": ["string", "null"] },
                                "effects_count": { "type": "integer" }
                            },
                            "required": ["id", "name", "desc", "cooldown_days", "once", "cost", "available", "visible", "effects_count"]
                        }
                    },
                    "events": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "title": { "type": "string" },
                                "desc": { "type": "string" },
                                "has_trigger": { "type": "boolean" },
                                "once": { "type": "boolean" },
                                "cooldown_days": { "type": "integer" },
                                "timeout_days": { "type": "integer" },
                                "options_count": { "type": "integer" }
                            },
                            "required": ["id", "title", "desc", "has_trigger", "once", "cooldown_days", "timeout_days", "options_count"]
                        }
                    },
                    "availability": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "realm": { "type": "string" },
                                "decision": { "type": "string" },
                                "visible": { "type": "boolean" },
                                "available": { "type": "boolean" },
                                "reason": { "type": ["string", "null"] }
                            },
                            "required": ["realm", "decision", "visible", "available", "reason"]
                        }
                    },
                    "lines": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["decisions", "events", "availability", "lines"]
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "list_projects",
            "description": "シナリオのプロジェクト (日数をかけて進み、終わった日に効果が出るもの) の定義と、開始時点での陣営ごとの枠・始められる対象の一覧を返す。",
            "inputSchema": {
                "type": "object",
                "properties": { "assets": assets, "realm": { "type": "string", "description": "国タグ (省略時は全陣営)" } },
                "required": ["assets"]
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "groups": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "name": { "type": "string" },
                                "slots": { "type": ["string", "number"] }
                            },
                            "required": ["id", "name", "slots"]
                        }
                    },
                    "projects": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "name": { "type": "string" },
                                "desc": { "type": "string" },
                                "group": { "type": "string" },
                                "target_type": { "type": "string", "enum": ["none", "state", "province", "realm"] },
                                "work": { "type": ["string", "number"] },
                                "speed": { "type": ["string", "number", "null"] },
                                "cost": { "type": ["string", "number", "object", "null"] },
                                "refund_permille": { "type": "integer" },
                                "once": { "type": "boolean" },
                                "visible": { "type": ["string", "null"] },
                                "available": { "type": ["string", "null"] },
                                "builds": { "type": ["string", "null"] },
                                "removes": { "type": ["string", "null"] },
                                "on_complete_count": { "type": "integer" },
                                "on_cancel_count": { "type": "integer" }
                            },
                            "required": ["id", "name", "desc", "group", "target_type", "work", "speed", "cost", "refund_permille", "once", "visible", "available", "on_complete_count", "on_cancel_count"]
                        }
                    },
                    "slots": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "realm": { "type": "string" },
                                "group": { "type": "string" },
                                "slots": { "type": ["integer", "null"] },
                                "reason": { "type": ["string", "null"] }
                            },
                            "required": ["realm", "group", "slots", "reason"]
                        }
                    },
                    "availability": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "realm": { "type": "string" },
                                "project": { "type": "string" },
                                "available": { "type": "boolean" },
                                "targets": { "type": "array", "items": { "type": ["integer", "string"] } },
                                "reason": { "type": ["string", "null"] }
                            },
                            "required": ["realm", "project", "available", "targets", "reason"]
                        }
                    },
                    "lines": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["groups", "projects", "slots", "availability", "lines"]
            },
            "annotations": { "readOnlyHint": true }
        },
        {
            "name": "list_buildings",
            "description": "シナリオの施設 (建った後に県かステートに残り、レベルに応じて効果が出るもの) の定義と、開始時点での場所ごとの枠・レベル、陣営ごとの合計を返す。",
            "inputSchema": {
                "type": "object",
                "properties": { "assets": assets },
                "required": ["assets"]
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "slot_groups": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "name": { "type": "string" },
                                "scope": { "type": "string", "enum": ["state", "province"] },
                                "slots": { "type": ["string", "number"] }
                            },
                            "required": ["id", "name", "scope", "slots"]
                        }
                    },
                    "buildings": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "name": { "type": "string" },
                                "desc": { "type": "string" },
                                "icon": { "type": ["string", "null"] },
                                "scope": { "type": "string", "enum": ["state", "province"] },
                                "slot_group": { "type": ["string", "null"] },
                                "max_level": { "type": ["integer", "null"] },
                                "effects": { "type": "array", "items": { "type": "object" } }
                            },
                            "required": ["id", "name", "desc", "icon", "scope", "slot_group", "max_level", "effects"]
                        }
                    },
                    "places": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "scope": { "type": "string", "enum": ["state", "province"] },
                                "id": { "type": "integer" },
                                "slots": {
                                    "type": "array",
                                    "items": {
                                        "type": "object",
                                        "properties": {
                                            "group": { "type": "string" },
                                            "slots": { "type": ["integer", "null"] },
                                            "used": { "type": ["integer", "null"] },
                                            "reason": { "type": ["string", "null"] }
                                        },
                                        "required": ["group", "slots", "used", "reason"]
                                    }
                                },
                                "levels": { "type": "object", "additionalProperties": { "type": "integer" } }
                            },
                            "required": ["scope", "id", "slots", "levels"]
                        }
                    },
                    "totals": {
                        "type": "object",
                        "additionalProperties": { "type": "object", "additionalProperties": { "type": "integer" } }
                    },
                    "lines": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["slot_groups", "buildings", "places", "totals", "lines"]
            },
            "annotations": { "readOnlyHint": true }
        }
    ])
}

/// `tools/call`（互換用）。[`Server::handle`] は `call_tool_checked` を使い引数誤りを JSON-RPC `-32602` で返すが、
/// 本関数を直接呼ぶ互換経路では `InvalidParams` を含むすべての失敗を `isError: true` の結果にまとめる。
pub fn call_tool(params: &Value) -> Value {
    match call_tool_checked(params) {
        Ok(v) => v,
        Err(ToolError::InvalidParams(e) | ToolError::Execution(e)) => {
            json!({ "content": [{ "type": "text", "text": e }], "isError": true })
        }
    }
}

fn call_tool_checked(params: &Value) -> Result<Value, ToolError> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidParams("params.name には文字列を指定してください".to_string()))?;
    let empty = json!({});
    let args = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(v) if v.is_object() => v,
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "params.arguments にはオブジェクトを指定してください".to_string(),
            ))
        }
    };
    let v = match name {
        "validate_assets" => validate_assets(args)?,
        "simulate" => simulate(args)?,
        "observe" => observe(args)?,
        "list_decisions" => list_decisions(args)?,
        "list_projects" => list_projects(args)?,
        "list_buildings" => list_buildings(args)?,
        other => return Err(ToolError::InvalidParams(format!("不明な道具です: {other}"))),
    };
    Ok(json!({
        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }],
        "structuredContent": v,
        "isError": false
    }))
}

fn assets_arg(args: &Value) -> Result<PathBuf, ToolError> {
    match args.get("assets") {
        Some(Value::String(s)) if !s.is_empty() => Ok(PathBuf::from(s)),
        _ => Err(ToolError::InvalidParams(
            "assets (シナリオのディレクトリ) を指定してください".to_string(),
        )),
    }
}

fn u64_arg(args: &Value, key: &str) -> Result<Option<u64>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| ToolError::InvalidParams(format!("{key} には 0 以上の整数を指定してください"))),
    }
}

fn bool_arg(args: &Value, key: &str) -> Result<Option<bool>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| ToolError::InvalidParams(format!("{key} には真偽値を指定してください"))),
    }
}

fn opt_str_arg<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(ToolError::InvalidParams(format!("{key} には文字列を指定してください"))),
    }
}

fn req_str_arg<'a>(args: &'a Value, key: &str, message: &str) -> Result<&'a str, ToolError> {
    match args.get(key) {
        Some(Value::String(s)) => Ok(s.as_str()),
        _ => Err(ToolError::InvalidParams(message.to_string())),
    }
}

fn string_array_arg(args: &Value, key: &str) -> Result<Vec<String>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| ToolError::InvalidParams(format!("{key} は文字列の配列にしてください")))
            })
            .collect(),
        Some(_) => Err(ToolError::InvalidParams(format!("{key} は文字列の配列にしてください"))),
    }
}

fn load_dir(dir: &std::path::Path) -> Result<World, ToolError> {
    load_from_dir(dir)
        .map_err(|e| ToolError::Execution(format!("アセット読み込み失敗 ({}): {e}", dir.display())))
}

fn top_realm_tags(world: &World) -> Vec<String> {
    world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0 && r.parent.is_none())
        .map(|r| r.tag.clone())
        .collect()
}

fn validate_assets(args: &Value) -> Result<Value, ToolError> {
    let dir = assets_arg(args)?;
    let (world, report) = gsg_cli::validate::validate_world(&dir)
        .map_err(|e| ToolError::Execution(format!("アセット読み込み失敗 ({}): {e}", dir.display())))?;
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

enum CmdTick {
    Start,
    At(u64),
}

/// `"@<tick> <行>"` か `"<行>"` (開始 tick)。
fn parse_cmd(raw: &str) -> Result<(CmdTick, String), ToolError> {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('@') {
        let (tick, line) = rest
            .split_once(char::is_whitespace)
            .ok_or_else(|| ToolError::InvalidParams(format!("`{raw}`: `@<tick> <コンソール行>` の形で書いてください")))?;
        let tick = tick
            .parse::<u64>()
            .map_err(|_| ToolError::InvalidParams(format!("`{raw}`: tick が整数ではありません")))?;
        Ok((CmdTick::At(tick), line.trim().to_string()))
    } else {
        Ok((CmdTick::Start, raw.to_string()))
    }
}

fn simulate(args: &Value) -> Result<Value, ToolError> {
    let dir = assets_arg(args)?;
    let ticks = u64_arg(args, "ticks")?
        .ok_or_else(|| ToolError::InvalidParams("ticks を指定してください".to_string()))?;
    if ticks == 0 || ticks > MAX_SIM_TICKS {
        return Err(ToolError::InvalidParams(format!(
            "ticks には 1〜{MAX_SIM_TICKS} を指定してください"
        )));
    }
    let seed_opt = u64_arg(args, "seed")?;
    let ai_all = bool_arg(args, "ai_all")?.unwrap_or(true);
    let parsed_cmds: Vec<(CmdTick, String)> = string_array_arg(args, "commands")?
        .iter()
        .map(|raw| parse_cmd(raw))
        .collect::<Result<_, _>>()?;
    let eval_specs = string_array_arg(args, "eval")?;
    let want_diagnostics = bool_arg(args, "diagnostics")?.unwrap_or(false);

    let mut world = load_dir(&dir)?;
    let seed = seed_opt.unwrap_or(world.scenario().seed);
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
    for (tick, line) in parsed_cmds {
        let tick = match tick {
            CmdTick::Start => start_tick,
            CmdTick::At(t) => t,
        };
        schedule.push((tick, line));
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
                Err(e) => {
                    rejected.push(json!({ "tick": tick, "command": line, "error": format_parse_error(&world, e) }));
                }
            }
        }
        world.step();
    }
    for (tick, line) in &schedule[next..] {
        rejected.push(json!({
            "tick": tick,
            "command": line,
            "error": "終了 tick 以降のため実行されませんでした"
        }));
    }
    let log = recorder.finish(&world);
    let evals: Vec<Value> = eval_specs
        .iter()
        .map(|spec| {
            let r = match parse_console_line(&world, &format!("eval {spec}")) {
                Ok(ConsoleAction::Query(Query::Eval { realm, expr })) => world
                    .eval_expr(&expr, realm.map(Bindings::realm).unwrap_or_default())
                    .map(|v| world.format_value(v))
                    .map_err(|e| e.to_string()),
                Ok(_) => Err("式として読めません".to_string()),
                Err(e) => Err(format_parse_error(&world, e)),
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
    let diagnostics = want_diagnostics.then(|| {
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

fn observe(args: &Value) -> Result<Value, ToolError> {
    use gsg_cli::observe::{observe as run_observe, BalanceChecks, ObserveConfig};
    let dir = assets_arg(args)?;
    let seeds = req_str_arg(args, "seeds", "seeds (\"<a>..<b>\") を指定してください")?;
    let (from, to) = parse_seeds(seeds)?;
    if to - from >= MAX_OBSERVE_SEEDS {
        return Err(ToolError::InvalidParams(format!(
            "seeds は 1 回に {MAX_OBSERVE_SEEDS} 個までです"
        )));
    }
    let days = u64_arg(args, "days")?;
    if days == Some(0) {
        return Err(ToolError::InvalidParams("days には 1 以上を指定してください".to_string()));
    }
    let years = u64_arg(args, "years")?;
    let max_days = match (days, years) {
        (Some(_), Some(_)) => {
            return Err(ToolError::InvalidParams("days と years は同時に指定できません".to_string()))
        }
        (Some(d), None) => Some(d),
        (None, Some(y)) if (1..=1000).contains(&y) => Some(y * 365),
        (None, Some(_)) => {
            return Err(ToolError::InvalidParams("years には 1〜1000 を指定してください".to_string()))
        }
        (None, None) => None,
    };
    let jobs_u64 = u64_arg(args, "jobs")?.unwrap_or(1);
    if !(1..=64).contains(&jobs_u64) {
        return Err(ToolError::InvalidParams("jobs には 1〜64 を指定してください".to_string()));
    }
    let timeline = u64_arg(args, "timeline")?;
    if timeline == Some(0) {
        return Err(ToolError::InvalidParams("timeline には 1 以上を指定してください".to_string()));
    }
    let permille = |key: &str| -> Result<Option<u64>, ToolError> {
        match u64_arg(args, key)? {
            Some(v) if v > 1000 => Err(ToolError::InvalidParams(format!(
                "{key} には 0〜1000 (千分率) を指定してください"
            ))),
            v => Ok(v),
        }
    };
    let include_games = bool_arg(args, "include_games")?.unwrap_or(false);
    let config = ObserveConfig {
        seed_from: from,
        seed_to: to,
        max_days,
        timing: false,
        jobs: usize::try_from(jobs_u64).unwrap_or(1),
        timeline_every: timeline,
        checks: BalanceChecks {
            max_win_share_permille: permille("max_win_share")?,
            max_undecided_permille: permille("max_undecided")?,
            max_errors: u64_arg(args, "max_errors")?,
        },
        diagnostics: false,
    };
    let report = run_observe(&dir, &config).map_err(ToolError::Execution)?;
    let passed = report.checks_passed();
    let mut v = serde_json::to_value(&report).map_err(|e| ToolError::Execution(e.to_string()))?;
    if !include_games {
        if let Some(obj) = v.as_object_mut() {
            obj.remove("games");
        }
    }
    if let Some(obj) = v.as_object_mut() {
        obj.insert("checks_passed".to_string(), json!(passed));
    }
    Ok(v)
}

fn format_parse_error(world: &World, e: ParseError) -> String {
    match e {
        ParseError::UnknownRealmTag(_) => {
            format!("{e} (有効: {})", top_realm_tags(world).join(", "))
        }
        _ => e.to_string(),
    }
}

fn parse_seeds(raw: &str) -> Result<(u64, u64), ToolError> {
    let num = |s: &str| {
        s.trim()
            .parse::<u64>()
            .map_err(|_| ToolError::InvalidParams(format!("seeds `{raw}` を読めません")))
    };
    let (a, b) = match raw.split_once("..") {
        Some((a, b)) => (num(a)?, num(b.trim_start_matches('='))?),
        None => {
            let n = num(raw)?;
            (n, n)
        }
    };
    if a > b {
        return Err(ToolError::InvalidParams(format!("seeds `{raw}` の範囲が逆です")));
    }
    Ok((a, b))
}

/// 一覧の対象の陣営 (`tag` 省略時は、最上位の全陣営)。
fn realm_filter<'a>(
    world: &'a World,
    tag: Option<&str>,
) -> Result<(Option<gsg_core::RealmId>, Vec<&'a gsg_core::Realm>), ToolError> {
    let Some(tag) = tag else {
        let all = world.realms.iter().filter(|r| r.id.0 != 0 && r.parent.is_none()).collect();
        return Ok((None, all));
    };
    let realm = world.realms.iter().find(|r| r.tag.eq_ignore_ascii_case(tag)).ok_or_else(|| {
        ToolError::Execution(format!(
            "国タグ {tag} が見つかりません (有効: {})",
            top_realm_tags(world).join(", ")
        ))
    })?;
    Ok((Some(realm.id), vec![realm]))
}

/// 任意のデータファイルを読む (無ければ `None`。先頭の BOM は飛ばす)。
fn read_optional_json<T>(
    path: &std::path::Path,
    parse: fn(&str) -> serde_json::Result<T>,
) -> Result<Option<T>, ToolError> {
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| ToolError::Execution(format!("{} を読めません: {e}", path.display())))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    parse(text)
        .map(Some)
        .map_err(|e| ToolError::Execution(format!("{} を読めません: {e}", path.display())))
}

fn list_projects(args: &Value) -> Result<Value, ToolError> {
    use gsg_core::projects::{ProjectTarget, ProjectsFile, PROJECTS_FILE};

    let dir = assets_arg(args)?;
    let realm_tag = opt_str_arg(args, "realm")?;
    let world = load_dir(&dir)?;
    let (realm, target_realms) = realm_filter(&world, realm_tag)?;
    let file: ProjectsFile = read_optional_json(&dir.join(PROJECTS_FILE), |t| serde_json::from_str(t))?.unwrap_or_default();
    let data = world.projects();
    let groups: Vec<Value> = file
        .groups
        .iter()
        .zip(data.groups())
        .map(|(def, g)| json!({ "id": g.id, "name": g.name, "slots": def.slots }))
        .collect();
    let projects: Vec<Value> = file
        .projects
        .iter()
        .zip(data.definition_order())
        .map(|(def, &k)| {
            let p = &data.projects()[k];
            json!({
                "id": p.id,
                "name": p.name,
                "desc": p.desc,
                "group": def.group,
                "target_type": p.target_type,
                "work": p.work,
                "speed": def.speed,
                "cost": def.cost,
                "refund_permille": p.refund_permille,
                "once": p.once,
                "visible": def.visible,
                "available": def.available,
                "builds": def.builds,
                "removes": def.removes,
                "on_complete_count": def.on_complete.len(),
                "on_cancel_count": def.on_cancel.len(),
            })
        })
        .collect();
    let mut slots = Vec::new();
    let mut availability = Vec::new();
    for r in target_realms {
        for (g, group) in data.groups().iter().enumerate() {
            let n = world.project_slots(r.id, g);
            slots.push(json!({
                "realm": r.tag,
                "group": group.id,
                "slots": n.as_ref().ok(),
                "reason": n.as_ref().err(),
            }));
        }
        for &k in data.definition_order() {
            let mut targets = Vec::new();
            let mut available = false;
            let mut reason = None;
            for t in world.project_targets(r.id, k) {
                match world.project_check(r.id, k, t) {
                    Ok(()) => {
                        available = true;
                        match t {
                            ProjectTarget::None => {}
                            ProjectTarget::State(s) => targets.push(json!(s.0)),
                            ProjectTarget::Province(p) => targets.push(json!(p.0)),
                            ProjectTarget::Realm(x) => targets.push(json!(world.realm(x).map(|x| x.tag.as_str()))),
                        }
                    }
                    Err(e) => {
                        reason.get_or_insert(e);
                    }
                }
            }
            let reason = (!available)
                .then(|| reason.unwrap_or_else(|| "対象にできるものがありません".to_string()));
            availability.push(json!({
                "realm": r.tag,
                "project": data.projects()[k].id,
                "available": available,
                "targets": targets,
                "reason": reason,
            }));
        }
    }
    Ok(json!({
        "groups": groups,
        "projects": projects,
        "slots": slots,
        "availability": availability,
        "lines": world.project_lines(realm),
    }))
}

fn list_buildings(args: &Value) -> Result<Value, ToolError> {
    use gsg_core::buildings::BuildingsFile;
    use gsg_core::script::ScopeKind;
    use gsg_core::{ModifierPlace, BUILDINGS_FILE};

    let dir = assets_arg(args)?;
    let world = load_dir(&dir)?;
    let file: BuildingsFile =
        read_optional_json(&dir.join(BUILDINGS_FILE), |t| serde_json::from_str(t))?.unwrap_or_default();
    let data = world.buildings();
    let slot_groups: Vec<Value> = file
        .slot_groups
        .iter()
        .zip(data.groups())
        .map(|(def, g)| json!({ "id": g.id, "name": g.name, "scope": g.scope, "slots": def.slots }))
        .collect();
    let buildings: Vec<Value> = file
        .buildings
        .iter()
        .zip(data.definition_order())
        .map(|(def, &b)| {
            let b = &data.buildings()[b];
            json!({
                "id": b.id,
                "name": b.name,
                "desc": b.desc,
                "icon": b.icon,
                "scope": b.scope,
                "slot_group": def.slot_group,
                "max_level": b.max_level,
                "effects": def.effects,
            })
        })
        .collect();
    let places: Vec<Value> = world
        .building_places()
        .into_iter()
        .map(|place| {
            let (scope, id) = match place {
                ModifierPlace::State(s) => (ScopeKind::State, s.0),
                ModifierPlace::Province(p) => (ScopeKind::Province, p.0),
            };
            let groups = data.groups().iter().enumerate().filter(|(_, g)| g.scope == scope);
            let slots: Vec<Value> = groups
                .map(|(i, g)| {
                    let usage = world.building_slot_usage(place, i);
                    json!({
                        "group": g.id,
                        "slots": usage.as_ref().ok().map(|u| u.slots),
                        "used": usage.as_ref().ok().map(|u| u.used()),
                        "reason": usage.as_ref().err(),
                    })
                })
                .collect();
            let levels: BTreeMap<&str, u32> = world
                .place_buildings(place)
                .into_iter()
                .map(|b| (data.buildings()[b.building].id.as_str(), b.level))
                .collect();
            json!({ "scope": scope, "id": id, "slots": slots, "levels": levels })
        })
        .collect();
    let all = world.building_totals();
    let totals: BTreeMap<&str, BTreeMap<&str, u64>> = world
        .realms
        .iter()
        // 属国の分は宗主に数えてあるので、最上位の陣営だけを出す。
        .filter(|r| r.id.0 != 0 && r.parent.is_none() && data.is_present())
        .map(|r| {
            let ids = data.buildings().iter().map(|b| b.id.as_str());
            (r.tag.as_str(), ids.zip(all[usize::from(r.id.0)].iter().copied()).collect())
        })
        .collect();
    Ok(json!({
        "slot_groups": slot_groups,
        "buildings": buildings,
        "places": places,
        "totals": totals,
        "lines": world.building_lines(None),
    }))
}

fn list_decisions(args: &Value) -> Result<Value, ToolError> {
    let dir = assets_arg(args)?;
    let realm_tag = opt_str_arg(args, "realm")?;
    let world = load_dir(&dir)?;
    let (realm, target_realms) = realm_filter(&world, realm_tag)?;
    let events_file: Option<gsg_core::scripted::EventsFile> =
        read_optional_json(&dir.join(gsg_core::scripted::EVENTS_FILE), |t| serde_json::from_str(t))?;
    let s = world.scripted();
    let decisions: Vec<Value> = events_file
        .as_ref()
        .map(|f| {
            f.decisions
                .iter()
                .map(|d| {
                    json!({
                        "id": d.id,
                        "name": d.name,
                        "desc": d.desc,
                        "cooldown_days": d.cooldown_days,
                        "once": d.once,
                        "cost": d.cost,
                        "available": d.available,
                        "visible": d.visible,
                        "effects_count": d.effects.len(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let events: Vec<Value> = events_file
        .as_ref()
        .map(|f| {
            f.events
                .iter()
                .map(|e| {
                    json!({
                        "id": e.id,
                        "title": e.title,
                        "desc": e.desc,
                        "has_trigger": e.trigger.is_some(),
                        "once": e.once,
                        "cooldown_days": e.cooldown_days,
                        "timeout_days": e.timeout_days,
                        "options_count": e.options.len(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let mut availability = Vec::new();
    for r in target_realms {
        for (k, d) in s.decisions.iter().enumerate() {
            let check = world.decision_check(r.id, k);
            availability.push(json!({
                "realm": r.tag,
                "decision": d.id,
                "visible": world.decision_visible(r.id, k),
                "available": check.is_ok(),
                "reason": check.err(),
            }));
        }
    }
    Ok(json!({
        "decisions": decisions,
        "events": events,
        "availability": availability,
        "lines": world.scripted_lines(realm),
    }))
}
