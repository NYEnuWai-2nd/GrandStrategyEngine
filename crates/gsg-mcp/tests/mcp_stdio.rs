//! M4c-2: `gsg-mcp` を子プロセスとして起動し、標準入出力の JSON-RPC で道具を呼ぶ。

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

use serde_json::{json, Value};

fn ensure_cli_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let mcp = PathBuf::from(env!("CARGO_BIN_EXE_gsg-mcp"));
        let path = mcp.with_file_name(format!("gsg-cli{}", std::env::consts::EXE_SUFFIX));
        if !path.exists() {
            let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
            let mut cmd = Command::new(cargo);
            cmd.args(["build", "-p", "gsg-cli", "--bin", "gsg-cli"]);
            if !cfg!(debug_assertions) {
                cmd.arg("--release");
            }
            let status = cmd.status().expect("gsg-cli をビルドできる");
            assert!(status.success(), "gsg-cli のビルドに失敗しました");
        }
        assert!(path.exists(), "gsg-cli バイナリが見つかりません: {}", path.display());
        path
    })
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), n));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_recursive(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).unwrap();
        }
    }
}

fn assets(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets")
        .join(name)
        .to_str()
        .unwrap()
        .to_string()
}

/// メッセージを順に送り、id のあるものの応答を順に返す。
fn session(messages: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_gsg-mcp"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("gsg-mcp を起動できる");
    let mut stdin = child.stdin.take().unwrap();
    for m in messages {
        writeln!(stdin, "{m}").unwrap();
    }
    drop(stdin);
    let out = BufReader::new(child.stdout.take().unwrap());
    let replies: Vec<Value> = out.lines().map(|l| serde_json::from_str(&l.unwrap()).unwrap()).collect();
    assert!(child.wait().unwrap().success());
    replies
}

fn init_msg(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "0" } }
    })
}

fn call(id: u64, name: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } })
}

/// `initialize` + `notifications/initialized` を先に送り、渡したメッセージの応答だけを返す。
fn initialized_session(messages: &[Value]) -> Vec<Value> {
    let mut all = Vec::with_capacity(messages.len() + 2);
    all.push(init_msg(0));
    all.push(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    all.extend_from_slice(messages);
    let replies = session(&all);
    assert_eq!(replies.len(), messages.len() + 1, "通知には返さない");
    replies.into_iter().skip(1).collect()
}

#[test]
fn handshake_list_and_tools() {
    let proto = assets("prototype");
    let replies = session(&[
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "0" } } }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        call(3, "validate_assets", json!({ "assets": proto })),
        call(4, "simulate", json!({ "assets": proto, "seed": 3, "ticks": 2400, "eval": ["@KYU: realm.land_count"] })),
        call(5, "simulate", json!({ "assets": proto, "seed": 3, "ticks": 2400, "eval": ["@KYU: realm.land_count"] })),
        call(6, "observe", json!({ "assets": proto, "seeds": "0..3", "jobs": 2, "max_win_share": 1000 })),
        call(7, "list_decisions", json!({ "assets": proto, "realm": "EJP" })),
        call(8, "simulate", json!({ "assets": "/nonexistent", "ticks": 1 })),
        json!({ "jsonrpc": "2.0", "id": 9, "method": "no/such" }),
    ]);
    assert_eq!(replies.len(), 9, "通知には返さない");
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "gsg-mcp");
    let names: Vec<&str> = replies[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["validate_assets", "simulate", "observe", "list_decisions", "list_projects", "list_buildings"]);

    let v = &replies[2]["result"]["structuredContent"];
    assert_eq!(v["ok"], true);
    assert_eq!(v["errors"], json!([]));
    assert!(v["warnings"].is_array());
    assert_eq!(v["stats"]["provinces"], 53);
    assert_eq!(v["provinces"], v["stats"]["provinces"]);
    assert_eq!(v["decisions"], 3);
    assert_eq!(v["events"], 2);

    // simulate は決定論的で、CLI の run と同じ state_hash / data_hash になる。
    let a = &replies[3]["result"]["structuredContent"];
    let b = &replies[4]["result"]["structuredContent"];
    assert_eq!(a["state_hash"], b["state_hash"]);
    assert_eq!(a["data_hash"], v["data_hash"]);
    assert_eq!(a["end_tick"].as_u64().unwrap() - a["start_tick"].as_u64().unwrap(), 2400);
    assert!(a["evals"][0]["value"].is_string());
    assert!(a["rejected"].as_array().unwrap().is_empty());
    let cli_path = ensure_cli_bin();
    let out = Command::new(cli_path)
        .args(["run", "--assets", &proto, "--seed", "3", "--ai-all", "--ticks", "2400", "--json"])
        .output()
        .expect("gsg-cli を起動できる");
    assert!(out.status.success(), "gsg-cli 失敗: {}", String::from_utf8_lossy(&out.stderr));
    let rv: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rv["end"]["state_hash"], a["state_hash"], "CLI の run と一致する");
    assert_eq!(rv["data_hash"], a["data_hash"], "CLI の run の data_hash と一致する");
    assert_eq!(rv["data_hash"], v["data_hash"], "validate_assets の data_hash と一致する");

    let val_out = Command::new(cli_path)
        .args(["validate", "--assets", &proto, "--json"])
        .output()
        .expect("gsg-cli を起動できる");
    assert!(val_out.status.success(), "gsg-cli 失敗: {}", String::from_utf8_lossy(&val_out.stderr));
    let vv: Value = serde_json::from_slice(&val_out.stdout).unwrap();
    assert_eq!(v["provinces"], vv["stats"]["provinces"]);
    assert_eq!(v["stats"], vv["stats"]);

    let o = &replies[5]["result"]["structuredContent"];
    assert_eq!(o["summary"]["games"], 4);
    assert_eq!(o["checks_passed"], true);
    assert!(o.get("games").is_none(), "include_games なしでは局ごとの結果を省く");

    let d = &replies[6]["result"]["structuredContent"];
    assert_eq!(d["decisions"].as_array().unwrap().len(), 3);

    assert_eq!(replies[7]["result"]["isError"], true);
    assert_eq!(replies[8]["error"]["code"], -32601);
}

#[test]
fn bad_json_is_parse_error() {
    let mut s = gsg_mcp::Server::new();
    let r: Value = serde_json::from_str(&s.handle_line("{not json").unwrap()).unwrap();
    assert_eq!(r["error"]["code"], -32700);
    assert!(s.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
    assert!(!s.is_initialized());
}

#[test]
fn simulate_returns_diagnostics_only_when_asked() {
    let proto = assets("prototype");
    let replies = initialized_session(&[
        call(1, "simulate", json!({ "assets": proto, "seed": 1, "ticks": 240, "diagnostics": true })),
        call(2, "simulate", json!({ "assets": proto, "seed": 1, "ticks": 240 })),
    ]);
    let with = &replies[0]["result"]["structuredContent"];
    let without = &replies[1]["result"]["structuredContent"];
    assert_eq!(with["state_hash"], without["state_hash"], "診断の記録は状態を変えない");
    let jsonl = with["diagnostics_jsonl"].as_str().expect("diagnostics_jsonl は文字列");
    for line in jsonl.lines() {
        let d: Value = serde_json::from_str(line).unwrap();
        assert!(d["kind"].is_string() && d["source"].is_string(), "{d}");
    }
    assert!(with["diagnostic_counts"].is_object());
    assert_eq!(with["diagnostics_truncated"], 0);
    assert!(without.get("diagnostics_jsonl").is_none());
    assert!(without.get("diagnostic_counts").is_none());
}

#[test]
fn validate_assets_reports_warnings() {
    let temp = TempDir::new("gsg_mcp_validate_warn");
    copy_dir_recursive(Path::new(&assets("prototype")), &temp.0);
    let realms_path = temp.0.join("data/realms.json");
    let mut realms: Vec<Value> = serde_json::from_slice(&fs::read(&realms_path).unwrap()).unwrap();
    realms.push(json!({
        "tag": "ZZZ",
        "name": "Unused Realm",
        "color": [10, 20, 30],
        "stockpile": 0
    }));
    fs::write(&realms_path, serde_json::to_string_pretty(&realms).unwrap()).unwrap();

    let replies = initialized_session(&[call(1, "validate_assets", json!({ "assets": temp.0 }))]);
    let v = &replies[0]["result"]["structuredContent"];
    assert_eq!(v["ok"], true);
    assert_eq!(v["errors"], json!([]));
    let warnings = v["warnings"].as_array().expect("warnings は配列");
    assert!(!warnings.is_empty(), "警告が返るはず: {v}");
    assert!(
        warnings.iter().any(|w| w["kind"] == "realm_without_states"),
        "realm_without_states 警告があるはず: {warnings:?}"
    );
    assert_eq!(v["provinces"], v["stats"]["provinces"]);
}

#[test]
fn simulate_match_outcome_includes_tick_and_day() {
    let proto = assets("prototype");
    let ticks = 11100;
    let replies = initialized_session(&[call(1, "simulate", json!({ "assets": proto, "seed": 0, "ticks": ticks }))]);
    let s = &replies[0]["result"]["structuredContent"];
    let end_tick = s["end_tick"].as_u64().unwrap();
    let outcome = &s["match_outcome"];
    let outcome_tick = outcome["tick"].as_u64().expect("match_outcome.tick は整数");
    assert!(outcome_tick <= end_tick, "outcome tick {outcome_tick} <= end tick {end_tick}");
    assert!(outcome["day"].is_u64(), "match_outcome.day は整数: {outcome}");

    let out = Command::new(ensure_cli_bin())
        .args(["run", "--assets", &proto, "--seed", "0", "--ai-all", "--ticks", &ticks.to_string(), "--json"])
        .output()
        .expect("gsg-cli を起動できる");
    assert!(out.status.success(), "gsg-cli 失敗: {}", String::from_utf8_lossy(&out.stderr));
    let rv: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rv["end"]["match_outcome"]["tick"], outcome["tick"]);
    assert_eq!(rv["data_hash"], s["data_hash"]);
}

#[test]
fn simulate_rejects_commands_at_or_after_end_tick() {
    let proto = assets("prototype");
    let replies = initialized_session(&[call(
        1,
        "simulate",
        json!({
            "assets": proto,
            "seed": 0,
            "ticks": 240,
            "commands": ["@999999 war EJP WJP", "@240 war EJP WJP", "@100 war EJP WJP"]
        }),
    )]);
    let rejected = replies[0]["result"]["structuredContent"]["rejected"]
        .as_array()
        .expect("rejected は配列");
    assert_eq!(rejected.len(), 2, "rejected: {rejected:?}");
    let ticks: Vec<u64> = rejected.iter().map(|r| r["tick"].as_u64().unwrap()).collect();
    assert_eq!(ticks, vec![240, 999999]);
    for entry in rejected {
        assert_eq!(entry["error"], "終了 tick 以降のため実行されませんでした");
    }
}

#[test]
fn list_decisions_returns_structured_details_and_availability() {
    let proto = assets("prototype");
    let replies = initialized_session(&[call(1, "list_decisions", json!({ "assets": proto }))]);
    let d = &replies[0]["result"]["structuredContent"];
    let decisions = d["decisions"].as_array().expect("decisions は配列");
    let demob = decisions
        .iter()
        .find(|x| x["id"] == "demobilization")
        .expect("demobilization があるはず");
    assert_eq!(demob["cooldown_days"], 30);
    assert!(demob["desc"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(demob["available"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(demob["effects_count"].as_u64().is_some_and(|n| n > 0));
    assert!(!demob["cost"].is_null());

    let events = d["events"].as_array().expect("events は配列");
    assert_eq!(events.len(), 2);
    for ev in events {
        assert!(ev["has_trigger"].is_boolean());
        assert!(ev["options_count"].as_u64().is_some_and(|n| n > 0));
    }

    let availability = d["availability"].as_array().expect("availability は配列");
    let lines: Vec<&str> = d["lines"]
        .as_array()
        .expect("lines は配列")
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(!availability.is_empty());

    for entry in availability {
        let decision = entry["decision"].as_str().unwrap();
        let visible = entry["visible"].as_bool().unwrap();
        let available = entry["available"].as_bool().unwrap();
        let reason = entry["reason"].as_str();
        assert_eq!(available, reason.is_none(), "{entry}");
        if visible {
            let needle = format!("  決定 {decision} ");
            let expected_suffix = if available { "実行できる" } else { reason.unwrap() };
            assert!(
                lines.iter().any(|l| l.starts_with(&needle) && l.ends_with(expected_suffix)),
                "availability {entry} と一致する行が lines にありません: {lines:?}"
            );
        }
    }
}

#[test]
fn invalid_params_return_minus_32602_while_runtime_errors_set_is_error() {
    let proto = assets("prototype");
    let replies = initialized_session(&[
        call(1, "no_such_tool", json!({})),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "arguments": {} } }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "validate_assets", "arguments": [] } }),
        call(4, "simulate", json!({ "assets": proto, "ticks": "abc" })),
        call(5, "simulate", json!({ "assets": proto, "ticks": 0 })),
        call(6, "simulate", json!({ "assets": proto, "ticks": 10, "commands": ["@abc war EJP WJP"] })),
        call(7, "simulate", json!({ "assets": proto, "ticks": 10, "eval": "not_array" })),
        call(8, "observe", json!({ "assets": proto, "seeds": "5..1" })),
        call(9, "observe", json!({ "assets": proto, "seeds": "0..1", "days": 10, "years": 1 })),
        call(10, "observe", json!({ "assets": proto, "seeds": "0..1", "max_win_share": 1001 })),
        call(11, "list_decisions", json!({ "assets": proto, "realm": 123 })),
        call(12, "observe", json!({ "assets": proto, "seeds": "0..1", "days": 0 })),
        call(13, "observe", json!({ "assets": proto, "seeds": "0..1", "timeline": 0 })),
        call(14, "observe", json!({ "assets": proto, "seeds": "0..1", "jobs": 0 })),
        call(15, "observe", json!({ "assets": proto, "seeds": "0..1", "jobs": 65 })),
        call(16, "simulate", json!({ "assets": "/nonexistent", "ticks": 1 })),
    ]);
    for r in &replies[..15] {
        assert_eq!(r["error"]["code"], -32602, "expected -32602, got: {r}");
    }
    assert_eq!(replies[15]["result"]["isError"], true, "got: {}", replies[15]);
}

#[test]
fn rejects_tools_before_initialize() {
    let proto = assets("prototype");
    let replies = session(&[
        json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        call(3, "validate_assets", json!({ "assets": proto })),
        init_msg(4),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/list" }),
        call(6, "validate_assets", json!({ "assets": proto })),
    ]);
    assert_eq!(replies.len(), 6);
    assert!(replies[0]["result"].is_object(), "ping は初期化前でも通る");
    assert_eq!(replies[1]["error"]["code"], -32002);
    assert_eq!(replies[2]["error"]["code"], -32002);
    assert_eq!(replies[3]["result"]["serverInfo"]["name"], "gsg-mcp");
    assert!(replies[4]["result"]["tools"].is_array());
    assert_eq!(replies[5]["result"]["isError"], false);
}

fn assert_matches_schema(val: &Value, schema: &Value, path: &str) {
    if let Some(ty) = schema.get("type") {
        let allowed: Vec<&str> = match ty {
            Value::String(s) => vec![s.as_str()],
            Value::Array(arr) => arr.iter().map(|v| v.as_str().unwrap()).collect(),
            _ => panic!("{path}: schema.type が不正: {ty}"),
        };
        let actual = match val {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(n) if n.is_i64() || n.is_u64() => {
                if allowed.contains(&"integer") {
                    "integer"
                } else {
                    "number"
                }
            }
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        assert!(
            allowed.contains(&actual),
            "{path}: 型不一致 (allowed={allowed:?}, actual={actual}, val={val})"
        );
    }
    if let Some(obj) = val.as_object() {
        if let Some(required) = schema.get("required").and_then(Value::as_array) {
            for key in required {
                let k = key.as_str().unwrap();
                assert!(obj.contains_key(k), "{path}: required キー `{k}` が実測結果にない: {obj:?}");
            }
        }
        if let Some(props) = schema.get("properties").and_then(Value::as_object) {
            for (k, sub) in props {
                if let Some(child) = obj.get(k) {
                    assert_matches_schema(child, sub, &format!("{path}.{k}"));
                }
            }
        }
    }
    if let (Some(arr), Some(item_schema)) = (val.as_array(), schema.get("items")) {
        for (i, item) in arr.iter().enumerate() {
            assert_matches_schema(item, item_schema, &format!("{path}[{i}]"));
        }
    }
}

#[test]
fn all_tools_declare_output_schema_matching_results() {
    let proto = assets("prototype");
    let replies = initialized_session(&[
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        call(2, "validate_assets", json!({ "assets": proto })),
        call(3, "simulate", json!({ "assets": proto, "seed": 0, "ticks": 240 })),
        call(4, "observe", json!({ "assets": proto, "seeds": "0..0" })),
        call(5, "list_decisions", json!({ "assets": proto })),
        call(6, "list_projects", json!({ "assets": proto })),
        call(7, "list_buildings", json!({ "assets": proto })),
    ]);
    let tools = replies[0]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 6);
    for (tool, reply) in tools.iter().zip(replies[1..].iter()) {
        let name = tool["name"].as_str().unwrap();
        let schema = tool.get("outputSchema").unwrap_or_else(|| panic!("{name} に outputSchema がない"));
        let required = schema["required"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}.outputSchema.required が配列ではない"));
        assert!(!required.is_empty(), "{name}.outputSchema.required が空");
        let content = &reply["result"]["structuredContent"];
        assert!(content.is_object(), "{name} の structuredContent がオブジェクトではない: {reply}");
        assert_matches_schema(content, schema, name);
    }
}

#[test]
fn list_decisions_unknown_realm_lists_valid_tags() {
    let proto = assets("prototype");
    let replies = initialized_session(&[
        call(1, "list_decisions", json!({ "assets": proto, "realm": "XXX" })),
        call(
            2,
            "simulate",
            json!({
                "assets": proto,
                "seed": 0,
                "ticks": 10,
                "commands": ["@0 war XXX WJP"],
                "eval": ["@XXX: realm.land_count"]
            }),
        ),
    ]);
    assert_eq!(replies[0]["result"]["isError"], true);
    let msg = replies[0]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(msg.contains("XXX"), "{msg}");
    assert!(msg.contains("EJP"), "有効な国タグ一覧がない: {msg}");

    let rejected = replies[1]["result"]["structuredContent"]["rejected"].as_array().unwrap();
    assert_eq!(rejected.len(), 1);
    let sim_msg = rejected[0]["error"].as_str().unwrap();
    assert!(sim_msg.contains("EJP"), "有効な国タグ一覧がない: {sim_msg}");

    let evals = replies[1]["result"]["structuredContent"]["evals"].as_array().unwrap();
    assert_eq!(evals.len(), 1);
    let eval_msg = evals[0]["error"].as_str().unwrap();
    assert!(eval_msg.contains("XXX") && eval_msg.contains("EJP"), "eval に有効な国タグ一覧がない: {eval_msg}");
}

#[test]
fn list_projects_returns_definitions_slots_and_targets() {
    let temp = TempDir::new("gsg_mcp_projects");
    copy_dir_recursive(Path::new(&assets("prototype")), &temp.0);
    fs::write(
        temp.0.join("data/projects.json"),
        r#"{ "groups": [ { "id": "construction", "slots": "1 + 1" } ],
             "projects": [
               { "id": "road", "group": "construction", "target_type": "state", "work": 3, "speed": "1 + 1", "cost": 0 },
               { "id": "plan", "group": "construction", "work": 3, "available": "false" } ] }"#,
    )
    .unwrap();
    let replies = initialized_session(&[
        json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/list" }),
        call(1, "list_projects", json!({ "assets": temp.0, "realm": "EJP" })),
        call(2, "list_projects", json!({ "assets": assets("prototype") })),
        call(3, "list_projects", json!({ "assets": temp.0, "realm": "XXX" })),
        call(4, "observe", json!({ "assets": temp.0, "seeds": "1..1", "days": 10 })),
    ]);
    let tools = replies[0]["result"]["tools"].as_array().unwrap();
    let schema = &tools.iter().find(|t| t["name"] == "list_projects").unwrap()["outputSchema"];
    let observe_schema = &tools.iter().find(|t| t["name"] == "observe").unwrap()["outputSchema"];
    let replies = &replies[1..];
    let d = &replies[0]["result"]["structuredContent"];
    assert_matches_schema(d, schema, "list_projects");
    assert_matches_schema(&replies[3]["result"]["structuredContent"], observe_schema, "observe");
    assert_eq!(d["groups"][0]["name"], "project_group.construction");
    // 定義の順で返す (番号の順ではない)。
    assert_eq!(d["projects"][0]["id"], "road");
    assert_eq!(d["projects"][0]["target_type"], "state");
    assert_eq!(d["projects"][1]["available"], "false");
    assert_eq!(d["slots"], json!([{ "realm": "EJP", "group": "construction", "slots": 2, "reason": null }]));
    let availability = d["availability"].as_array().unwrap();
    assert_eq!(availability.len(), 2);
    assert_eq!(availability[0]["available"], true, "{d}");
    assert!(!availability[0]["targets"].as_array().unwrap().is_empty());
    assert_eq!(availability[1]["available"], false);
    assert!(availability[1]["reason"].is_string());
    assert!(!d["lines"].as_array().unwrap().is_empty());

    let none = &replies[1]["result"]["structuredContent"];
    assert_eq!(none["projects"], json!([]));
    assert_eq!(none["availability"], json!([]));
    assert_eq!(replies[2]["result"]["isError"], true);
    // `observe` は、定義のあるシナリオだけ完了の数を出す。
    let text = replies[3]["result"]["structuredContent"].to_string();
    assert!(text.contains("projects_completed"), "{text}");
}

/// M7d-2: 施設の定義・場所ごとの枠とレベル・陣営ごとの合計。
#[test]
fn list_buildings_returns_definitions_places_and_totals() {
    let temp = TempDir::new("gsg_mcp_buildings");
    copy_dir_recursive(Path::new(&assets("prototype")), &temp.0);
    fs::write(
        temp.0.join("data/buildings.json"),
        r#"{ "slot_groups": [ { "id": "industry", "scope": "state", "slots": "2 + 1" } ],
             "buildings": [
               { "id": "works", "scope": "state", "slot_group": "industry", "icon": "gear",
                 "effects": [ { "target": "resource_income", "add": 1 } ] },
               { "id": "fort", "scope": "province", "max_level": 3 } ],
             "initial": [ { "state": 1, "levels": { "works": 2 } } ] }"#,
    )
    .unwrap();
    let replies = initialized_session(&[
        json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/list" }),
        call(1, "list_buildings", json!({ "assets": temp.0 })),
        call(2, "list_buildings", json!({ "assets": assets("prototype") })),
        call(3, "observe", json!({ "assets": temp.0, "seeds": "1..1", "days": 2 })),
    ]);
    let tools = replies[0]["result"]["tools"].as_array().unwrap();
    let schema = &tools.iter().find(|t| t["name"] == "list_buildings").unwrap()["outputSchema"];
    let d = &replies[1]["result"]["structuredContent"];
    assert_matches_schema(d, schema, "list_buildings");
    assert_eq!(d["slot_groups"][0]["slots"], "2 + 1");
    // 定義の順で返す (番号の順ではない)。
    assert_eq!(d["buildings"][0]["id"], "works");
    assert_eq!(d["buildings"][0]["icon"], "gear");
    assert_eq!(d["buildings"][1]["max_level"], 3);
    assert_eq!(
        d["places"],
        json!([{ "scope": "state", "id": 1, "levels": { "works": 2 },
                 "slots": [{ "group": "industry", "slots": 3, "used": 2, "reason": null }] }])
    );
    let sum: u64 = d["totals"].as_object().unwrap().values().map(|r| r["works"].as_u64().unwrap()).sum();
    assert_eq!(sum, 2, "{d}");

    let none = &replies[2]["result"]["structuredContent"];
    assert_eq!((&none["buildings"], &none["places"], &none["totals"]), (&json!([]), &json!([]), &json!({})));
    // `observe` は、定義のあるシナリオだけ施設の合計を出す。
    let text = replies[3]["result"]["structuredContent"].to_string();
    assert!(text.contains("\"works\":2"), "{text}");
}

#[test]
fn list_decisions_handles_utf8_bom_events_json() {
    let temp = TempDir::new("gsg_mcp_bom_events");
    copy_dir_recursive(Path::new(&assets("prototype")), &temp.0);
    let events_path = temp.0.join("data/events.json");
    let raw = fs::read_to_string(&events_path).unwrap();
    fs::write(&events_path, format!("\u{feff}{raw}")).unwrap();

    let replies = initialized_session(&[call(1, "list_decisions", json!({ "assets": temp.0 }))]);
    assert_eq!(replies[0]["result"]["isError"], false, "got: {}", replies[0]);
    let decisions = replies[0]["result"]["structuredContent"]["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 3);
}

#[test]
fn observe_japan_regions_reports_diplomacy_matching_schema() {
    let jp = assets("japan_regions");
    let replies = initialized_session(&[
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        call(2, "observe", json!({ "assets": jp, "seeds": "1..1", "days": 120 })),
    ]);
    let tools = replies[0]["result"]["tools"].as_array().unwrap();
    let observe_tool = tools.iter().find(|t| t["name"] == "observe").unwrap();
    let schema = observe_tool.get("outputSchema").unwrap();
    let content = &replies[1]["result"]["structuredContent"];
    assert_matches_schema(content, schema, "observe");
    assert!(
        content["summary"].get("diplomacy").is_some_and(Value::is_object),
        "外交有効シナリオでは summary.diplomacy が必ず返る: {}",
        content["summary"]
    );
}
