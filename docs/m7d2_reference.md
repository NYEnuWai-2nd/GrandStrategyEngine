# 施設の書き方（M7d-2）

工場や要塞のように「建て終わった後に、県やステートに残って効き続けるもの」を、シナリオのデータだけで書く方法です。実装は `gsg_core::buildings`、建てる作業は [`m7d1_reference.md`](m7d1_reference.md)（プロジェクト）、効果の書き方と効く範囲は [`m7c2_reference.md`](m7c2_reference.md)（修正値）、式の文法は [`m4b1_reference.md`](m4b1_reference.md) を参照してください。

定義は `data/buildings.json`（任意）に書きます。ファイルのないシナリオでは何も起きず、`data_hash`・`state_hash`・セーブの中身も変わりません。画面と文言は 9 節です。

## 1. 例: 枠を分け合う 2 種類の工場と、県の要塞

ステートの 6 枠を民需工場と軍需工場で分け合い、120 日で 1 つ建ちます。民需工場は 60 日で軍需工場へ転換できます。要塞は県に 3 レベルまで建てられます。

`data/resources.json`:

```json
[ { "id": "supply", "name": "物資", "initial": 100, "max": 500, "base_daily_income": 1, "province_daily_income": 0 },
  { "id": "arms", "name": "兵器", "initial": 0, "max": 500, "base_daily_income": 0, "province_daily_income": 0 } ]
```

`data/variables.json`:

```json
{ "variables": [ { "name": "state.industry_slots", "type": "fixed", "min": 0, "default": 6 } ] }
```

`data/buildings.json`:

```json
{
  "slot_groups": [ { "id": "industry", "scope": "state", "slots": "state.industry_slots" } ],
  "buildings": [
    { "id": "civil_factory", "scope": "state", "slot_group": "industry",
      "effects": [ { "target": "resource_income", "resource": "supply", "add": 2 } ] },
    { "id": "arms_factory", "scope": "state", "slot_group": "industry",
      "effects": [ { "target": "resource_income", "resource": "arms", "add": 1 } ] },
    { "id": "fort", "scope": "province", "max_level": 3,
      "effects": [ { "target": "unit_defense", "mult": 0.1 } ] }
  ],
  "initial": [ { "state": 3, "levels": { "civil_factory": 2 } } ]
}
```

`data/projects.json`:

```json
{
  "groups": [ { "id": "construction", "slots": 3 } ],
  "projects": [
    { "id": "build_civil", "group": "construction", "target_type": "state", "work": 120, "cost": { "supply": 20 },
      "builds": "civil_factory" },
    { "id": "build_arms", "group": "construction", "target_type": "state", "work": 120, "cost": { "supply": 20 },
      "builds": "arms_factory" },
    { "id": "convert_to_arms", "group": "construction", "target_type": "state", "work": 60, "cost": { "supply": 5 },
      "removes": "civil_factory", "builds": "arms_factory" },
    { "id": "build_fort", "group": "construction", "target_type": "province", "work": 30, "cost": { "supply": 10 },
      "builds": "fort", "ai_weight": "if(province.victory_points > 0, 1, 0)" }
  ]
}
```

`loc/ja.json`:

```json
{ "buildings.title": "施設", "building_group.industry": "工業",
  "building.civil_factory": "民需工場", "building.arms_factory": "軍需工場",
  "building.fort": "要塞", "building.fort.desc": "この県を守る部隊の防御を上げます。",
  "project_group.construction": "建設", "project.build_civil": "民需工場の建設",
  "project.build_arms": "軍需工場の建設", "project.convert_to_arms": "軍需工場への転換",
  "project.build_fort": "要塞の建設" }
```

この節の JSON は、テスト `the_reference_example_runs_as_written` がこの文書から読み取って動かしています。

## 2. 定義

`slot_groups`（枠を分け合うまとまり）:

| 欄 | 既定 | 意味 |
| :--- | :--- | :--- |
| `id` | 必須 | 英小文字の id |
| `scope` | 必須 | `state` か `province` |
| `slots` | 必須 | 1 か所あたりの枠の数。数か、その場所を束縛した `fixed` の式。小数は切り捨て、0 より小さければ 0 |
| `name` | `building_group.<id>` | 表示名のキー |

`buildings`（施設）:

| 欄 | 既定 | 意味 |
| :--- | :--- | :--- |
| `id` | 必須 | 英小文字の id |
| `scope` | 必須 | 置く場所。`state` か `province` |
| `slot_group` | なし | 使う枠のまとまり（`scope` が同じもの）。1 レベルで 1 枠使う |
| `max_level` | なし | 1 か所の最大レベル（1 以上） |
| `effects` | 空 | 1 レベルあたりの効果 |
| `name` | `building.<id>` | 表示名のキー。説明は `building.<id>.desc` |
| `icon` | なし | アイコンの名前。画面が知らない名前なら、文字だけで出す |

`slot_group` と `max_level` は、少なくとも片方を書きます。両方書けば、どちらも守ります。

`initial`（開始時のレベル）: `state` か `province` の番号と、施設の id ごとの `levels`。置けるのは ID 1 以上のステートと陸の県です。変数と数値の初期値を入れた後に枠と最大レベルを確かめ、超えていればロードエラーになります。

- `slots` の式は使うたびに評価します。イベントで `state.industry_slots` を増やせば、その日のうちに使えます。
- 誤り（知らない施設、場所の違い、型の違いなど）は、まとめてロードエラーになります。

## 3. 効果

書き方と効く範囲は、同じ `scope` の修正値と同じです（ステートなら `resource_income` とステート・県の数値、県なら `resource_income`・`unit_defense` と県の数値）。

- 合計は「1 レベルあたりの強さ × レベル」。
- 強さが定数なら、レベルが変わった瞬間に効く。式なら、次の日の評価から効く（それまでは前の日の値のまま）。
- レベルに比例する分はエンジンが掛けるので、式に書かなくてよい。レベルごとに効き方を変えたいときだけ、式で自分のレベルを読む（例: 3 レベルから強くなる要塞は `if(province.building.fort >= 3, 0.2, 0.1)`）。
- 数値（`stat`）を通して自分に戻る式は、循環としてロードエラーになる。

### 一部だけ占領されたとき

**自動で分配されるのは `resource_income` だけです。** ステートの施設の `resource_income` は、陸の県の数で割って、各県の支配国に入ります。3 県のうち 1 県を占領されると、占領した国に 3 分の 1 が入ります。

ステートの数値（`stat.<id>`）は分配されません。国へ集計するときに、`state.owner` か `state.controller` の国に丸ごと入ります。

| 書き方 | 3 県のうち 1 県を占領されたとき |
| :--- | :--- |
| 効果 `resource_income` | 所有国に 3 分の 2、占領した国に 3 分の 1 |
| `sum(states, if(state.owner == realm, state.stat.x, 0))` | 所有国にすべて |
| `sum(states, if(state.controller == realm, state.stat.x, 0))` | 支配する県の最も多い国（ここでは所有国）にすべて |

分けたい産出は、数値ではなく資源として書いてください。なお、`stat` がどの国の修正値を受けるかは、今までどおり数値の `side` で決まります。

## 4. 建てる・取り壊す・転換する

`projects.json` のプロジェクトに書きます。

| 欄 | 完成すると |
| :--- | :--- |
| `builds` | 対象の場所で、その施設のレベルが 1 上がる |
| `removes` | 対象の場所で、その施設のレベルが 1 下がる |

両方書けば転換、`removes` だけなら取り壊しです。`target_type` は施設の `scope` と同じにします。違う場合と、`builds` と `removes` が同じ場合は、ロードエラーです。

**`removes` のあるプロジェクトは、`ai_weight` を書かなければ AI が選びません**（重み 0）。AI にも使わせたいときは `ai_weight` を書いてください。

### 始める条件（[`m7d1_reference.md`](m7d1_reference.md) の 4 節に足すもの）

- 建てる施設の「レベル + 建設中」が `max_level` より小さい。
- 建てる施設の枠に空きがある。使っている枠は「レベルの合計 + 建設中」で、占領で止まっているものも建設中に数える。
- 取り除く施設の「レベル − 取り除き中」が 1 以上ある。

転換の枠は、2 つの施設のまとまりで決まります。

| 転換 | 枠 |
| :--- | :--- |
| 同じまとまりの中 | 新しい枠は要らない（枠が埋まっていても始められる） |
| 違うまとまりへ | 始めるときに建てる側の枠を 1 つ取り、完成したときに取り除く側の枠が空く |

枠の数が後から減っても、建ったものと進行中のものは残ります。空くまで新しく始められないだけです。

### 完成と喪失

完成した日に、取り除く → 建てる → `on_complete` の順に適用します。`on_complete` の式は、新しいレベルを読みます。

取り除く施設がイベントなどで足りなくなったプロジェクトは、完成を待たずに、次の日次処理で `target_lost` として消えます（`on_cancel` が動く）。同じ場所で複数が取り除き中なら、プロジェクトの番号（id の昇順）が大きいものから、足りる数になるまで消えます。

## 5. 効果 `change_building`

決定・イベント・プロジェクトの効果から、レベルを増減できます。

```json
{ "effect": "every", "over": "states", "limit": "state.owner == realm",
  "effects": [ { "effect": "change_building", "id": "civil_factory", "by": -1 } ] }
```

- `by` は数か `fixed` の式。小数は 0 に近いほうへ切り捨てる。
- 束縛中のステート（県の施設なら県）で働く。束縛していなければロードエラー。`scripted_effects` の中では、その中で束縛する。
- 減らすときは 0 で止まる。増やすときは、`max_level` と枠のそれぞれから建設中の分を引いた残りで止まる。

## 6. 占領と講和

レベルは場所に付き、国には付きません。占領されても講和で割譲されても壊れずに残り、支配している側が使います。要塞の `unit_defense` は、どの国のものでも、その県にいる部隊に効きます。

## 7. 式・イベント・道具

- 式: `state.building.<id>`・`province.building.<id>`（レベル。`fixed`）。`buildings.json` のあるシナリオでは `building` が予約語になり、`state.building.x` のような変数は宣言できない。
- `WorldEvent::BuildingChanged`（場所・施設・前と後のレベル）: レベルが実際に変わったときだけ出る。
- 内訳: 寄与の出どころが「施設」とレベルになる。1 施設で 1 行。陣営の収入の内訳では、ほかの県・ステートの修正値と合わせて 1 行にまとまる。
- コンソール: `buildings`（施設のあるすべての場所）、`buildings <県の番号>`（その県と、県のあるステート）、`buildings state <番号>`。
- `gsg-mcp` の `list_buildings`: 定義と、開始時の場所ごとの枠・レベル、陣営ごとの合計。
- `gsg-cli observe`: 終了時に陣営ごとに使っている施設の合計 `buildings`（`buildings.json` のあるシナリオだけ）。県の施設は県の支配国、ステートの施設は `state.controller` の国に数え、属国の分は宗主に入れる。

## 8. セーブと決定論

- レベルは `state_hash`（`buildings.json` があるときだけ足す節。`STATE_HASH_VERSION` は 7 のまま）とセーブ v13（`buildings`。無ければ書かない）に入ります。v5〜v12 のセーブも読めます。
- 建設中と取り除き中の数は保存せず、進行中のプロジェクトから数えます。
- セーブを読むときは、枠と最大レベルを確かめません。後から枠が減ることがあるためです。
- 定義の書き順で変わるのは、`data_hash`、一覧の並び、AI の同点の選び方（プロジェクトの書き順）だけです。

## 9. 画面と文言

`buildings.json` のないシナリオでは、何も増えません。

- **県パネル**: 「施設」の行に、アイコンとレベルを並べます（この県、ステートの順。レベル 0 は出さない）。入りきらない分は `+N`。建っているものが無ければ、建設中の数か空いている枠の数を出します。この県とステートに、レベルも枠も建設中のものも無ければ、行を出しません。844×390 で収まらないときは、見出しと行動の段（編成・宣戦など）の間だけがスクロールします。
- **一覧**（行を押す）: 「この県」とステート名の見出しごとに、占領している国の 1 行（ステートでは、占領している県の数 / 陸の県の数も出す）、枠、施設の行（レベル、今のレベルでの効果の合計、建設中・転換中・取り壊し中）。施設の行を押すと説明が開きます。自国の県で、始められるものか進行中のものがあれば、下の行からその一覧へ進めます。他国の施設も見えます。
- **枠**: 黒塗り = 完成、灰色と枠線 = 建設中、白と細い線 = 空き。右の `4/6` は「建っている数 / 枠」、`+1` は建設中です。同じまとまりの中の転換は、完成の側に数えます。10 枠を超えると横棒にします。枠が減って使っている数が超えると、数を赤で出します。
- **プロジェクト**: `builds`・`removes` のあるものは、詳細の「完了時」に減る施設（−1）と増える施設（+1）が出ます。一覧の行の先頭は施設のアイコンです（転換は `A → B`）。停止中の行と、アイコンの無い施設では、ふつうの先頭になります。

### アイコン

`icon` に書ける名前は次の 4 つです。ほかの名前と未指定は、名前だけで出します。

| `icon` | 絵 |
| :--- | :--- |
| `factory` | 工場（のこぎり屋根と煙突） |
| `arms` | 軍需（2 発の砲弾） |
| `fort` | 要塞（銃眼のある城壁） |
| `port` | 港（錨） |

### 文言

`loc/<言語>.json` に書きます。

| キー | 中身 |
| :--- | :--- |
| `buildings.title` | 行と一覧の見出し（無ければ「施設」） |
| `building_group.<id>` | 枠のまとまりの名前 |
| `building.<id>` | 施設の名前（`name` で変えられる） |
| `building.<id>.desc` | 説明（任意。`name` を変えてもこのキー） |

画面の定型の文（`buildings.*`・`error.project.*`）の英語は `crates/gsg-app/assets/loc/en.json` にあり、シナリオの表で上書きできます。

施設を定義したシナリオを `--capture-dir` で撮ると、施設の場面の組（`capture.rs` の `BUILDING_SHOTS`）になります。
