# プロジェクトの書き方（M7d-1）

建設・研究・国家方針・戦争の正当化のように、「費用を払って始める → 毎日進む → 終わった日に効果が出る」ものを、シナリオのデータだけで書く方法です。実装は `gsg_core::projects`、式の文法は [`m4b1_reference.md`](m4b1_reference.md)、効果は [`m4b2_reference.md`](m4b2_reference.md)、建設速度などの数値は [`m7c2_reference.md`](m7c2_reference.md) を参照してください。

定義は `data/projects.json`（任意）に書きます。ファイルのないシナリオでは何も起きず、`data_hash`・`state_hash`・セーブの中身も変わりません。画面の出し方は「7. 画面と文言」にまとめます。

## 1. 例: 120 日かかる工場の建設

`data/variables.json`:

```json
{ "variables": [ { "name": "state.factories", "type": "fixed", "min": 0 } ] }
```

`data/modifiers.json`:

```json
{ "stats": [ { "id": "construction_speed", "scope": "state", "base": 1, "min": 0.1, "max": 3 } ] }
```

`data/projects.json`:

```json
{
  "groups": [
    { "id": "construction", "slots": "1 + floor(realm.land_count / 10)" },
    { "id": "research", "slots": 1 }
  ],
  "projects": [
    { "id": "build_factory", "group": "construction", "target_type": "state",
      "work": 120, "speed": "state.stat.construction_speed", "cost": 60, "refund_permille": 500,
      "available": "state.factories < 5",
      "on_complete": [
        { "effect": "set_variable", "variable": "state.factories", "value": "state.factories + 1" } ],
      "ai_weight": "10 - state.factories" },
    { "id": "basic_metal", "group": "research", "work": 60, "once": true },
    { "id": "steel", "group": "research", "work": 90, "once": true,
      "available": "realm.project_done_count.basic_metal > 0" }
  ]
}
```

`loc/ja.json`:

```json
{ "project_group.construction": "建設", "project_group.research": "研究",
  "project.build_factory": "工場の建設",
  "project.build_factory.desc": "ステートに工場を 1 つ足します。" }
```

建設速度が 1 なら 120 日、1.5 なら 80 日で終わります。ステートの県を 1 つでも占領されている間は止まり、取り返すと続きから進みます。

## 2. グループ `groups`

枠（同時に進められる数）を分け合うまとまりです。

| 欄 | 既定 | 意味 |
| :--- | :--- | :--- |
| `id` | 必須 | 英小文字の id |
| `slots` | 必須 | 同時に進められる数。数か、`realm` の `fixed` の式。小数は切り捨て、0 より小さければ 0 |
| `name` | `project_group.<id>` | 表示名のキー |

枠が途中で減っても、進行中のものは続きます。空くまで新しく始められないだけです。順番待ちの列はありません。

## 3. プロジェクト `projects`

| 欄 | 既定 | 意味 |
| :--- | :--- | :--- |
| `id` / `group` | 必須 | id と、属するグループ |
| `target_type` | `none` | 対象の種類（`none`・`state`・`province`・`realm`） |
| `work` | 必須 | 必要な量（0 より大きい数）。`speed` が 1 なら日数と同じ |
| `speed` | `1` | 1 日の進み（数か `fixed` の式）。毎日評価し、0 より小さければ 0 |
| `cost` | 0 | 始めるときに全額払う資源（書き方は決定と同じ） |
| `refund_permille` | 0 | 自分でやめたときに返す割合（千分率、0〜1000） |
| `visible` / `available` | 真 | 一覧に出すか、始められるか（`bool` の式）。見るのは始めるときだけで、進行中のものは止まらない |
| `once` | `false` | 真なら、1 つの陣営で 1 度だけ完了できる。別の対象で進めている間も、2 つ目は始められない |
| `builds` / `removes` | なし | 完了すると、対象の場所で 1 レベル増える施設と減る施設（M7d-2。[`m7d2_reference.md`](m7d2_reference.md)） |
| `on_complete` | 空 | 完了したときの効果 |
| `on_cancel` | 空 | 完了せずに消えたときの効果。**自分でやめたときだけでなく、対象を失って消えたときにも動く**（5 節の表） |
| `ai_weight` / `ai_weight_by_profile` | 1 / 空 | AI の選択の重み（決定と同じ）。`removes` のあるプロジェクトだけ、`ai_weight` の既定は 0 |
| `name` | `project.<id>` | 表示名のキー。説明は `project.<id>.desc` |

式と効果では、次の名前が使えます。

| 名前 | 中身 |
| :--- | :--- |
| `realm` / `root` | 始めた陣営。`with` や `every` で `realm` が変わっても、`root` は変わらない |
| `state` / `province` | 対象（`target_type` が `state` / `province` のとき） |
| `other` | 対象の相手国（`target_type` が `realm` のとき） |

- `scripted_effects` を `call` できます。渡るのは始めた陣営だけなので、対象のステートや県を使う効果は `on_complete` に直接書いてください。
- どの式からも（`events.json` の `available` などからも）、`realm.project_done_count.<id>`（完了した回数）と `realm.project_active_count.<id>`（進行中の数。止まっているものも数える）を読めます。
- 誤り（知らないグループ、型の違い、束縛されていない対象、範囲外の数など）は、まとめてロードエラーになります。

## 4. 始める条件

次のすべてを満たすときだけ始められます。

1. 宗主がなく、脱落しておらず、決着がついていない。
2. グループの枠が空いている。
3. 同じプロジェクトを同じ対象で進めていない。`once` なら、完了しておらず、進行中のものもない。
4. 対象が次の条件を満たす。
   - 県: 自国が所有し、支配している陸の県。
   - ステート: 陸の県のすべてを、自国が所有し、支配している。
   - 相手国: 自国以外の独立した国で、脱落していない。
5. `builds`・`removes` を書いたものは、枠・最大レベル・取り除く施設の条件を満たす（[`m7d2_reference.md`](m7d2_reference.md) の 4 節）。
6. `visible` と `available` が真で、費用を払える。

属国の県は宗主の県として数えます。宗主は属国のステートでも始められます。

## 5. 毎日の処理

日次処理の、勝敗の判定と AI の軍事行動の間で進みます。その日の数値と占領が反映され、空いた枠は AI が同じ日に使えます。

| 起きたこと | プロジェクト | 費用 | `on_cancel` | `WorldEvent` |
| :--- | :--- | :--- | :--- | :--- |
| 進みが `work` に届いた | 完了。回数を記録し、施設を取り除いて建ててから `on_complete` | — | 動かない | `ProjectCompleted` |
| 対象の県（ステートなら陸の県のどれか）を占領されている | 止まる。進みは残り、枠は使ったまま | — | 動かない | なし |
| 自分でやめた（`CancelProject`） | 消える | `refund_permille` の分が戻る（資源の上限で切る） | **動く** | `ProjectCancelled`（`cancelled`） |
| 対象の県（ステートなら陸の県のどれか）が、講和などで自国の所有でなくなった。相手国が脱落したか、独立を失った。取り除く施設が足りなくなった（M7d-2） | 消える | 戻らない | **動く** | `ProjectCancelled`（`target_lost`） |
| 始めた陣営が脱落したか、属国になった | 消える | 戻らない | 動かない | `ProjectCancelled`（`realm_gone`） |

- すべてのプロジェクトの判定と進みを先に計算し、その後で消滅と完了を適用します。ほかの完了の効果で、その日の進みは変わりません。
- 先に適用した効果で対象や陣営が失われたら、同じ日に完了するはずだったものも完了せずに消えます。
- 余った進みは次へ持ち越しません。
- `speed` の評価に失敗した日は進まず、`ScriptEffectFailed` をプロジェクト 1 つにつき 1 日 1 件出します。
- 効果が起こした出来事には、今までどおり `on_actions` が続きます。
- 決着がついた後は進みません。やめることは、進行中ならいつでもできます（決着した後も）。

`on_cancel` で「やめた」と「失った」を分ける方法は用意していません。両方で起きてよい効果だけを書いてください。

## 6. AI

AI の最上位の陣営は、始められるプロジェクトと対象の組のうち `ai_weight` が最大で 0 より大きいものを、1 日に 1 つ始めます。同点は定義の順、次に対象の ID が小さい順です。決定（`events.json`）の後に選ぶので、同じ資源は決定が先に使います。AI は自分からはやめません。

枠が空いていないグループと、費用を払えないプロジェクトは、対象を調べる前に飛ばします。`ai_weight` と `available` は対象ごとに毎日評価されるので、県が対象のプロジェクトを増やすと、県の数だけ計算が増えます。

## 7. 画面と文言

`projects.json` のあるシナリオだけ、次の入口が出ます。

- 上端のボタン: グループごとのタブ（進行中の数 / 枠）と、進行中・始められるものの一覧。
- 県パネルの行: その県と、県のあるステートを対象に、いま始められるものだけの一覧。
- 国家ビューの行: その国を対象に、いま始められるものだけの一覧。

行を押すと詳細が開き、「始める」「やめる」を選べます。やめる前に、戻る費用を確かめます。自国の完了と、対象を失ったことは通知に出ます。

詳細の「1日の進み」を押すと、`speed` の式が直接読む数値（`modifiers.json` の `stats`）の内訳が開きます。`display` のある数値だけが対象です。集計の中で読む数値と、`formulas` を経由して読む数値は出ません。`if` で読む数値は、選ばれなかった側のものも出ます。速さの理由を見せたいときは、`"speed": "state.stat.construction_speed"` のように数値をそのまま読んでください。

文言は `loc/<言語>.json` に書きます。

| キー | 中身 |
|---|---|
| `projects.title` | 上端のボタンと窓の名前（例: 「国の仕事」）。無ければ最初のグループの名前。スマホの幅では、混むとアイコンと数だけになる |
| `project_group.<id>` | グループの名前（タブ） |
| `project.<id>` | プロジェクトの名前 |
| `project.<id>.desc` | 説明（任意） |

## 8. 道具

- コンソール: `projects [TAG]`（枠・進行中・始められるもの）、`start_project <TAG> <id> [対象]`、`cancel_project <TAG> <id> [対象]`。対象は、ステートか県の番号、または相手国のタグです。対象のないものには書きません。
- リプレイ・`--cmd`: `{"kind":"start_project","realm":1,"project":"build_factory","target":{"state":3}}`。`target` は `{"state":3}`・`{"province":12}`・`{"realm":2}` のどれかで、対象のないものでは省略します。`cancel_project` も同じ形です。
- `gsg-mcp` の `list_projects`: 定義と、陣営ごとの枠・始められる対象。
- `gsg-cli observe`: 陣営ごとの完了の数 `projects_completed`（`projects.json` のあるシナリオだけ）。

## 9. セーブと決定論

- 進行中のもの（進みと始めた日）と完了した回数は、`state_hash`（`projects.json` があるときだけ足す節。`STATE_HASH_VERSION` は 7 のまま）とセーブ v12（`active_projects`・`project_done`。無ければ書かない）に入ります。v5〜v11 のセーブも読めます。
- 止まっているかどうかは保存せず、支配と所有から毎回求めます。
- 定義の書き順で変わるのは、`data_hash`、AI の同点の選び方、一覧の並びだけです。処理は id の昇順なので、対局結果・`state_hash`・セーブの進みは変わりません。
