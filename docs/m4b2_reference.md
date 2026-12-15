# M4b-2 イベントとディシジョンの手引き

M4b-2 では宣言的な Trigger / Effect でイベント（出来事）とディシジョン（決定、GUI では「政策」）を書けるようにし、AI の選択重み `ai_weight` と条件つきの AI の判断 `ai_conditions` を足しました。どれも任意のファイル `data/events.json` に書きます。このファイルが無いシナリオでは何も起きず、`data_hash`・`state_hash`・セーブの形は M4d までと同じです。

式はすべて M4b-1 の式（`docs/m4b1_reference.md`）です。評価するときは対象の陣営が `realm`（と `this`）に束縛されます。ロード時に型を検査し、誤りは `gsg-cli validate` で報告されます。

## ファイルの形

```json
{
  "scripted_effects": { "<名前>": [ <効果>, ... ] },
  "decisions": [ <決定>, ... ],
  "events": [ <イベント>, ... ],
  "ai_conditions": { "default": { "declare_war": "<bool の式>", "recruit": "<bool の式>" },
                     "<AI 方針の名前>": { ... } }
}
```

### 決定 (`decisions`)

| キー | 型 | 既定 | 意味 |
| --- | --- | --- | --- |
| `id` | 文字列 | 必須 | コマンドとセーブで使う ID（英小文字・数字・`_`） |
| `name` / `desc` | 文字列 | `desc` は空 | 画面に出す名前と説明 |
| `visible` | bool の式 | 常に真 | 偽なら一覧に出さない |
| `available` | bool の式 | 常に真 | 偽なら実行できない（一覧には「不可」と出る） |
| `cost` | 数 または `{資源 id: 数}` | 0 | 実行時に払う資源。数だけなら既定の資源 |
| `cooldown_days` | 整数 | 0 | 実行してから次に実行できるまでの日数 |
| `once` | bool | false | 一度しか実行できない |
| `effects` | 効果の列 | 空 | 実行したときの効果 |
| `ai_weight` | fixed の式 | 1 | AI が選ぶ重み。0 以下なら AI は選ばない |
| `ai_weight_by_profile` | `{方針名: 式}` | 空 | AI 方針ごとに `ai_weight` を置き換える |

### イベント (`events`)

| キー | 型 | 既定 | 意味 |
| --- | --- | --- | --- |
| `id` / `title` / `desc` | 文字列 | `desc` は空 | ID・題名・説明 |
| `trigger` | bool の式 | なし | 日次に真になった陣営に起きる。書かないイベントは効果の `fire_event` からだけ起きる |
| `chance_permille` | 整数 0〜1000 | 1000 | trigger が真の日に起きる確率（千分率）。trigger が真なら必ず乱数を 1 回引く |
| `once` | bool | true | 陣営ごとに一度だけ起きる |
| `cooldown_days` | 整数 | 0 | 起きてから次に起きうるまでの日数（`once` が false のとき） |
| `timeout_days` | 整数 | 30 | プレイヤーが選ばないまま過ぎると先頭の選択肢になる日数 |
| `options` | 選択肢の列（1〜16） | 必須 | `name`・`effects`・`ai_weight`・`ai_weight_by_profile` |

### 効果

`"effect"` で種類を選びます。

| 種類 | 引数 | 内容 |
| --- | --- | --- |
| `add_resource` | `resource`（省略で既定の資源）, `amount`（式） | 資源を増減する。0 未満と上限を超えた分は切る |
| `set_variable` | `variable`, `value`（式） | `readwrite` のカスタム変数（realm か global スコープ）を書き換える |
| `reinforce_units` | `amount`（式） | 戦闘中でない部隊の兵力を戻す（種類の上限まで） |
| `spawn_units` | `unit_type`（省略で既定）, `count`（1〜64） | 陣営が所有して支配している戦闘のない陸のうち ID の最も小さいところに部隊を置く |
| `declare_war` / `make_peace` | `target`（realm の式、例 `@KYU`）。`make_peace` は任意の `terms`（`white` 既定 / `cede_occupied`。M5b） | 宣戦・講和。検証はコマンドと同じ（停戦中の宣戦は失敗） |
| `fire_event` | `event` | イベントを起こす（trigger・once・cooldown は見ない）。翌日に解決する |
| `if` | `limit`（bool の式）, `then`, `else` | 条件で分ける |
| `call` | `name` | `scripted_effects` の名前を呼ぶ。循環はロード時にエラー |

効果の 1 つが失敗したとき（式の評価の失敗・範囲外・コマンドの拒否）は、その効果だけを飛ばして `ScriptEffectFailed` を出し、残りは続けます。`gsg-cli observe` は失敗の数を `script_errors` に数えます。

### 条件つきの AI の判断 (`ai_conditions`)

`default` と AI 方針の名前ごとに、宣戦 (`declare_war`) と編成 (`recruit`) を許す条件を書きます。方針の名前に書いたものがあればそちらを使います。偽の日は AI はその行動をせず、`--dump-ai` の理由に `condition` と出ます。式の評価が失敗した日は偽とみなします。

## 日次の順序

日次処理の最後（AI の後）に次の順で行います。決着したあとは何もしません。

1. 発火: 脱落していない最上位陣営を ID 昇順に、イベントを宣言順に見る。保留中でなく、`once` と `cooldown_days` を満たし、`trigger` が真なら乱数を 1 回引き、当たれば保留にする（`EventFired`）。
2. 解決: 保留を ID 昇順に見る。AI の陣営は `ai_weight` が最大の選択肢（同じなら先の方）を選ぶ。プレイヤーの陣営は `timeout_days` を過ぎたら先頭の選択肢を選ぶ。
3. AI の決定: AI の最上位陣営を ID 昇順に、実行できる決定のうち `ai_weight` が最大で 0 より大きいもの（同じなら先の方）を 1 日 1 つだけ実行する。

## コマンドと画面

- コンソール: `decisions [TAG]`（一覧）、`decide TAG <決定 id>`、`choose TAG <保留 id> <選択肢番号>`。選択肢の番号は 0 始まりです。
- リプレイ・`--cmd`: `{"kind":"execute_decision","realm":2,"decision":"mobilization"}`、`{"kind":"choose_event_option","realm":2,"pending":0,"option":1}`。
- GUI: 左上の「政策」ボタン（`events.json` があるシナリオだけ出る）で一覧を開き、決定を実行できます。自陣営にイベントが起きると窓が出て、選択肢を選ぶか「あとで決める」で閉じられます。あとで決めたものは政策の一覧から開き直せます。
- GUI のリプレイ記録: 試合の開始からのコマンドを記録し、コンソールの `replay` で `saves/replay_current.json`（と区切る前の `replay_previous.json`）に書き出します。データの読み直しで `data_hash` が変わったときとセーブを読み込んだときは、その時点で記録を区切ります。

## セーブと決定論

決定の最後の使用日、イベントの最後の発火日、保留中のイベントと保留の採番は `state_hash` と `WorldSave` に入ります（`events.json` があるときだけ足す節）。存在しない決定・イベントの ID を含むセーブは読み込めません。

## 試作シナリオの例

`assets/prototype/data/events.json` に、厭戦気分（カスタム変数 `realm.war_weariness`、`data/variables.json`）を軸にした 3 つの決定（総動員令・戦時国債・復員と休養）と 2 つのイベント（祖国防衛の呼びかけ・厭戦気分の高まり）、AI の宣戦条件（物資 30 以上かつ厭戦気分 70 未満）を入れてあります。勝率への影響は `IMPLEMENTATION_REPORT.md` を見てください。
