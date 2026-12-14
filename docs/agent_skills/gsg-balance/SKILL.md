---
name: gsg-balance
description: GrandStrategyEngine のシナリオ (assets/ 以下) のデータを変えたあと、勝率の偏り・決着しない局・効果の失敗を gsg-mcp か gsg-cli observe で確かめる手順。データの調整、イベントや決定の追加、AI 方針の変更のあとに使う。
---

# シナリオのバランスを確かめる

GrandStrategyEngine は完全決定論なので、同じシード群なら同じ結果が出ます。データを変えたら次の順に確かめます。

1. 読み込めるか: `validate_assets`（CLI では `gsg-cli validate --assets <dir>`）。`data_hash` が変わったことも確かめる。
2. 変える前の集計を取る: `observe` に `seeds: "0..29"`, `jobs: 4` を渡す（CLI では `gsg-cli observe --assets <dir> --seeds 0..29 --jobs 4 --json`）。変える前のデータで取っておく。
3. 変えたあとで同じシード群を集計し、次を比べる。
   - `summary.winners`: 1 陣営が全局の 6 割を超えて勝っていないか（`max_win_share: 600`）。
   - `summary.reasons.time_limit`: 決着しない局が増えていないか（`max_undecided: 200`）。
   - `summary.script_errors` と `summary.ai_command_failed`: 0 のままか（`max_errors: 0`）。
   - `summary.events_fired` と `summary.decisions_taken`: 足したイベント・決定が実際に使われているか。一度も使われないものは条件か `ai_weight` を見直す。
   - `summary.end_day.median`: 決着までの日数が極端に変わっていないか。
4. 気になる局は `include_games: true` と `timeline: 60` で勢力の推移を見て、`simulate`（または `gsg-cli run --seed <s> --ai-all --ticks <n> --dump-ai <file>`）で同じ局を再現して AI の判断理由を読む。

## 注意

- 結果はデータの小さな変更に敏感です。1 つの数を変えるたびに集計し直し、変えた数と集計の差を記録してください。
- 基準 (`max_win_share` など) はシナリオの性格で決めます。歴史もののシナリオでは強い陣営が勝ちやすいのは自然なので、基準はシナリオごとに決めてください。
- `observe` と `simulate` はファイルを書きません。データの変更は人が確かめてから行ってください。
