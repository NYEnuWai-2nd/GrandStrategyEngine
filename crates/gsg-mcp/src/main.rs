//! `gsg-mcp`: 標準入出力の MCP サーバー (M4c-2)。
//!
//! 1 行に 1 つの JSON-RPC 2.0 メッセージを読み、応答を 1 行で返す。道具の中身は [`gsg_mcp::Server`]。

use std::io::{BufRead, Write};

fn main() {
    let mut server = gsg_mcp::Server::new();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = server.handle_line(&line) {
            if writeln!(stdout, "{reply}").and_then(|()| stdout.flush()).is_err() {
                break;
            }
        }
    }
}
