# Milestone 7a-2 実装指示：首都陥落のデバフの修正

前提資料: [`docs/milestone7a_instructions.md`](milestone7a_instructions.md)（共通ルール）、[`docs/milestone5a_instructions.md`](milestone5a_instructions.md)（Step 4 の決定事項）、[`docs/architecture.md`](architecture.md)（「勝利点と臨時首都」）。
**M7a が完了してから着手します。** 行番号は `5fad23b` のもので、M7a の後はずれるため、名前で探してください。

**画面 1 行ルール**: 「自国の本来の首都を奪われると 90 日間全軍の戦闘力が下がる（奪還で解除）」

M7a と分けるのは、M7a が「対局結果を変えない」ことを確認の軸にしているのに対し、この修正は対局結果と `data_hash` を変えるためです。

## 不具合

首都陥落のデバフ `capital_lost`（攻撃・防御 −15%、90 日）は、設計では本来の首都の陥落で付きます。実際の条件は「首都の州タグ `capital` が付いた県を所有しているか」だけを見ています。州タグは県に固定されていて、国が滅んで県の所有者が変わっても残ります。

`assets/prototype` と `assets/japan_regions` の `data/events.json`（`on_province_controller_changed`）:

```text
付ける: province.tag.capital && province.owner == realm && province.controller != realm
外す:   province.tag.capital && province.owner == realm && province.controller == realm
```

| # | 起きる場面 | 今の動作 | 正しい動作 |
| :--- | :--- | :--- | :--- |
| 1 | A が B を滅ぼして B の首都を取り込んだ後、その県を C に占領される | A に `capital_lost` が付く | 付かない |
| 2 | A が自国の本来の首都を失っている間に、取り込んだ B の首都を取り返す | A の `capital_lost` が外れる | 外れない |
| 3 | A が自国の本来の首都を失っている間に、取り込んだ B の首都も奪われる | A の期限が 90 日に延びる | 延びない |

上の表は、コードとデータを読んで確かめたものです。対局での再現はしていないので、Step 1 で失敗するテストを先に書いて確かめてください。

## 範囲

| Step | 内容 | 適性 |
| :--- | :--- | :--- |
| 1 | 回帰テストを先に書き、不具合を再現する | Core |
| 2 | 式に `realm.capital` を足す | Core |
| 3 | 2 シナリオのデータを直し、v1.1 に上げる | データ |
| 4 | バランスを確かめ直し、文書を更新する | データ / 文書 |

### 対象外

- **首都の収入ボーナスは変えない。** 取り込んだ他国の首都からも入る今の動作は、大きな都市を取った利得としてそのまま残す。
- デバフの強さ（−15%）と期間（90 日）、臨時首都、「本来の首都は割譲できない」規則、AI の優先度。
- 遷都。M7e で扱う。
- バランスの再調整。基準を外れた場合の扱いは Step 4 に書く。

### 決定と提案

| 項目 | 扱い |
| :--- | :--- |
| M7a と分け、直後の小さな段階で直す。収入ボーナスは変えない。2 シナリオを v1.1 に上げる | 決定 |
| 式で本来の首都を判定できるようにし、データの条件を変える | 決定 |
| 式の名前 `realm.capital` と、県を返す形にすること | 提案 |

## 共通ルール

- `AGENTS.md` の基本ルールに従う。コミットと push はユーザーの承認を得てから行う。
- `assets/`（`0x412409b7a4d549b9`）と `assets/examples/fictional_continent`（`0xb1a464a88c0645b6`）の `data_hash` は変えない。
- `state_hash` の対象とセーブ形式の版は変えない。新しいクレートも足さない。

---

## Step 1: 回帰テスト

`crates/gsg-core/tests/integration_tests.rs` に、同梱の `assets/prototype` と `assets/japan_regions` をロードして確かめるテストを足します。テスト専用の JSON ではなく同梱のデータを使うのは、今回の不具合がデータの条件にあるためです。

1. **不具合 1**: B を滅ぼして B の本来の首都を A の所有にし、C に占領させる。A に `capital_lost` が付かない。
2. **不具合 2**: A の本来の首都を C に占領させて `capital_lost` を付けた後、取り込んだ B の首都を C に奪わせ、A が取り返す。A の `capital_lost` が残る。
3. **不具合 3**: 2 の途中で、B の首都を奪われる前後の `until_day` が変わらない。日を進めてから奪わせ、延長が検出できるようにする。
4. **正しい動作の維持**: 自国の本来の首都を奪われると 90 日の期限で付き、取り返すとすぐに外れる。

滅亡は、県の所有を直接書き換えず、AI の国の陸地をすべて占領して日次処理の降伏（`economy.rs` の `capitulate`）で起こしてください。占領は、宣戦した上で `SimCommand::SetController` で設定してかまいません。

### 完了条件

- 修正前のデータで 1〜3 が失敗し、4 が通ることを確かめ、報告に書く。
- 1〜3 のどれかが失敗しなければ、原因の理解が違っている。Step 2 に進まずに報告する。

---

## Step 2: 式 `realm.capital`（Core）

### 変更内容

1. `crates/gsg-core/src/script/mod.rs` の `Builtin` と `BUILTINS` に、国スコープの `capital`（型は `ValueType::Province`）を足す。式では `realm.capital == province` と書ける。
2. 値は次のように決める。
   - **その国の今の首都の県を返す。** 遷都のないシナリオでは本来の首都（`World::original_capital`）と同じ。
   - 占領されていても、臨時首都があっても変わらない。臨時首都は返さない。
   - 首都のない国、無所属、`rules.capital_tag` のないシナリオでは「なし」（`ProvinceId(0)`）を返す。評価エラーにはしない。
3. `World::capital(realm) -> Option<ProvinceId>` のような 1 つの関数を作り、式はそれを呼ぶ。M7e で遷都を入れるときは、この関数の中だけを変えれば、式とシナリオのデータは書き換えずに済む。

県側の `province.is_capital` にしないのは、「どこかの国の首都か」と「この国の首都か」を取り違えやすく、今回と同じ種類の不具合を招くためです。

### 互換性

- `events.json` は元の JSON から、`variables.json` は宣言から `data_hash` を計算しているので、組み込み値を足すだけでは `data_hash` は変わらない。テストで確かめる。
- 外部のシナリオが `realm.capital` という名前のカスタム変数か式を宣言していると、組み込みの値と重なる。既存の重複の検証でロードエラーになることを確かめる。

### テスト

- 本来の首都を返す。占領中も、臨時首都がある間も同じ値を返す。
- 首都のない国と `capital_tag` のないシナリオで「なし」になり、どの県とも等しくならない。
- 滅んだ国の首都を別の国が所有しても、所有した国の `realm.capital` は変わらない。
- 型の誤り（`realm.capital == realm` など）がロード時に検出される。

---

## Step 3: シナリオのデータ

### 変更内容

1. `assets/prototype/data/events.json` の 2 つの条件を次のように変える。

```text
付ける: realm.capital == province && province.owner == realm && province.controller != realm
外す:   realm.capital == province && province.owner == realm && province.controller == realm
```

2. `assets/prototype/data/scenario.json` の `display.version` を `1.1` にする。
3. `tools/make_japan_regions.py` が `display` に書くバージョンを `1.1` にし、スクリプトを実行する。`events.json` は `assets/prototype` からそのまま複製されるので、日本 8 地方の JSON を手で直さない。
4. M7a で作った「`display` と `data_hash` の組」のテストを、2 シナリオの新しい値に更新する。

`loc/`、`modifiers.json`、架空の大陸、`assets/` 直下は変更しません。

### 既存のセーブとリプレイ

- 2 シナリオの `data_hash` が変わるので、修正前のセーブとリプレイは読み込めなくなる。
- 変換処理は作らない。修正前の規則で進めた対局を途中から新しい規則に切り替えると、リプレイで再現できなくなる。
- 読み込もうとしたときに、今ある案内「このセーブは別のシナリオデータで作られたため読み込めません」が出て、対局中の状態が変わらないことを確かめる。
- 次のリリースノートに、日本 8 地方とシンプルモードの v1.0 のセーブが読めなくなることを書く。

### 完了条件

- Step 1 のテストが、データの変更後にすべて通る。
- `python tools/make_japan_regions.py --check` が終了コード 0。
- 変更した JSON の差分が、`events.json` の条件 2 か所と `display.version` だけである（2 シナリオとも）。

---

## Step 4: バランスの確認と文書

### 計測

修正前（M7a 完了時点）と修正後を、同じシードで比べます。

```sh
cargo build --release -p gsg-cli

# シンプルモード
python tools/balance_sweep.py --seeds 1..256
python tools/balance_sweep.py --seeds 1001..1256

# 日本 8 地方
cargo run --release -p gsg-cli -- observe --assets assets/japan_regions --seeds 1..256 --jobs 8 --max-win-share 280 --max-undecided 150 --max-errors 0
cargo run --release -p gsg-cli -- observe --assets assets/japan_regions --seeds 1001..1256 --jobs 8 --max-win-share 280 --max-undecided 150 --max-errors 0
cargo run --release -p gsg-cli -- observe --assets assets/japan_regions --seeds 1257..2000 --jobs 8 --max-win-share 280 --max-undecided 150 --max-errors 0
```

| シナリオ | 基準 | 修正前の記録 |
| :--- | :--- | :--- |
| シンプルモード | 各陣営の勝率 15〜35%、時間切れ 10% 未満、決着日数の中央値 400〜650 日 | 時間切れ 5.9% / 6.6%（`docs/balance_m5b.md`） |
| 日本 8 地方 | 最大勝率 28% 以下、時間切れ 15% 以下、エラー 0（終了コード 0） | 最大 23.0% / 23.4% / 23.0%、時間切れ 9.0% / 12.9% / 12.0%（`docs/balance_japan_regions.md`） |

- 修正前後で `end_state_hash` が変わった局の数も数える。この不具合が実際の対局にどのくらい影響していたかがわかる。
- 本州中央の陣営は修正前から勝率が 3.9〜6.5% と低い。最小勝率も修正前後で並べて報告する。
- **基準を外れたら、数値を調整せずに結果を報告する。** 調整するかどうかはユーザーが決める。

### 文書

- `docs/balance_m5b.md` と `docs/balance_japan_regions.md` に、修正の内容、新しい `data_hash`、計測結果を追記する。過去の結果は消さない。
- `docs/balance_m5a_step3.md` の「首都タグの州の所有者が支配を失ったら」の箇所に、条件を M7a-2 で変えたことを追記する。
- `docs/architecture.md` の「勝利点と臨時首都」に `realm.capital` の定義を足し、「M7 の段階と依存関係」の状態を更新する。
- `docs/handoff.md` の「現在地」に結果を書き、「次の作業」を M7b に進める。

---

## 検証

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p gsg-app -p gsg-core --target wasm32-unknown-unknown -- -D warnings
cargo run --release -p gsg-cli -- validate --assets assets/prototype
cargo run --release -p gsg-cli -- validate --assets assets/japan_regions
python tools/make_japan_regions.py --check
```

架空の大陸は、M7a と同じ手順で `observe --seeds 1..64 --jobs 4 --json` の出力が修正前と完全に一致することを確かめます。

## 報告に含めること

- 修正前のデータで失敗したテストと、修正後の結果。
- 2 シナリオの新旧の `data_hash` と、変わっていない 2 アセットの `data_hash`。
- 勝率・時間切れ・決着日数の修正前後の表と、結果が変わった局の数。
- 変更したファイル、指示から変えた点、確認できなかった項目。
