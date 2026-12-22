# Milestone 7a 実装指示：土台の修正とシナリオの表示名

前提資料: [`docs/architecture.md`](architecture.md)（「ゲームの方針とエンジンの方針の分離」「M7 の段階と依存関係」）、[`AGENTS.md`](../AGENTS.md)、[`docs/scenario_quickstart.md`](scenario_quickstart.md)。
`5fad23b` のコードに照らした指示です。行番号は同コミットのもので、着手時にずれていれば名前で探してください。着手前に影響調査で「現状」の記述を確かめ、違っていれば実装する前に報告してください。

**画面に見える変化**: シナリオ名の横か下に「手軽」「v1.0」が付く。対局の結果は変わらない。

> **レビュー後の変更（2026-12-22）**: 次の 2 点は、この指示書の記述ではなく現在の実装が正しい。
> - **「シンプルモード」の改称は取りやめた。** 正式な表示名は「シンプルモード」/「Simple Mode」のままとし、幅の狭い切替ボタン用の `scenario.short_name` だけを「シンプル」/「Simple」にする。README・`index.html`・メニュー・結果共有カードは正式名で書く。
> - **`display` で必須なのは `name` だけ。** `version` と `category` は任意で、`version` は `X.Y` のほか `X.Y.Z` も書ける。書式と表示の規則は [`docs/scenario_quickstart.md`](scenario_quickstart.md)。

## 範囲

| Step | 内容 | 適性 | 依存 |
| :--- | :--- | :--- | :--- |
| 1 | 方針の文書の修正 | 文書 | なし |
| 2 | イベント判定の集計を 1 日 1 回にする | Core | なし |
| 3 | 必須データの未知キーをロードエラーにする | Core | なし |
| 4 | シナリオの表示名・バージョン・区分をデータから読む | Core + GUI | **Step 3 の後** |

### 対象外

- M7b 以降: 外交マップ、県・ステート・相手国への効果、日数のかかる仕事、施設、「日本・本格」のデータ、領有の単位、戦争の種類。
- 対局結果が変わる変更すべて（ルール、バランス、AI）。架空の大陸の勝率の偏りも直さない。
- 首都陥落のデバフの不具合。対局結果と `data_hash` が変わるので、直後の M7a-2（[`milestone7a2_instructions.md`](milestone7a2_instructions.md)）で直す。
- `data_hash` の計算方法の変更、セーブ形式の版上げ、新しいクレートの追加。
- 脱落判定と経路探索の通行判定の高速化。試作では実時間が変わらなかった。
- Web 版で選んだシナリオだけを読み込む改修、再生中の描画回数の上限。

### 決定と提案

| 項目 | 扱い |
| :--- | :--- |
| Step 2 と Step 3 を最初に直す | 決定 |
| 今までのシナリオを残し、表示名にシナリオごとのバージョンを付ける | 決定 |
| 表示名・番号・区分の具体的な値（Step 4 の表）、区分の英語名 | 提案。変更の指示があればデータだけを直す |
| `display` という欄の構造、画面での置き場所、`scenario.short_name` | 提案。影響調査でより小さい変更が見つかれば、報告した上で変えてよい |

## 共通ルール

- `AGENTS.md` の基本ルールと UI ブラックリストに従う。コミットと push はユーザーの承認を得てから行う。
- 次の `data_hash` を変えない。`assets/prototype` の値はテストで固定されていないので、着手時に記録する。

| アセット | `data_hash` | 今の固定場所 |
| :--- | :--- | :--- |
| `assets/` | `0x412409b7a4d549b9` | `cession_tests.rs`、`integration_tests.rs`、`flow_tests.rs` |
| `assets/examples/fictional_continent` | `0xb1a464a88c0645b6` | `cession_tests.rs`、`flow_tests.rs` |
| `assets/japan_regions` | `0x1972eceb8378d5cf` | 文書だけ（`docs/balance_japan_regions.md`） |
| `assets/prototype` | 着手時に記録 | なし |

- `assets/` 直下のデータ（回帰テスト用のベースライン）は編集しない。
- `state_hash` とセーブ形式（v10）も変えない。
- コミットは Step ごとに分ける。
- **Step 3 と Step 4 は同じ push に含める。** `main` への push で Web 版が更新されるため、Step 3 だけを先に公開すると、ブラウザに残った Step 3 時点の wasm が Step 4 の `scenario.json` を読み、`display` を未知のキーとして拒否して起動に失敗することがある。

## 着手前: 比較用の結果を取る

Step 2〜4 のどこかで対局結果が変わっていないかを、変更前の出力と比べて確かめます。

```sh
git worktree add ../gse-base 5fad23b
cd ../gse-base
cargo run --release -p gsg-cli -- observe --assets assets/prototype --seeds 1..64 --jobs 4 --json > ../base_prototype.json
cargo run --release -p gsg-cli -- observe --assets assets/japan_regions --seeds 1..64 --jobs 4 --json > ../base_regions.json
cargo run --release -p gsg-cli -- observe --assets assets/examples/fictional_continent --seeds 1..64 --jobs 4 --json > ../base_fictional.json
```

`--timing` は付けません（実行時間が入ると出力が一致しなくなる）。`main` が `5fad23b` より進んでいれば、着手時点のコミットを基準にします。

---

## Step 1: 方針の文書の修正

`policy_docs.patch` を適用します。すでに適用済みなら、下の確認だけを行ってください。

```sh
git apply --check policy_docs.patch
git apply policy_docs.patch
```

変更するのは `AGENTS.md`、`docs/architecture.md`、`docs/handoff.md`、`docs/plan_longterm_and_m5_carbon.md`、`docs/plan_m5_and_beyond_draft.md` の 5 つで、本書と次の段階の指示書 `docs/milestone7a2_instructions.md` も追加されます。

### 完了条件

- 「画面上で 1 行で説明できる」「1 局 10〜15 分」が、日本シナリオの基準として書かれている。
- `docs/architecture.md` に M7a〜M7e の範囲と依存関係がある。
- 追加したリンクの参照先が存在する。

---

## Step 2: イベント判定の集計（Core）

### 現状

- `World::run_scripted`（`crates/gsg-core/src/scripted.rs:1643`）は、毎日、最上位の国 × イベントの数だけ `trigger` を評価する。
- 式の `realm.land_count`・`realm.unit_count`・`realm.strength`（`crates/gsg-core/src/script/eval.rs:482`・`:529`・`:525`）は、参照されるたびに全県または全部隊を走査する。
- そのため、イベント数 × 国数 × 県数に比例して時間が増える。

### 変更内容

1. `script/eval.rs` に、国ごとの集計を持つ `pub(crate) struct RealmCounts` を作る。
   - 県の数: `World::controlled_land_counts()`（`economy.rs:156`）をそのまま使う。
   - 部隊の数と兵力の合計: `World::units` を 1 回走査し、`u.owner` ごとに集計する。兵力は今の式と同じ順（部隊の並び順）に `Fixed` で足す。
   - どれも、属国を含めない**直接の**支配・所有で数える。今の 3 つの式と同じ定義にする。
2. `Evaluator` に `counts: Option<&'a OnceCell<RealmCounts>>` を足す。`None` なら今までどおり走査し、`Some` なら最初に参照されたときに 1 回だけ集計して使い回す。式で定義した値（`formula`）の中からの参照にも同じ集計が効く。
3. `run_scripted` の「1. 発火」のループの直前で、空の `OnceCell` をローカル変数として作り、`trigger` の評価にだけ渡す。
4. 「2. 解決」「3. AI の決定」、`on_actions`、GUI、CLI、MCP の評価には渡さない。

`World` のフィールドには持たせないでください。集計が有効なのは「1. 発火」の間だけで、フィールドに置くと、状態が変わった後に古い値を参照する不具合が入りやすくなります。「1. 発火」の間に変わるのは保留中のイベント、発火の記録、乱数、診断、イベント列だけで、県の支配と部隊は変わりません。影響調査でこの前提を確かめてください。

遅延評価にするのは、3 つの式を使わないイベントだけのシナリオや、イベントのないシナリオで、集計の時間もメモリも増やさないためです。

### 対象外

`realm.side_land_count`、`realm.free_land_count`、`sum` / `count` などの集計関数、イベントの判定間隔の指定、AI の決定の評価。

### テスト

- 陸地も部隊もない国、属国、陸地はあるが部隊のない国を含むワールドで、3 つの式の値が集計の有無で一致する。
- 3 つの式を `data/variables.json` の `formulas` 経由で参照しても一致する。
- 3 つの式を使わない `trigger` だけを評価したとき、`OnceCell` が空のままである。
- 既存のイベントのテストが無修正で通る。

### 完了条件

- 「検証」の比較で、3 シナリオの `observe` の JSON が変更前と完全に一致する。
- 約 3,000 県・60 国・イベント 1,000 件・365 日の合成データで、実行時間が変更前の 3 分の 1 以下になる。`trigger` には 3 つの式を使い、常に偽になる条件にする。合成データと生成スクリプトはリポジトリに入れない（地図の条件は `docs/stress_test_large_map.md` の 2.1 を参考にする）。
- イベントが 2 件の `assets/japan_regions` で、`observe --seeds 1..256 --timing` の時間が悪化しない（同じ環境で 3 回測った中央値の差が 5% 以内）。

参考値: 集計を `World` のフィールドに持たせた試作では、3,000 県・60 国・1,000 件・365 日が 12.3 秒から 2.2 秒、10,032 県・80 国・1,000 件・60 日が 9.4 秒から 0.72 秒になり、最終状態のハッシュも一致しました。本書の方式（ローカル変数と遅延評価）は未計測です。

---

## Step 3: 必須データの未知キーの拒否（Core）

### 現状

任意のデータファイルの多くは `#[serde(deny_unknown_fields)]` で綴り間違いを検出しますが、次の 8 か所には付いていません。`terrain` を `terain` と書いても、`gsg-cli validate` は警告 0 件で成功します。

| 構造体 | 場所 | 対象のデータ |
| :--- | :--- | :--- |
| `RealmDef` | `loader.rs:133` | `realms.json`（旧名 `countries.json` も同じ） |
| `StateDef` | `loader.rs:153` | `states.json` |
| `ProvincesFile` | `loader.rs:161` | `provinces.json` の直下 |
| `ProvinceDef` | `loader.rs:171` | `provinces.json` の `provinces[]` |
| `Labels` | `scenario.rs:489` | `scenario.json` の `labels` |
| `ScenarioFile` | `scenario.rs:551` | `scenario.json` の直下 |
| `CalendarFile` | `scenario.rs:563` | `scenario.json` の `calendar` |
| `AdjacencyEntry` | `adjacency.rs:75` | `adjacencies.json` の各要素 |

### 変更内容

1. 8 か所に `deny_unknown_fields` を付ける。`#[serde(default)]` がある構造体は `#[serde(default, deny_unknown_fields)]` にする。
2. エラーは既存の `LoadError::Json`（ファイル名、行、列、serde のメッセージ）で報告する。新しいエラーの種類は作らない。
3. `docs/scenario_quickstart.md` の「大半の JSON 構造体は」と冒頭の英語の要約を、必須ファイルを含めた実際の範囲に合わせて直す。例外（`loc/*.json` は未知のキーを許す、`sfx.json` は無視してコンソールに出す）も書く。

`scenario.json` の `start` は対象に含めません。`year`・`month`・`day`・`hour` がすべて必須で、綴りを間違えると今でもエラーになるためです。

### 互換性

- `5fad23b` の同梱 4 アセットと `gsg-mapgen` の出力に、未知のキーはない。
- 外部で作られたシナリオが `_comment` などの独自のキーを必須ファイルに書いていると、この変更の後は読み込めなくなる。`docs/scenario_quickstart.md` に、JSON に注釈用のキーは書けないことを明記する。

### テスト

- 8 か所それぞれについて、任意項目の綴り間違いを 1 つ入れたデータがロードエラーになり、メッセージにファイル名と間違えたキー名が入る。例: `stokpile`、`terain`、`wrapx`、`provnce`（`labels`）、`month_name`、`cost_multipler`。`states.json` には任意項目がないので、余分なキーを足して確かめる。
- 同梱 4 アセットがエラーなくロードでき、`data_hash` が変わらない。
- `gsg-cli validate` が、綴り間違いのあるデータで終了コード 1 を返す（`crates/gsg-cli/tests/cli_validate.rs`）。

### 完了条件

- 上のテストと既存の全テストが通る。`AdjacencyEntry` 以外の 7 か所は、試作で `gsg-core` のテスト 499 件が通ることを確認済み。`AdjacencyEntry` と、`gsg-app`・`gsg-cli`・`gsg-mcp` のテストは未確認。

---

## Step 4: シナリオの表示名・バージョン・区分（Core + GUI）

### 現状

- シナリオの表示名は `gsg-app` に直接書かれている。日本語は `ui/screens.rs:568`（陣営選択）・`:1021`（メニュー）と `ui/outcome.rs:169`（`scenario_name`）、英語は `crates/gsg-app/assets/loc/en.json` の `nation.scenario.*`・`menu.scenario.*`・`outcome.scenario.*`、Web の表紙は `crates/gsg-app/web/index.html` にある。
- `scenario_name` はアセットのフォルダ名で判定する。同梱以外のシナリオではフォルダ名が表示名になる。
- バージョンと区分はどこにもない。

### データ

`scenario.json` の直下に、任意の `display` を足します。`display` を書くなら 3 項目とも必須です。

```json
"display": { "name": "日本 8 地方", "version": "1.0", "category": "light" }
```

| 項目 | 規則 |
| :--- | :--- |
| `name` | 前後の空白を除いて 1〜40 文字。制御文字は不可 |
| `version` | `<整数>.<整数>`（例 `1.0`、`0.9`、`1.12`）。先頭の余分な 0 と `v` は不可 |
| `category` | `light`（手軽）か `full`（本格） |

英語名は、シナリオの `loc/en.json` に `scenario.name` として書きます。幅の狭いボタン用に、任意で `scenario.short_name` も書けます。

| アセット | `name` | `version` | `category` | `scenario.name`（英語） | `scenario.short_name`（英語） |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `assets/japan_regions` | 日本 8 地方 | 1.0 | `light` | Japan 8 Regions | 8 Regions |
| `assets/prototype` | シンプル | 1.0 | `light` | Simple | （なし） |
| `assets/examples/fictional_continent` | 架空の大陸 | 0.9 | `light` | Fictional Continent | Fictional |

- 架空の大陸は勝率の偏りが残っているので 0.9 とし、直したときに 1.0 にする。
- 「シンプルモード」は「シンプル」に改める。URL の `#simple`（旧 `#prototype`）とフォルダ名は変えない。
- `assets/` 直下には `display` を書かない。

**バージョンの上げ方**（`docs/scenario_quickstart.md` に書く）: エンジンの版とは別に、シナリオごとに付ける。ルールやバランスを変えたら小数点以下を上げ、遊び方が大きく変わったら整数を上げる。

### 変更内容（gsg-core）

1. `scenario.rs` に `ScenarioDisplay { name, version, category }` と `ScenarioCategory { Light, Full }` を作り、`ScenarioFile` と `Scenario` に `display: Option<ScenarioDisplay>` を足す。`display` の中の未知のキーも拒否する。規則に反する値は `into_scenario` で `LoadError` にする。
2. **`data_hash` と `state_hash` に含めない。** 表示名やバージョンを変えただけで既存のセーブとリプレイが読めなくなるのを防ぐため。`data_hash.rs` 冒頭の「対象外」に理由とともに書く。
3. `loader.rs` に `load_scenario_display(dir) -> Result<Option<ScenarioDisplay>, LoadError>` を足す。`scenario.json` だけを `vfs` 経由で読み、地図などはロードしない。Web 版のシナリオ切替で、選んでいないシナリオの名前を出すために使う。

構造体への追加と `scenario.json` への記入は**同じコミット**にしてください。Step 3 の後なので、`scenario.json` にだけ先に書くと全シナリオが読めなくなります。

### 変更内容（データと生成スクリプト）

`assets/japan_regions` と `assets/examples/fictional_continent` は生成物なので、JSON だけを直すと次の生成で消えます。

1. `assets/prototype/data/scenario.json` と `loc/en.json` に直接書く。
2. `tools/make_japan_regions.py`:
   - `build_data` は `assets/prototype` の `scenario.json` を複製して作る。`display` を上書きしないと、日本 8 地方の名前が「シンプル」になる。
   - `loc/en.json` に `scenario.name` と `scenario.short_name` を足す。`loc_order` の `groups` に `"scenario."` を加えないと `StopIteration` で止まる。
   - `verify_loc` の必須キーに `scenario.name` を足す。
3. `tools/make_example_scenario.py`: `SCENARIO` に `display` を足す。`loc/en.json` はこのスクリプトの対象外なので直接書く。

### 変更内容（gsg-app）

1. 表示名の取得を 1 か所にまとめる。名前は「シナリオの `loc/<言語>.json` の `scenario.name` → `display.name` → フォルダ名」の順、短い名前は「`scenario.short_name` → 名前」の順に決める。`scenario.name` を埋め込みの `assets/loc/en.json` に入れない（外部のシナリオの名前まで置き換わる）。
2. フォルダ名による判定（`outcome::bundled_scenario`、`WebScenario`、`territory_label`）は、URL と切替先を決める用途に限って残す。
3. 切替ボタンとメニューには 3 シナリオ分の名前が要る。`load_scenario_display` と各シナリオの `loc/<言語>.json` から作って `GsgApp` に保持し、起動時と `reload_loc_table` のときだけ作り直す。毎フレーム読み直さない。`web_scenario()` が `None` のとき（Native）は作らない。
4. `en.json` から `nation.scenario.regions` などの表示名の 9 キーを削除し、区分名 `scenario.category.light`（手軽 / Casual）と `scenario.category.full`（本格 / In-depth）を足す。

| 画面 | 表示 |
| :--- | :--- |
| 陣営選択の上部の帯（`launcher_band`） | 名前（`large`）の右に「手軽 v1.0」（`small`、`TEXT_SECONDARY`）。幅が足りなければ名前を「…」で省き、区分とバージョンは残す |
| 陣営選択の切替ボタン（Web のみ） | 1 行目に短い名前（`body`）、2 行目に「v1.0」（`small`） |
| メニューのシナリオ欄（Web のみ） | 「日本 8 地方 v1.0（手軽）」。右端の「選択中」「切替」は今のまま |
| 結果共有カード、投稿文 | 「日本 8 地方 v1.0」。どの版での結果かがわかるようにする |
| Web の表紙（`index.html`） | 名前だけ。バージョンは出さない |

- `display` のないシナリオでは、区分とバージョンを出さず名前だけにする。
- 切替ボタンは今 32 px（`MIN_TOUCH`）で、2 行（行高 20 + 16）は入らない。`theme.rs` に高さ 40 px（`10.0 * U`）のトークンを足し、`nation_select` の `scen_h` も合わせる。区分は色だけで区別せず、必ず文字で出す。
- `index.html` は起動前に表示されるため、名前を直接書いたままにする。データとずれないよう、`index.html` の日本語名・英語名が `display.name` と `scenario.name` に一致することを `gsg-app` のテストで確かめる。説明文の「シンプルモード（日本 4 陣営）」も「シンプル（日本 4 陣営）」に直す。

### 文書

- `README.md` と `README.en.md` の「シンプルモード / Simple Mode」を新しい表示名に合わせる。
- `docs/scenario_quickstart.md` に `display` の規則、バージョンの上げ方、`scenario.name` を足し、最小シナリオの `scenario.json` にも `display` を入れる（`data_hash` は変わらない）。
- `docs/handoff.md` の「現在地」に M7a の結果を書き、「次の作業」を M7a-2 に進める。過去の記録にある「シンプルモード」は書き換えない。

### テスト

- `display` の有無、名前・バージョン・区分の違いで `data_hash` と `state_hash` が変わらない。`display` だけを変えた前後で、セーブとリプレイが読める。
- 不正な値（空の名前、`v1.0`、`1`、`01.0`、未知の区分、項目の欠落、未知のキー）がロードエラーになる。
- 同梱 3 シナリオの「`display`・`data_hash`」の組を 1 つの表でテストに固定する。`data_hash` を変える変更をしたときにこのテストが失敗し、バージョンを上げるかどうかを必ず確認できるようにする。失敗メッセージにもその旨を書く。`assets/prototype` と `assets/japan_regions` の `data_hash` も、これで初めてテストに入る。
- `scenario_english_dictionaries_cover_every_player_facing_name`（`ui/loc.rs`）に `scenario.name` を加える。
- `web_nation_select_scenario_buttons_fit_text_in_both_languages` を新しい文言と 2 行のボタンに合わせ、日英 × 1280×720・844×390・740×360 で、名前とバージョンがボタンに収まることを確かめる。ボタンの矩形を探す条件（高さ 34 px 以下）も直す。
- `nation_select_with_eight_realms_keeps_header_and_footer_on_844x390` が、高くなった切替ボタンを含めて通る。
- 「シンプルモード」「Simple Mode」を期待値に持つ既存テスト（`outcome.rs`、`share.rs`、`screens.rs`、`flow_tests.rs`）を新しい表示に合わせる。`share.rs` のテスト用ワールドには `display` を設定する。

### 完了条件

- `gsg-app` の Rust コードと埋め込みの `en.json` に、同梱シナリオの表示名が残っていない（テストの期待値とコメントを除く）。
- `python tools/make_japan_regions.py --check` が終了コード 0 で、`python tools/make_example_scenario.py <一時フォルダ>` の `data/scenario.json` がコミット済みのものと一致する。
- `--capture-dir` のスクリーンショットで、陣営選択と結果共有カードの表示に文字切れや重なりがない（日英、844×390 を含む）。切替ボタンとメニューのシナリオ欄は Native では出ないので、テストと公開後の Web 版で確かめる。

---

## 検証

全 Step の後に実行します。

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p gsg-app -p gsg-core --target wasm32-unknown-unknown -- -D warnings

cargo run --release -p gsg-cli -- validate --assets assets
cargo run --release -p gsg-cli -- validate --assets assets/prototype
cargo run --release -p gsg-cli -- validate --assets assets/japan_regions
cargo run --release -p gsg-cli -- validate --assets assets/examples/fictional_continent
python tools/make_japan_regions.py --check

cargo run --release -p gsg-cli -- observe --assets assets/prototype --seeds 1..64 --jobs 4 --json > ../new_prototype.json
cargo run --release -p gsg-cli -- observe --assets assets/japan_regions --seeds 1..64 --jobs 4 --json > ../new_regions.json
cargo run --release -p gsg-cli -- observe --assets assets/examples/fictional_continent --seeds 1..64 --jobs 4 --json > ../new_fictional.json
git diff --no-index ../base_prototype.json ../new_prototype.json
git diff --no-index ../base_regions.json ../new_regions.json
git diff --no-index ../base_fictional.json ../new_fictional.json

cargo run --release -p gsg-app -- --assets assets/prototype --capture-dir <出力先>
cargo run --release -p gsg-app -- --assets assets/japan_regions --capture-dir <出力先>
```

3 つの `git diff --no-index` は、差分が何も出なければ合格です。差分が出たら、期待値を変えずに原因を調べてください。

Web 版は、push の後に公開ページで次を確かめます。

- `#regions`・`#simple`・`#fictional` のそれぞれで起動し、陣営選択とメニューに名前とバージョンが出る。
- 日本語と英語を切り替えると、3 つの切替ボタンの名前も切り替わる。
- 更新前に保存したセーブが読める。
- Actions の結果に出る wasm のサイズが 3.5 MiB の基準を超えていない。

## 報告に含めること

- 影響調査で「現状」と違っていた点と、指示から変えた点。
- 変更したファイル、テストの件数、同梱 4 アセットの `data_hash`（変更前と変更後）。
- `observe` の比較結果と、Step 2 の計測（環境、条件、変更前後の時間）。
- 陣営選択と結果共有カードのスクリーンショット（日英）。
- 確認できなかった項目。
