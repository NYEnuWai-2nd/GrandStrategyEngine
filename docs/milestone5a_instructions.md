# Milestone 5a 実装指示：首都と要所

前提資料: [`docs/plan_longterm_and_m5_carbon.md`](plan_longterm_and_m5_carbon.md)（4 節 M5a、D1〜D6・Neon Q1〜Q4 の推奨）、[`docs/plan_m5_and_beyond_draft.md`](plan_m5_and_beyond_draft.md)、[`docs/architecture.md`](architecture.md)、[`docs/milestone4a_instructions.md`](milestone4a_instructions.md)（共通ルール・GUI 規則）。
現行コード（`9d4a16b` ＋ 決着画面の作り分け）に照らした実装指示です。

**画面 1 行ルール**: 「首都・大都市を持つと収入が増え、首都を奪われると 90 日間全軍の戦闘力が下がる（奪還で解除）」

## 決定事項（2026-12-15 ユーザー承認）

| # | 決定 |
|---|---|
| D1 | M5a（首都と要所）→ M5b（講和と包囲網）→ M5c（国名・初回案内 → v0.2）。国名を急ぐ場合は M5b と並列で M5c Step 1 を前倒し |
| D2 | 日本シナリオの面白さ優先。ただし固有 ID の Rust 直書き禁止、汎用タグ＋データで組み、`fictional_continent` でもデータのみで動くこと |
| D4 | `data/modifiers.json` を新設（任意ファイル）。既存の `terrains.json`・部隊種別の補正は「基礎値」として残し移さない |
| D5 | 初期の対象数値は 6 種: `unit_attack` / `unit_defense` / `unit_speed` / `resource_income`（資源指定可、既定は主資源）/ `recruit_cost` / `reinforce_rate` |
| D6 | `SAVE_FORMAT_VERSION` 5 → 6。同一 `data_hash` の v5 セーブは「アクティブ修正値なし」として読めること |
| 首都陥落 | 方式 A: 陥落時に 90 日の期限つき修正値（戦闘力低下）を付与し、奪還で即解除。値はデータで指定 |
| M5b 範囲 | まず「占領地を割譲して講和」（県単位の所有上書き）を出し、同盟・包囲網は試遊後に判断（本書の対象外） |

## 0. 共通ルール

- M4a までの共通ルールをすべて引き継ぐ（gsg-core は UI 非依存・外部クレート追加なし、シミュレーション中に浮動小数・`HashMap` 反復順・時刻・スレッドを使わない、`data_hash` は静的データのみ・`state_hash` は動的状態のみ）。
- 完了条件: `cargo test --workspace` 全件パス、`cargo clippy --workspace --all-targets -- -D warnings` と wasm32 の clippy が警告ゼロ。
- **`assets/`（0x412409b7a4d549b9）と `assets/examples/fictional_continent`（0xb1a464a88c0645b6）の `data_hash` を変えない**。新しい JSON フィールド・ファイルはすべて任意。修正値を使わないシナリオでは `state_hash` も M4 と一致すること。
- 動的状態を足したら `state_hash` と `WorldSave` の両方に入れ、継続軌跡ヘルパ `assert_save_load_trajectory_eq` で検査する。
- 着手前に影響調査（変更ファイル・公開 API・JSON フィールド）を報告に含める。
- リポジトリは公開中。`local_maps/`・個人パス・秘密情報を含めない。git commit はユーザーの指示があったときのみ。

## 実装順序

```text
Step 1 修正値レイヤー・州タグ・on_actions・診断 (gsg-core / gsg-cli / gsg-mcp)
   ↓
Step 2 要所マーカーと 1 タップ内訳 (gsg-app)      Step 3 AI の要所評価とシナリオ調整 (gsg-core ai / assets/prototype)
```

Step 2 と Step 3 は変更ファイルが重ならないので並行してよい。

---

## Step 1: 修正値レイヤー・州タグ・最小 `on_actions`

### 変更内容
1. **修正値定義** `data/modifiers.json`（任意）: `id`、表示名キー、効果の配列（対象数値・`add` または `mult`・資源指定）。ローダーと静的検証（未知の対象数値・未知の資源・重複 ID）。
2. **合成式**: `final = clamp((base + Σadd) × max(0, 1 + Σmult), min, max)` を `Fixed` で計算。加算・乗算の順序は出典 ID 昇順で決定論的にする。
3. **動的な修正値**: `Realm` スコープのみ。`(modifier_id, 出典, 期限 tick or 無期限)` を ID 昇順で保持。日付境界で期限切れを除去。`state_hash`・`WorldSave` に入れる。
4. **州タグ** `provinces.json` の任意 `tags`（例 `capital`, `metropolis`）。タグ→静的修正値の対応はシナリオデータ（例 `modifiers.json` の `province_tags` 節）で指定し、その州を**支配している** `Realm` に寄与させる。どのタグが首都かは Rust に直書きしない。
5. **`on_actions`**: `data/events.json` の任意節 `"on_actions"` に 5 種 `on_startup` / `on_monthly` / `on_war_declared` / `on_province_controller_changed` / `on_realm_eliminated`。既存の `scripted_effects`・効果 AST をそのまま呼べること。スコープ（州・旧支配者・新支配者など）は影響調査の上で最小限に決めて報告。
6. **効果の追加**: `add_modifier { id, days? }` / `remove_modifier { id }`。首都陥落の 90 日デバフと奪還での解除は、この 2 つと `on_province_controller_changed` ＋州タグ条件でデータだけで書けること（Step 1 では fictional_continent かテスト用データで実証、本番データは Step 3）。
7. **結線**: 戦闘（`required_attack_strength_with` を含む攻撃・防御）、移動速度、収入、募集コスト、補充速度に合成値を通す。UI 用に `modifier_breakdown(realm, 対象数値) -> 基礎値・各出典の寄与・残り日数` を返す API を用意。
8. **セーブ**: `SAVE_FORMAT_VERSION = 6`。v5 は同一 `data_hash` なら修正値空で読み込み可。
9. **診断**: gsg-core に I/O は入れない。スクリプト実行エラー・`on_actions` 発火の構造化診断を集約し、`gsg-cli`（`observe` 等）と `gsg-mcp` が JSONL で出力できるようにする。

### 対象外
GUI 表示、AI の評価変更、既存の地形・部隊データの移行、`Realm` 以外のスコープへの動的付与。

### テスト
- `assets/`・`fictional_continent` の `data_hash` 不変、修正値なしシナリオで既存の `state_hash` 系テストが無修正で通る。
- 期限つき修正値の付与 → 期限切れをまたぐ継続軌跡テスト。v5 セーブ読込テスト。
- 合成式の境界（mult 合計が −1 以下で 0 に張り付く、clamp）、出典順序に依存しない決定論。
- 乱数振れ幅 0 で「必要兵力」と実際の戦闘結果が修正値込みで一致。
- 首都陥落 → 90 日デバフ → 奪還で解除、をデータのみで記述した統合テスト。
- `gsg-cli validate` が未知の修正値 ID・対象数値・タグ参照を検出。

### 実装後の既知の挙動（2026-12-15 レビューで確認、Muse Ember）
- 直した: 攻撃倍率が 0 になった側の必要兵力が地形補正のまま「優位」と出ていた（補正を最大にして「届かない」に）。AI の休息判定が修正値込みの補充速度を使うようにした。
- `on_realm_eliminated` は、その脱落で勝敗が決まった場合は発火しない（`on_actions` は決着後に走らない仕様のため）。
- `Annex` コマンドの支配移転は `ProvinceControllerChanged` を出さないので `on_province_controller_changed` が走らない。M5b の割譲講和は支配変更イベントを出す経路で作ること。
  - 直した: `Annex` も移したプロヴィンス 1 つにつき `ProvinceControllerChanged` を `ProvinceId` 昇順で出し、`on_province_controller_changed` が走る（`RealmAnnexed` の直後）。
- `bounds` はその数値に寄与がある陣営にだけ効く（寄与なしは基礎値そのまま。修正値を使わないシナリオの値を変えないため）。
- 式の `unit.attack` / `unit.defense` / `unit.speed` は部隊種別の基礎値（修正値なし）。修正値込みの値が式で要るようになったら別名で足す。

---

## Step 2: 要所マーカーと 1 タップ内訳（概要、着手時に詳細化）
地図上の首都 ★・大都市ピクトグラム（GUI 規則 9: 単色ピクトグラム）、上部バー収支・州パネル・戦闘予測から 1 タップで開く内訳カード（基礎値・出典・残り日数）、首都陥落／奪還の 1 行通知。ホバー依存ゼロ、compact（844×390）で見切れなし。

### 実装後の既知の挙動（2026-12-15 レビューで確認、Muse Ember）
- 直した: 攻撃見通しのカードは、攻め側の攻撃か守り側の防御のうち寄与がある方を開く。損得の色は加算と倍率を合成した結果で決める。県パネルから開く収入カードは「（陣営全体）」と明示。トーストから履歴を開くと内訳カードを閉じる。
- 攻撃・防御・速度の基礎値は先頭の部隊種別の値（試作は単一種別なので未顕在）。部隊種別が複数あるシナリオを出すときに、選択部隊の種別ごとの表示にする。
- 攻防の相手陣営は先頭ユニットの所有者だけ（連合・援軍を入れる M5b 以降で見直す）。
- 資源が多いシナリオでは数値タブが 300px に収まらない。大都市ピクトグラムは最小サイズで窓が潰れる。
- テストの名前と中身のずれ（戦闘ストリップ・港だけのシナリオ）は次に触るときに直す。

## Step 3: AI の要所評価とシナリオ調整（概要、着手時に詳細化）
AI の防衛・攻撃評価に州タグ／修正値の価値を反映（`ai_profiles` で重み調整、`--dump-ai` 対応）。`assets/prototype/` に 4 陣営の首都と大都市、首都陥落データを投入し、`balance_sweep.py` 256 試合で 4 陣営勝率 15〜35%・時間切れ < 10%・中央値 400〜650 日、放置プレイヤーは勝てない。`observe --timing` の劣化 +15% 以内。

## Step 4: 勝利点（VP）と臨時首都（2026-12-15 追加）

**画面 1 行ルール**: 「首都を失うと、残った県で最も重要な県（VP 最大）が臨時首都になる。本来の首都を取り返すと戻る」

### 決定事項
- **本来の首都は変わらない**。首都の州タグ（`capital`）を持つ県が「本来の首都」で、占領されても本来の首都のまま。遷都先はあくまで**臨時首都**。
- 臨時首都は、本来の首都を支配していない間だけ存在する。候補は自陣営が所有かつ支配している県のうち VP 最大（同点は県 ID の小さい方）。臨時首都も失えば次の候補へ移る。本来の首都を奪還したら臨時首都は消える。
- 臨時首都の効果はデータで決める（例: 首都の収入ボーナスの半分）。首都陥落の 90 日デバフは M5a どおり本来の首都の陥落で付く。
- 首都は割譲できない（M5b）の「首都」は本来の首都。臨時首都は割譲の対象から外すかを影響調査で提案する。

### Core（Opus）
1. `provinces.json` の任意 `victory_points`（非負整数、既定 0。静的データ、あるときだけ `data_hash` に入る）。式から `province.victory_points` で読める。
2. 動的な臨時首都（陣営ごと `Option<ProvinceId>`）。支配変更のたびに決定論的に再計算し、変わったら `WorldEvent::TemporaryCapitalChanged { realm, from, to }`。`state_hash`・セーブ（形式 v7、v6 は臨時首都なしで読める）に入れる。臨時首都の概念は Rust の汎用機能（「首都」タグの名前はシナリオで指定、例 `rules.capital_tag`）。
3. 臨時首都の県に効く修正値をデータで指定できるようにする（例: `modifiers.json` の `province_tags` に予約名 `@temporary_capital`、名前は影響調査で決める）。
4. AI: 攻撃・防衛の目標価値に VP を足せる重み（`ai_profiles`）。M5a Step 3 のタグ重みと二重に効きすぎないように調整。
5. データ（`assets/prototype/` のみ）: 53 県に VP（例: 東京 10、大阪 8、愛知・福岡・神奈川・京都・兵庫 5、県庁所在地の規模で 1〜3、離島 1）。臨時首都の効果。256 試合（1..256 と 1001..1256）で M5a の基準を満たす。
6. `assets/`・`fictional_continent` のハッシュと軌跡は不変。

### GUI（Step 4 の Core の後、Sonnet）
- 本来の首都は ★（占領中は赤枠のまま）、臨時首都は中抜きの ☆。県パネルに VP と「本来の首都」「臨時首都」。遷都のトースト。

### Step 1〜4 のレビュー追補（2026-12-15、DeepSeek V4.1 Flash）
- 直した: 脱落した陣営には `on_realm_eliminated` 以外の `on_actions` を走らせない（最後の州を失った日の首都陥落デバフが残らない）。AI の休息判定を部隊の持ち主（属国を含む）の補充速度にした。
- 日付境界の tick では、戦闘・移動は期限切れ前の修正値、その日の収入・補充は期限切れ後の値を使う（1 日物のデバフが 2 日分の戦闘に効きうる）。
- `on_actions` の連鎖打ち切りの診断は、陣営が分からないと realm 0 で記録される。
- 修正値の `add` / `mult` の大きさは静的に検証していない（桁違いの値は `bounds` で防ぐ）。
- トーストは 1 枠なので、首都陥落と同じ時刻の遷都通知は後の通知に上書きされることがある（履歴と地図の ☆ には残る）。

## 後回しメモ
- 1 県 1 国モード（2026-12-15 検討）: 1 県 1 州では 1 戦で滅亡・講和が併合と同義になるため、本番は 1 県 3〜4 州（約 150〜200 州、県内の地域区分）で、地図生成ツールと AI 高速化とともに M7（戦国）前後で扱う。データのみの試作実験はいつでも可。
