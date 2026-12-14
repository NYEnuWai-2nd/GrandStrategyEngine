# gsg-mcp

GrandStrategyEngine の MCP サーバー（M4c-2）。標準入出力で 1 行 1 メッセージの JSON-RPC 2.0 を話します。`gsg-core` には通信・非同期の依存を足していません。

```sh
cargo build --release -p gsg-mcp
# Claude Code などの MCP クライアントに登録する例
#   command: target/release/gsg-mcp
```

| 道具 | 内容 |
| --- | --- |
| `validate_assets` | シナリオを読み込み、`data_hash`・陣営・プロヴィンス数・決定とイベントの数を返す |
| `simulate` | シードと tick 数を指定して進め、`state_hash`・決着・陣営ごとの陸地・式の値を返す（`gsg-cli run --ai-all` と同じ `state_hash`） |
| `observe` | 複数シードの AI 対 AI の集計（`gsg-cli observe` と同じ関数）。バランスの基準の合否を `checks_passed` で返す |
| `list_decisions` | 決定（政策）と保留中のイベントの一覧 |

どの道具もファイルを書きません。`simulate` は 200 万 tick、`observe` は 1,000 シードまでです。手順の例は `docs/agent_skills/gsg-balance/SKILL.md` にあります。
