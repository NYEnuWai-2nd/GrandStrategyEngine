# gsg-mcp

GrandStrategyEngine の MCP サーバー（M4c-2）。標準入出力で 1 行 1 メッセージの JSON-RPC 2.0 を話します。`gsg-core` には通信・非同期の依存を足していません。

## ビルドと接続

```sh
cargo build --release -p gsg-mcp
```

リポジトリ直下の `.mcp.json` の設定例:

```json
{
  "mcpServers": {
    "grandstrategyengine": {
      "command": "target/release/gsg-mcp",
      "cwd": "."
    }
  }
}
```

Windows では `"command": "target/release/gsg-mcp.exe"` にしてください。`assets/prototype` のような相対パスを解決するため、**作業ディレクトリ（`cwd`）は必ずリポジトリ直下**にしてください。

## 道具

全 6 道具が `tools/list` で `outputSchema` を返します。

| 道具 | 内容 |
| --- | --- |
| `validate_assets` | シナリオを読み込み、`ok`・`errors`・`warnings`・`stats`・`provinces`・`data_hash`・陣営・決定とイベントの数を返す |
| `simulate` | シードと tick 数を指定して進め、`state_hash`・`match_outcome`（`tick`・`day` を含む）・陣営ごとの陸地・式の値を返す（`gsg-cli run --ai-all` と同じ `state_hash`）。`start_tick` より前のコマンドは開始時に即時実行され、終了 tick 以降の未実行コマンドは `rejected` に入る。`diagnostics: true` でスクリプト診断を返す |
| `observe` | 複数シードの AI 対 AI の集計（`gsg-cli observe` と同じ関数）。バランスの基準の合否を `checks_passed` で返す |
| `list_decisions` | 決定（`desc`・`cooldown_days`・`once`・`cost`・`available`・`visible`・`effects_count`）・イベント（`has_trigger`・`options_count` 等）・陣営ごとの可否一覧 `availability` を構造化して返す（互換のため `lines` も残す） |
| `list_projects` | プロジェクトのグループ `groups` と定義 `projects`（`target_type`・`work`・`speed`・`cost`・`refund_permille`・`once`・`builds`・`removes` 等）・陣営ごとの枠 `slots`・始められる対象 `availability`（始められないときは `reason`）を返す。`projects.json` のないシナリオでは空 |
| `list_buildings` | 施設の枠のまとまり `slot_groups` と定義 `buildings`・開始時点の場所ごとの枠とレベル `places`・陣営ごとの合計 `totals` を返す。`buildings.json` のないシナリオでは空 |

## エラーコードと安全

- **`-32002`（Server not initialized）**: `initialize` の前に `initialize` / `ping` 以外のメソッド（`tools/list`・`tools/call` 等）を呼んだとき。
- **`-32602`（Invalid params）**: 未知の道具名、`params.name` / `params.arguments` の不正、必須引数の欠落、型・範囲・形式誤り（例: `ticks` 範囲外、`days` と `years` 同時指定、`seeds` 逆順、`@tick` 形式不正）。
- **`isError: true`**: 実行時の失敗（存在しない・壊れた `assets`、未知の `realm` タグ、`observe` 実行失敗など）。未知の国タグのエラーには有効な国タグ一覧を添えます。

どの道具もファイルを書きません。`simulate` は 200 万 tick、`observe` は 1,000 シードまでです。手順の例は `docs/agent_skills/gsg-balance/SKILL.md` にあります。
