# M4b-1 データ形式の手引き（変数・式・AI 方針）

M4b-1 で足したデータ形式と CLI の使い方をまとめる。設計の方針は `docs/architecture.md` の「変数システムとアクセス境界」と「AI 方針のデータ化」が正本で、この文書は書き方の手引きである。どちらのファイルも任意で、置かないシナリオの挙動と `data_hash` は M4a のまま変わらない。

## 1. `data/variables.json`

```json
{
  "tokens": ["peace", "war"],
  "variables": [
    { "name": "realm.morale", "type": "fixed", "default": 1, "min": 0, "max": 2 },
    { "name": "realm.stance", "type": "token", "default": "peace", "access": "readonly" },
    { "name": "global.tension", "type": "fixed", "default": 0 }
  ],
  "formulas": [
    { "name": "realm.power", "type": "fixed", "expr": "realm.strength * realm.morale" },
    { "name": "global.total_power", "type": "fixed", "expr": "sum(realms, realm.power)" }
  ],
  "initial": [
    { "variable": "realm.stance", "target": "EJP", "value": "'war'" }
  ],
  "max_steps": 200000
}
```

- **型**: `fixed`（`Fixed`、ミリ単位の固定小数点）、`bool`、`token`（`tokens` に宣言した名前。UTF-8 のバイト順で採番するので、並べる順で `state_hash` は変わらない）、`realm`（`RealmId`。0 は「なし」）。式の中では `province` / `state` / `unit` の参照も扱える。
- **スコープ**: 名前の先頭が `global.` / `realm.` / `province.` / `state.` のどれか。カスタム変数は `unit.` に置けない（ユニットは生まれて消えるので、値の持ち主がいなくなる）。式（`formulas`）は `unit.` にも置ける。
- **アクセス**: `readwrite`（既定。`setvar` で変えられる）、`readonly`（データの初期値だけ）、`internal`（式からは読めない。エンジンと開発者コマンドの `setvar` だけが使う）。組み込みの値（`realm.strength` など）はすべて `readonly`。
- **予約した名前**: `resource.*`・`unit_type.*`・`terrain.*` は M4d のために空けてある。資源の量は `realm.resource.main` で引く（M4a の資源 1 種の id を `main` とした）。
- **式**: `+ - * /`、比較、`and` / `or` / `not`、`if(c, a, b)`、`min` / `max` / `abs` / `clamp` / `sqrt` / `floor` / `ceil`、`at_war(a, b)` / `same_side(a, b)`、集計 `sum` / `count` / `any` / `all` / `reduce(coll, 初期値, acc 式)` を `realms` / `provinces` / `states` / `units` に使える。`@EJP.strength` のようにタグで陣営を直接引ける。`this` は式を評価している持ち主。
- **毎日の自動変化**（M7c-2）: `fixed` 型の変数に `daily`（1 日の変化の式）を書くと、日次処理の最初に足し、`min`・`max` で止める。書き方は [`m7c2_reference.md`](m7c2_reference.md)。
- **宣言した数値**（M7c-2）: `modifiers.json` の `stats` で宣言した数値は `<スコープ>.stat.<id>` で読む（`stat` は予約語）。
- **プロジェクトの回数**（M7d-1）: `projects.json` のプロジェクトを完了した回数は `realm.project_done_count.<id>`、進行中の数は `realm.project_active_count.<id>` で読む（どちらも `fixed`。`project_done_count`・`project_active_count` は予約語）。書き方は [`m7d1_reference.md`](m7d1_reference.md)。
- **施設のレベル**（M7d-2）: `state.building.<id>`・`province.building.<id>`（どちらも `fixed`）。`building` は、`buildings.json` のあるシナリオだけで予約語になる。書き方は [`m7d2_reference.md`](m7d2_reference.md)。
- **エラー**: 0 除算・桁あふれ・負の平方根・ステップ数上限（`max_steps`、既定 200000）・存在しない陣営の参照は値を丸めずエラーで止める。ロード時の静的検証は誤りをまとめて報告する（型の不一致、未定義の名前、式の循環、範囲外の初期値など）。
- **動的状態**: カスタム変数の値は `state_hash`（v7）と `WorldSave`（v5 の `variables`）の対象。既定値と同じ値はセーブに書かない。

GUI のコンソール（開発者モード）:

```text
eval sum(realms, realm.strength)
eval @EJP: realm.power
setvar realm.morale EJP 1.5
setvar global.tension - global.tension + 1
```

`setvar` は `SimCommand::SetVariable` としてリプレイに残る。`eval` は問い合わせなので `gsg-cli run --cmd` では使えない。CLI では `--eval` で終了時の値を出す（状態は変えない）。

```text
gsg-cli run --assets assets/prototype --ticks 2400 --ai-all \
  --eval "@EJP: realm.strength" --eval "count(provinces, province.controller == @KYU)"
```

## 2. AI 方針 `ai_profiles`（`scenario.json`）と `ai_profile`（`realms.json`）

```json
"ai_profiles": {
  "default":    { "assign_rounds": 4 },
  "aggressive": { "war_margin": "1.1", "attack_margin": "1.0",
                  "priorities": { "attack": 1, "garrison": 6 } },
  "turtle":     { "declare_war": false, "reserve_stockpile": 40, "max_strength_per_front": 4 }
}
```

```json
{ "tag": "KYU", "name": "九州", "color": [200, 60, 60], "ai": true, "ai_profile": "aggressive" }
```

| 項目 | 意味 | 範囲 | 省略時 |
| :--- | :--- | :--- | :--- |
| `declare_war` | 宣戦するか | bool | `rules.ai_declare_war` |
| `recruit` | 編成するか | bool | `true` |
| `war_margin` | 宣戦の余裕の倍率。`自陣営の総兵力 >= 必要兵力(相手の総兵力) × war_margin` で宣戦する | 正 | `rules.ai_war_strength_ratio` |
| `attack_margin` | 攻撃に集める兵力の余裕の倍率（必要兵力に掛ける） | 正 | `rules.ai_attack_ratio` |
| `reserve_stockpile` | 編成のときに残す資源 | 0 以上 | `rules.ai_reserve_stockpile` |
| `max_strength_per_front` | 平時に貯める兵力の上限（前線の土地 1 つあたり兵力上限の何倍か） | 1..=100 | 3 |
| `assign_rounds` | 部隊の割り当てを繰り返す最大回数 | 1..=16 | 4 |
| `priorities.*` | 目標の優先度の段階（小さいほど優先）。`defend_battle` / `defend_threat` / `attack_battle` / `capture_empty` / `attack` / `garrison` | 0..=16 | 0 / 1 / 1 / 1 / 2 / 4 |
| `province_tags.<tag>.attack` | M5a: 敵の支配するそのタグの州への目標（攻撃・攻撃戦闘への増援・空き地の占領）の段階を上げる数 | 0..=16 | 0 |
| `province_tags.<tag>.defend` | M5a: 自陣営の支配するそのタグの州の目標（防衛戦闘・脅威への守り・駐屯）の段階を上げる数 | 0..=16 | 0 |
| `province_tags.<tag>.garrison` | M5a: 前線（平時は国境）のそのタグの州の駐屯に求める兵力（兵力上限の何倍か。通常の値より大きいときだけ） | 0..=10 | 0 |

- 値は `rules.ai_*` → `ai_profiles.default`（あれば）→ 陣営に割り当てたプロファイルの順に重ね、後のものが書いた項目だけを上書きする。`default` は `ai_profile` を書かない陣営にも効く。
- 使われるのは、その日に判断する最上位の陣営に割り当てたものだけ。属国に書いた `ai_profile` は独立したときに効く。
- 名前は英小文字で始まる 32 文字以内の `[a-z0-9_]`。未知の項目、範囲外の値、定義の無い名前の割り当てはロード時のエラーになる。
- プロファイルは静的データで、定義と割り当ては書いたときだけ `data_hash` に入る。`state_hash` とセーブには入らない。
- `province_tags` のタグは `provinces.json` のどこかの州の `tags` に無ければロード時のエラーになる。州が複数のタグを持つときは `attack` / `defend` を足し、`garrison` は大きい方を使う。`--dump-ai` の `units.tagged` に、重みで段階か必要兵力を変えた目標が出る。
- 条件で値を変える判断（例: 資源が少ないときは宣戦しない）は M4b-1 では書けない。M4b-2 の `ai_weight` で式として書く。

## 3. 判断理由の出力 `gsg-cli run --dump-ai`

```text
gsg-cli run --assets assets/prototype --ticks 2400 --ai-all --dump-ai ai.jsonl
```

AI 担当の最上位陣営が 1 日に 1 回行う判断を、1 行 1 件の JSON で書き出す。記録の有無で `state_hash` とリプレイは変わらない。

```json
{"tick":24,"day":1,"realm":"EJP","profile":null,"strength":"300","enemies":[],"has_front":false,
 "war":{"margin":"1","candidates":[{"target":"CJP","strength":"300","required":"367.424","needed":"367.424","ok":false}],"declared":null},
 "recruit":{"stockpile":"111.04","threshold":"75","goal":"600","site":6,"reason":"recruited"},
 "units":{"pending":3,"targets":6,"assigned":3,"moves":1,"stops":0}}
```

- `war`: 宣戦を検討した日だけ。候補ごとに相手の総兵力、必要兵力（`required`）、倍率を掛けた基準（`needed`）、基準を満たしたか（`ok`）。満たした候補のうち総兵力が最も小さい相手に宣戦する。
- `recruit.reason`: `recruited`（編成した）、`goal_reached`（目標の総兵力に達している）、`stockpile_below_threshold`（資源が `threshold` 未満）、`no_eligible_site`（安全に編成できる土地が無い）、`profile_no_recruit`、`resources_disabled`。
- `units`: 再判断したユニット数、目標の数、目標を割り当てたユニット数、出した移動・停止の数。

ライブラリからは `World::set_ai_trace(true)` と `World::take_ai_trace()` で同じ記録を取り出せる。
