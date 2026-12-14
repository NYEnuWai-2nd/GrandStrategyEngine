# M4d データ形式の手引き（部隊の種類・地形・複数資源・文言の表）

M4d で足したデータ形式をまとめる。設計の方針は `docs/architecture.md` の「ルール部品のデータ化と汎用性の確認（M4d）」が正本で、この文書は書き方の手引きである。どのファイルも任意で、置かないシナリオの挙動・`data_hash`・`state_hash`・セーブの形は M4b-1 のまま変わらない（`assets/` と `assets/prototype/` で確認済み）。

見本は `assets/examples/fictional_continent/`（架空の大陸、3 国・28 州・3 兵科・5 地形・2 資源）。`tools/make_example_scenario.py` で地図と JSON を作り直せる。

## 1. `data/unit_types.json`（部隊の種類）

```json
[
  { "id": "infantry", "name": "歩兵", "max_strength": 100, "speed": 15, "attack": 1, "defense": 1,
    "recruit_cost": 60, "recruit_initial_strength": 55, "reinforce_cost_per_strength": 0.75,
    "ai_recruit_weight": 3 },
  { "id": "artillery", "name": "砲兵", "max_strength": 80, "speed": 10, "attack": 1.6, "defense": 0.9,
    "recruit_cost": { "main": 55, "iron": 20 }, "recruit_initial_strength": 50,
    "reinforce_cost_per_strength": { "main": 0.7, "iron": 0.1 }, "ai_recruit_weight": 2 }
]
```

- `id` は `[a-z][a-z0-9_]{0,31}`。先頭の種類が既定（`units.json` で `type` を省いた部隊、`spawn` / `recruit` で種類を省いたとき）。
- 省いた値は `scenario.json` の `rules`（`unit_max_strength`・`unit_speed`・`recruit_cost` など）から取る。`attack` / `defense` の既定は 1。
- 費用は数値なら既定の資源だけ、オブジェクトなら資源の id ごと。宣言していない資源の id はロードエラー。
- `ai_recruit_weight`（0..=1000、既定 1）: AI は自国の部隊の種類ごとの数をこの重みの比に近づける。重み 0 の種類は AI が編成しない。
- 戦闘: 与える損害は「兵力 × 攻撃側なら `attack`、守備側なら `defense`」で、守備側には地形の防御補正が掛かる。退却の閾値は種類の `max_strength × retreat_threshold`。

## 2. `data/terrains.json` と `provinces.json` の `terrain`

```json
[
  { "id": "plains", "name": "平原", "defender_bonus": 1.3, "move_cost": 1 },
  { "id": "mountains", "name": "山岳", "defender_bonus": 2.4, "move_cost": 2.2, "color": [140, 130, 125] }
]
```

- 県（州）ごとに `provinces.json` の `"terrain": "mountains"` で付ける。付けない県は `rules.defender_bonus` を使う。
- `move_cost`（0 より大きく 100 以下）はその県へ入る辺のコストに掛かる（隣接グラフに焼き込むので経路探索も同じ値を使う）。
- 必要兵力 `required_attack_strength_with(守備兵力, 実効補正)` の実効補正は「地形の防御補正 × 守備側の平均 `defense` ÷ 攻撃側の平均 `attack`」。AI の局地攻撃の割り当てと GUI の攻撃予測が同じ値を使う。

## 3. `data/resources.json` と `production`

```json
[
  { "id": "main", "name": "資金", "initial": 80, "max": 240, "base_daily_income": 2.2, "province_daily_income": 0.08 },
  { "id": "iron", "name": "鉄", "initial": 10, "max": 120 }
]
```

- 既定の資源の id は `main`。`main` を書けば名前と量を上書きでき、書かなければ `rules` と `labels.resource` から作る。
- `provinces.json` の `"production": { "iron": 0.6 }` は、その県を直接支配する国が毎日得る量。
- `realms.json` の `stockpile` は数値（既定の資源）かオブジェクト（資源ごと）。
- 式では `realm.resource.<id>` で量を読む。他に `unit.attack`・`unit.defense`・`unit.max_strength`・`unit.speed`・`province.defender_bonus` を足した（組み込みの名前なので、同じ名前のカスタム変数は作れない）。

## 4. `loc/ja.json`（文言の表、表示専用）

```json
{ "unit.name": "第{n}連隊", "unit.name_typed": "第{n}{type}連隊", "recruit.line_typed": "この{province}で{type}連隊を 1 つ募集します" }
```

- キーは英小文字・数字・`.`・`_`。値の `{名前}` は GUI が置き換える。無いキーは GUI の既定の文言を使う。
- 今のキー: `unit.name`・`unit.name_typed`・`hud.units.line`・`recruit.line`・`recruit.line_typed`。GUI の文言の大半はまだ直書きで、表へ移すのは続きの作業。用語（`県`・`物資` など）はこれまでどおり `scenario.json` の `labels` で上書きし、県ビューと上部バーの説明文も `labels.province` を使うようにした。

## 5. コマンドと CLI

```text
spawn ALD 3 cavalry
recruit ALD 3 artillery
```

種類は省略できる（既定の種類）。`gsg-cli run --dump-units` は種類が 2 つ以上のシナリオで `type=` を、`--dump-realms` は資源が 2 つ以上で資源ごとの量を出す。

## 6. 決定論とセーブ

- `state_hash` は版 7 のまま。種類が 2 つ以上のときだけ部隊の種類を、資源が 2 つ以上のときだけ既定以外の資源の量を末尾に足す（どちらも無いシナリオのハッシュは変わらない）。
- `data_hash` は定義ファイルと `terrain` / `production` / `type` / 資源ごとの `stockpile` があるときだけ、その節を足す。
- セーブは版 5 のまま。`units[].unit_type`（既定の種類なら省く）と `realms[].resources` を任意の項目として足した。
