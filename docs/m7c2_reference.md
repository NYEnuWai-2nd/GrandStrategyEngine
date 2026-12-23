# 数値と修正値の書き方（M7c-2）

シナリオのデータだけで、数値を宣言し、修正値で上下させ、その理由を画面に出す方法です。実装は `gsg_core::stats` と `gsg_core::modifiers`、式の文法は [`m4b1_reference.md`](m4b1_reference.md)、効果は [`m4b2_reference.md`](m4b2_reference.md) を参照してください。

## 1. 例: 厭戦度に応じて建設速度が下がる

`data/variables.json`:

```json
{ "variables": [
    { "name": "realm.war_weariness", "type": "fixed", "min": 0, "max": 100,
      "daily": "if(realm.war_count > 0, 0.5, -0.2)" } ] }
```

`data/modifiers.json`:

```json
{ "stats": [
    { "id": "construction_speed", "scope": "state", "side": "owner", "base": 1, "min": 0.1, "max": 3,
      "display": { "good": "up", "unit": "percent", "decimals": 0 } } ],
  "modifiers": [
    { "id": "war_exhausted", "when": "realm.war_weariness >= 20",
      "effects": [ { "target": "stat.construction_speed",
                     "mult": "-(realm.war_weariness - 10) / 100" } ] } ] }
```

`loc/ja.json`:

```json
{ "stat.construction_speed": "建設速度",
  "modifier.war_exhausted": "厭戦",
  "modifier.war_exhausted.desc": "長引く戦争で働き手が減り、建設が進みません。" }
```

戦争が 50 日続くと厭戦度は 25 になり、その国のステートの建設速度は 85% になります。県パネルの「数値」→「建設速度」の内訳に「厭戦 -15%」が出て、押すと理由の文が開きます。ほかの式からは `state.stat.construction_speed` で読めます。

動くデータの全体は `crates/gsg-app/testdata/stats_demo/` にあります（試作シナリオに重ねて使う試験用のデータ）。

## 2. 数値の宣言 `stats`

| 欄 | 既定 | 意味 |
| :--- | :--- | :--- |
| `id` | 必須 | 英小文字の id。スコープが違っても重複は不可 |
| `scope` | 必須 | `realm`・`state`・`province` |
| `side` | `owner` | ステートと県の数値に、どの国の修正値を足すか（`owner` = 所有国、`controller` = 支配国）。`realm` には書けない |
| `base` | 必須 | 基礎値。数か式（`fixed` 型）。式では `scope` の実体が束縛される |
| `min` / `max` | なし | 合成した後の下限と上限 |
| `name` | `stat.<id>` | 表示名のキー。`<name>.desc` に説明を書くと、内訳カードに出る |
| `display` | なし | 画面での見せ方。書かない数値は開発者モードだけに出る |

`display` は `good`（`up` 既定 / `down` / `none`。増えると有利か）、`unit`（`number` 既定 / `percent` / `per_day`）、`decimals`（0〜3、既定 1）です。`percent` では 100 倍して表示し、加算の寄与は `+10pt`、乗算の寄与は `+10%` と書き分けます。

値は `clamp((base + add の合計) × max(0, 1 + mult の合計), min, max)` です。

- 式からは `realm.stat.<id>`・`state.stat.<id>`・`province.stat.<id>` で読む。
- 値を持つのは、脱落していない陣営、ID 1 以上のステート、陸の県。それ以外では 0。
- ステートの支配国（`state.controller`）は、陸の県を最も多く支配する国。同数なら所有国、それも違えば ID が最小の国。

## 3. 修正値

| 欄 | 既定 | 意味 |
| :--- | :--- | :--- |
| `scope` | `realm` | 付ける先（`realm`・`state`・`province`） |
| `when` | なし | 条件（`bool` 型の式）。書くと、条件を満たす `scope` の実体すべてに自動で効く |
| `effects[].target` | 必須 | `stat.<id>` か、組み込みの 6 種 |
| `effects[].add` / `mult` | どちらか 1 つ | 強さ。数か式（`fixed` 型） |

`modifier.<id>.desc` に理由の文を書くと、内訳から修正値を開いたときに出ます。

### どこに効くか

広いほうから狭いほう（陣営 → ステート → 県）にだけ効きます。

| 対象 | 陣営の修正値 | ステートの修正値 | 県の修正値 |
| :--- | :--- | :--- | :--- |
| `scope: realm` の数値 | その陣営 | 不可 | 不可 |
| `scope: state` の数値 | `side` の国 | そのステート | 不可 |
| `scope: province` の数値 | `side` の国 | その県のステート | その県 |
| `resource_income` | 陣営の合計 | そのステートの県の産出 | その県の産出 |
| `unit_defense` | その陣営の部隊 | 不可 | その県にいる部隊すべて |
| `unit_attack`・`unit_speed`・`recruit_cost`・`reinforce_rate` | その陣営 | 不可 | 不可 |

書けない組み合わせはロードエラーです。国の数値にステートの値を足すときは、`base` に `sum(states, if(state.owner == realm, state.stat.x, 0))` と書きます。

- **県の産出**: `province_daily_income` と `production` に、県とステートの修正値を合成してから支配国の収入に入れる。ステートの `add` は陸の県の数で割って配り（端数は ID の小さい県から）、県の産出は 0 より小さくならない。
- **県の防御**: 所有国・支配国を問わず、その県にいる部隊に効く。攻撃側の部隊は攻め込む前の県にいるので効かない。AI の必要兵力と攻撃の見通しにも入る。

### 付け方

| 方法 | 使える `scope` | 補足 |
| :--- | :--- | :--- |
| `when` | すべて | 付け外しの効果は要らない。`add_modifier`・`remove_modifier`・`province_tags` に書くとロードエラー |
| 効果 `add_modifier` / `remove_modifier` | すべて | ステートと県の修正値は、束縛中のステート・県に付く（`every`・`best`・`with` の中で書く）。`days` で期限を付けられる |
| `province_tags` | `realm`・`province` | 陣営の修正値はその県の支配国に、県の修正値はその県に効く |

付いているか・効いているかは `realm.has_modifier.<id>`・`state.has_modifier.<id>`・`province.has_modifier.<id>` で分かります（タグによるものは含まない）。付いている間だけ条件を見たいときは、`when` ではなく強さの式に `if(条件, 値, 0)` と書きます。

```json
{ "effect": "every", "over": "provinces", "limit": "province.owner == realm and province.victory_points > 0",
  "effects": [ { "effect": "add_modifier", "id": "fortified", "days": 90 } ] }
```

`scripted_effects` の中には、呼び出し側で束縛した県やステートは渡りません。中でステートや県の修正値を付けるときは、中に `every`・`best`・`with` を書いて束縛します。書かないとロードエラーです。陣営の修正値は、呼び出したときの陣営に付きます。

施設（M7d-2）の効果も、ステートと県の修正値と同じ範囲に、同じ計算で効きます。付け外しの代わりに施設のレベルで強さが決まります。書き方は [`m7d2_reference.md`](m7d2_reference.md) です。

ステートと県への付け外しは `PlaceModifierAdded`・`PlaceModifierRemoved` を出します。`when` の変化ではイベントを出しません。

## 4. 変数の毎日の自動変化 `daily`

`variables.json` の `fixed` 型の変数に、1 日の変化の式を書きます。

- 足した後の値は `min`・`max` で止まる。
- すべての変化を先に評価してから書き込む。変数どうしの順番で結果は変わらない。
- `access: "readonly"` の変数にも書ける。効果からは書けず、エンジンだけが動かす値になる。

## 5. 評価の時刻

日次処理の最初に、期限切れ → `daily` → 基礎値・条件・強さ、の順に 1 回だけ評価し、次の日まで保持します。

- 決定やイベントが日中に変数を変えても、式で決まる値が変わるのは次の日。
- 県のタグや臨時首都で付く陣営の修正値も、強さが式なら、県を取った日（臨時首都ができた日）には効かず、次の日の評価から効く。強さが定数なら、その場で効く。
- 定数の修正値は、付いた瞬間に効く。`add_modifier` で付けた修正値の式も、その場で評価する。
- ロードの直後にも評価する。`on_startup` があれば、その後にもう 1 回評価する。
- 数値・修正値・`formulas` は、参照される側から順に評価する。書いた順番は関係しない。循環はロードエラーになり、`realm.stat.a -> modifier m -> realm.stat.a` の形で経路を出す。
- `daily` の式から読む数値は前の日の評価の値なので、循環にはならない。
- `variables.json` の初期値（`initial`）の式からも数値を読める。ほかの初期値を入れた後の値を使い、書いた順番は関係しない。数値を通して互いの初期値を読み合うとロードエラーになる。
- 評価に失敗したら、条件は偽、強さと基礎値は 0、`daily` はその実体だけ変化なし。数値・修正値・変数 1 つにつき 1 日 1 件だけ `ScriptEffectFailed` と診断に残る。

保持した値はセーブ（v11）と `state_hash` に入ります。どちらも、ステートと県の修正値か、評価する式を使うシナリオだけに出ます。

## 6. 画面

- 県パネルの「数値」の行から、支配国・ステート・県の数値の一覧が開く。行を押すと内訳、寄与を押すと修正値の理由へ進む。
- 内訳の寄与の 2 行目に、付いている先（陣営・ステート・県）と、出どころ（条件・県のタグ・残り日数）が出る。
- 開発者モードでは、`display` のない数値と、`base`・`when`・強さの式も出る。
- ステートと県の修正値の付け外しは、一度に多数起きうるので通知しない（開発者モードのログには出る）。
