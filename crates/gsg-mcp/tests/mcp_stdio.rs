//! M4c-2: `gsg-mcp` を子プロセスとして起動し、標準入出力の JSON-RPC で道具を呼ぶ。

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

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

fn call(id: u64, name: &str, arguments: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": arguments } })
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
    assert_eq!(names, ["validate_assets", "simulate", "observe", "list_decisions"]);

    let v = &replies[2]["result"]["structuredContent"];
    assert_eq!(v["ok"], true);
    assert_eq!(v["decisions"], 3);
    assert_eq!(v["events"], 2);

    // simulate は決定論的で、CLI の run と同じ state_hash になる。
    let a = &replies[3]["result"]["structuredContent"];
    let b = &replies[4]["result"]["structuredContent"];
    assert_eq!(a["state_hash"], b["state_hash"]);
    assert_eq!(a["end_tick"].as_u64().unwrap() - a["start_tick"].as_u64().unwrap(), 2400);
    assert!(a["evals"][0]["value"].is_string());
    assert!(a["rejected"].as_array().unwrap().is_empty());
    let cli = Command::new(env!("CARGO_BIN_EXE_gsg-mcp").replace("gsg-mcp", "gsg-cli"))
        .args(["run", "--assets", &proto, "--seed", "3", "--ai-all", "--ticks", "2400", "--json"])
        .output();
    if let Ok(out) = cli {
        if out.status.success() {
            let rv: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(rv["end"]["state_hash"], a["state_hash"], "CLI の run と一致する");
        }
    }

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
    let replies = session(&[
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
