# Milestone 7c-1 実装指示：県・ステート・相手国への効果

前提資料: [`docs/architecture.md`](architecture.md)（「ゲームの方針とエンジンの方針の分離」「M7 の段階と依存関係」）、[`docs/m4b2_reference.md`](m4b2_reference.md)（効果の書き方）、[`AGENTS.md`](../AGENTS.md)。
`feature/m7b-diplomacy-map`（`f9de606`）のコードに照らした指示です。行番号は書かないので、名前で探してください。着手前に影響調査で「現状」の記述を確かめ、違っていれば実装する前に報告してください。

**画面に見える変化**: ない。エンジンの部品だけを足し、同梱のシナリオのデータは変えない。

## 目的

イベント・決定・`on_actions` の効果は、今は実行した陣営（`realm`）だけに働きます。「日本・本格」では、県やステートの値を変える、相手国に何かを渡す、条件に合う県やステートを選んで効果を掛ける、の 3 つが要ります。M7c-1 で、これをデータだけで書けるようにします。

**完了の目安**: 次の 3 つを Rust の変更なしにデータだけで書け、テストで動きを確かめられる。

1. 県の人口（県のカスタム変数）を毎月増やす。
2. 相手国に資源を渡す。
3. VP が最大のステートを選び、そのステートに効果を掛ける。

## 現状

- 効果（`scripted.rs` の `Effect`）は、どれも束縛された陣営 `realm` に働く。効果の中で `realm` を別の国に変える方法はない。
- `set_variable` が書けるのは `realm` と `global` スコープの変数だけ。`province` と `state` スコープの変数は `variables.json` で宣言でき、`World::variables` に保存され、`state_hash` とセーブにも入るが、効果からは書けない（`SimCommand::SetVariable` だけが書ける）。
- 式の集計（`sum`・`count`・`any`・`all`・`reduce`）で対象を数えることはできるが、効果を掛ける対象を選ぶことはできない。
- 集計の中で `realms` を回すと `realm` が要素に束縛し直されるので、効果を始めた陣営を参照できない。
- 効果から呼べる `SimCommand` は `declare_war` と `make_peace` だけ。
- `on_actions` は `on_startup`・`on_monthly`・`on_war_declared`・`on_province_controller_changed`・`on_realm_eliminated`・`on_province_owner_changed` の 6 つ。講和の成立はない。`WarEnded` は講和のほかに、`SetParent`・`Annex`・降伏による自動終了でも出るので、講和だけを見分けられない。

## 範囲

| Step | 内容 | 適性 |
| :--- | :--- | :--- |
| 1 | 式の束縛名 `root` と `other` | Core |
| 2 | 対象を変える効果 `with`・`every`・`best` | Core |
| 3 | 県とステートの変数への書き込み、`state.victory_points` | Core |
| 4 | 既存の `SimCommand` を呼ぶ効果 | Core |
| 5 | 講和の成立のフック `on_peace` | Core |
| 6 | 完了の目安の 3 例のテストと文書 | Core / 文書 |

### 対象外

- **数値と修正値**: M7c-2 で扱う。シナリオが宣言する数値、式で決まる修正値の強さ、ステートと県への修正値、合成後の値の読み出し、条件つきの修正値、変数の毎日の自動変化。
- **「仕事の完了」と「遷都」のフック**: 仕事は M7d、遷都は M7e で作る機能なので、今は発火する場所がない。それぞれの段階で足す。
- 乱数で対象を選ぶ効果。必要になったら `SimRng` で足す。
- 部隊を対象に回す効果（`every` の `units`）。効果の途中で部隊が増減するため、扱いを決めてから足す。
- 部隊を動かす・解散する・兵力を変える `SimCommand`（`MoveUnit`・`StopUnit`・`DisbandUnit`・`SetStrength`）、`RecruitUnit`、`SetRealmAi`、`ExecuteDecision`・`ChooseEventOption`・`RespondPeace`・`RespondAlliance`。部隊の対象選びがない、プレイヤーの操作の切り替え、決定やイベントの入れ子、提案への返事になるため。
- 同梱シナリオのデータ、GUI、`gsg-mcp` の変更。

### 決定と提案

| 項目 | 扱い |
| :--- | :--- |
| M7c を M7c-1（効果）と M7c-2（数値と修正値）に分け、M7c-1 から始める | 決定（2026-12-22） |
| 対象の選び方は「条件に合うものすべて」と「式の値が最大のもの 1 つ（同点は ID が最小）」の 2 種類 | 決定（2026-12-22） |
| 効果の名前（`with`・`every`・`best`、`SimCommand` ごとの効果名、`on_peace`）、束縛名 `root`・`other` | 提案 |
| 対象は効果を実行する前に決める（実行中の変化で対象が増減しない） | 提案 |
| 講和を見分けるために `WorldEvent::PeaceConcluded` を足す | 提案 |
| 1 回の効果の実行で扱う対象と効果の数の上限（`MAX_EFFECT_OPS`） | 提案 |

## 共通ルール

- `AGENTS.md` の基本ルールに従う。コミットと push はユーザーの承認を得てから行う。
- 次の `data_hash` を変えない。新しい効果やフックを使わないシナリオでは、`events.json` の正規の並び（`data_hash` に入る JSON）が変わらないようにする（新しい欄は空なら書かない）。

| アセット | `data_hash` |
| :--- | :--- |
| `assets/` | `0x412409b7a4d549b9` |
| `assets/examples/fictional_continent` | `0xb1a464a88c0645b6` |
| `assets/prototype` | `0x3586c1c8eed151c5` |
| `assets/japan_regions` | `0x84496a68bf4c1941` |

- `state_hash` の対象とセーブ形式の版（v10）は変えない。県とステートの変数は既に `state_hash` とセーブに入っている。新しい動的状態は足さない。
- 部品を使わないシナリオでは、計算も RAM も増やさない。
- 決定論: 計算は `Fixed` だけ。対象は ID の昇順に回す。
- 新しいクレートを足さない。
- コミットは Step ごとに分けてよい。

## 着手前: 比較用の結果を取る

変更前のコミットで、同梱 3 シナリオのシード `1..64` の `observe --json` を保存しておく（M7a の指示書と同じ手順）。

---

## Step 1: 束縛名 `root` と `other`（Core）

`events.json` の式で使える束縛名を 2 つ足す。

| 名前 | 型 | 中身 | 使える場所 |
| :--- | :--- | :--- | :--- |
| `root` | realm | 効果の列を始めた陣営（決定を実行した陣営、イベントを受けた陣営、`on_actions` の陣営）。`with` や集計で `realm` が変わっても変わらない | `events.json` のすべての式 |
| `other` | realm | 戦争・講和の相手 | `on_war_declared` と `on_peace` の効果の中 |

- `Bindings` に `root` と `other` を足す。`Bindings::realm(r)` は `root` も `r` にする（`realm` だけを束縛した評価では `root == realm`）。
- 型付け（`compile.rs`）は、束縛されていない場所で使うとロードエラーにする。
- `this` の決め方（unit → province → state → realm の順で最も具体的なもの）は変えない。
- 既存の名前と衝突しない（式の先頭の名前で、カスタム変数の名前は「スコープ.フィールド」の形のため）。

## Step 2: 対象を変える効果（Core）

```json
{ "effect": "with", "realm": "<realm の式>", "province": "<province の式>", "state": "<state の式>",
  "effects": [ ... ] }
{ "effect": "every", "over": "provinces", "limit": "<bool の式>", "effects": [ ... ] }
{ "effect": "best", "over": "states", "limit": "<bool の式>", "score": "<fixed の式>", "effects": [ ... ] }
```

- **`with`**: `realm`・`province`・`state` のうち書いたものを、その式の値に束縛し直して `effects` を実行する。1 つ以上が必要。式は外側の束縛で評価する。値が `none`（ID 0）か存在しない実体なら、その `with` は失敗（`ScriptEffectFailed`）。
- **`every`**: `over`（`realms`・`provinces`・`states`）の要素のうち `limit`（省略時は真）を満たすものすべてについて、要素を束縛して `effects` を実行する。
- **`best`**: `limit` を満たす要素のうち `score` が最大のもの 1 つを束縛して `effects` を実行する。同点なら ID が最小のもの。満たす要素がなければ何もしない（失敗ではない）。
- 要素の集合は式の集計と同じ（`realms` は脱落した国を含む。`provinces` は海を含む）。`limit` で絞る。
- **対象は先に決める**: `limit` と `score` をすべての要素について評価してから、ID の昇順に `effects` を実行する。実行中の変化で対象は増減しない。
- 要素の `limit`・`score` の評価に失敗したら、その `every`・`best` 全体を失敗にする（一部だけ実行しない）。
- `with`・`every`・`best` は `if`・`call` と同じく入れ子の深さ（`MAX_EFFECT_DEPTH`）に数える。
- 1 回の実行（決定 1 回、イベントの選択肢 1 回、`on_actions` の陣営 1 つ）で、調べた要素と実行した効果の合計が `MAX_EFFECT_OPS`（200,000）を超えたら、そこで打ち切って失敗を 1 回だけ出す。1 万県の地図で全県を 2 回回して数個の効果を掛けても届かない値。
- `scripted_effects` は今までどおり `realm` と `root` だけを束縛して型付けする。県やステートを使う効果は呼び出し側に書く。

## Step 3: 県とステートの変数への書き込み（Core）

- `set_variable` で `province` と `state` スコープの変数を書けるようにする。書く先は、その時点で束縛されている県・ステート。束縛されていない場所で使うとロードエラー（例: `every` の外の決定の効果で `province.population` を書く）。
- `realm` スコープの変数の書く先は、束縛し直した後の `realm`（`with` の中なら相手国）。
- 組み込みの値 `state.victory_points`（ステートに属する県の VP の合計）を足す。「VP が最大のステート」を、全県を回す集計なしで書けるようにするため。

## Step 4: 既存の `SimCommand` を呼ぶ効果（Core）

それぞれ対応する `SimCommand` を作り、`apply_command_without_on_actions` で適用する（`on_actions` は今までどおり呼び出し元がまとめて走らせる）。検証で拒否されたら、その効果だけが失敗する。省略できる欄は束縛から取る。

| 効果 | `SimCommand` | 欄 |
| :--- | :--- | :--- |
| `set_state_owner` | `SetOwner` | `state`（省略時は束縛中のステート）、`owner`（省略時は `realm`） |
| `set_province_controller` | `SetController` | `province`（省略時は束縛中の県）、`controller`（省略時は `realm`） |
| `annex` | `Annex` | `target`（`realm` が併合する） |
| `set_parent` | `SetParent` | `parent`（`none` で独立） |
| `propose_peace` | `ProposePeace` | `target`、`terms`（省略時 `white`） |
| `form_alliance` | `FormAlliance` | `target` |
| `propose_alliance` | `ProposeAlliance` | `target` |
| `break_alliance` | `BreakAlliance` | `target` |
| `join_coalition` | `JoinCoalition` | `target` |
| `leave_coalition` | `LeaveCoalition` | `target` |

`declare_war`・`make_peace`・`spawn_units`・`set_variable` は今のまま。`form_alliance` は `SimCommand` と同じく受諾判定を飛ばす（シナリオの筋書きで同盟を結ばせる用途）。

## Step 5: 講和の成立のフック（Core）

- `cmd_make_peace` が成功したとき、イベント列の最後に `WorldEvent::PeaceConcluded { a, b, terms }`（`a < b` の最上位陣営）を足す。割譲・占領の返還・追放の後なので、フックからは講和後の領土が見える。`ProposePeace` の受諾と効果の `make_peace` も `cmd_make_peace` を通るので同じく出る。`SetParent`・`Annex`・降伏による自動終了では出さない。
- `on_actions` に `on_peace` を足す。`PeaceConcluded` の `a` → `b` の順に、それぞれ `realm` を束縛し、`other` に相手を束縛して走らせる。
- `on_war_declared` にも `other` を束縛する（相手国に効果を掛けられるように）。
- `gsg-cli run` のイベント集計に `PeaceConcluded` が加わる（講和が起きた対局だけ）。対局結果と `state_hash` は変わらない。

## Step 6: テストと文書

### テスト

テスト専用の小さなシナリオ（既存の `test_support` の流儀）で、少なくとも次を確かめる。

1. **完了の目安 1**: `province.population` を宣言し、`on_monthly` で `every provinces`（自国の陸の県）に `set_variable` を掛けると、月初に自国の県だけが増える。
2. **完了の目安 2**: 決定で `add_resource` を自国に −、`with realm` で相手国に + を掛けると、資源が移る。
3. **完了の目安 3**: `best states`（自国のステート、`score` は `state.victory_points`）で、VP が最大のステートだけに効果が掛かる。同点なら ID が最小のもの。
4. `every` の対象は先に決まる（効果の中で `limit` の結果が変わっても、対象は増減しない）。
5. `root` が `with` と集計の中でも効果を始めた陣営を指す。束縛されていない場所の `root`・`other`・`province` はロードエラー。
6. `SimCommand` を呼ぶ効果が、`SimCommand` と同じ結果になり、拒否されたら失敗のイベントだけが出る。
7. `on_peace` が講和で 1 回ずつ（`a` → `b`）走り、`other` が相手になる。`SetParent`・降伏の自動終了では走らない。
8. `MAX_EFFECT_OPS` を超えると打ち切り、失敗が 1 回だけ出る。
9. 新しい効果を使ったシナリオのセーブ → ロードの続きと、リプレイが一致する。

### 文書

- `docs/m4b2_reference.md` に新しい効果、束縛名、`on_peace` を書き足す。
- `scripted.rs` のモジュール説明を更新する。
- `docs/architecture.md` のロードマップと `docs/handoff.md` に M7c-1 の結果を書く。

## 検証

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p gsg-app -p gsg-core --target wasm32-unknown-unknown -- -D warnings
cargo run --release -p gsg-cli -- validate --assets <同梱 4 アセット>
cargo run --release -p gsg-cli -- observe --assets <同梱 3 シナリオ> --seeds 1..64 --jobs 4 --json > ...
```

`observe --json` が 3 シナリオとも変更前とバイト単位で一致し、4 アセットの `data_hash` が変わらなければ合格。

## 報告に含めること

- 影響調査で「現状」と違っていた点と、指示から変えた点。
- 変更したファイル、テストの件数、`data_hash`、`observe` の比較結果。
- データの書き方の例（完了の目安の 3 つ）。
- 確認できなかった項目。
