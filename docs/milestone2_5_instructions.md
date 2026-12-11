# Milestone 2.5 実装指示：コア分離・最小 Realm ツリー・ProvinceKind・scenario.json

前提資料: [`docs/architecture.md`](architecture.md)（全体設計・コア分離ポリシー）、[`docs/milestone2_plan.md`](milestone2_plan.md)（M2 詳細設計）。
本書は architecture.md の「M2.5 推奨実装順序」を、現行コード（M2 完了時点 `97c6c29`）に照らして実装可能な粒度へ落としたものです。

## 0. 共通ルール

- `gsg-core` は `eframe` / `wgpu` / `egui` に依存しない。ヘッドレスで単体テスト可能な状態を保つ。
- 既存の staging reload（失敗時は直前の正常な `World` を維持）を、新規・変更するすべてのデータ読み込みに適用する。
- 各 Step の完了条件: `cargo test --workspace` 全件パス、`cargo clippy --workspace --all-targets -- -D warnings` 警告ゼロ、`cargo run -p gsg-app` で日本地図が従来どおり操作できる。
- **着手前の影響調査（Step 1・Step 2 は必須）**: 実装を始める前に、変更が及ぶファイル・テスト・JSON フィールド・公開 API を一覧化して報告に含める。Carbon による事前精査の代わり。
- git commit は各 Step の完了後、ユーザーの指示があったときのみ行う。

## 実装順序

```text
Step 1 (直列) SimCommand / AppCommand 分離
   ↓
Step 2 (直列) 最小 Realm ツリー
   ↓
Step 3 (並列可) ProvinceKind      Step 4 (並列可) scenario.json
```

Step 1 と Step 2 はどちらも gsg-core の型と gsg-app の広範囲を書き換えるため、同一担当が順に行う。Step 3 と Step 4 は Step 2 完了後に並列で進めてよい（ただし両方 `loader.rs` に触るため、変更箇所が重ならないよう関数単位で分ける）。

---

## Step 1: SimCommand / AppCommand 分離と GameClock の純粋化

### 現状（変更対象）
- `World` が `map_mode: MapMode`（`crates/gsg-core/src/world.rs:50`）と `clock: GameClock`（同 `:56`、`speed` / `paused` を含む）を保持。
- LUT 生成が `self.map_mode` に依存（`world.rs:183` 付近）。
- `Command` に `SetMapMode` / `ReloadData` / `SetSpeed` / `SetPaused` / `TogglePause` / `AdvanceTicks` が混在（`command.rs`）。
- `console_parser.rs` が上記すべてを `ConsoleAction::Command(Command)` として返す。

### 変更内容
1. **`Command` → `SimCommand` に改名**し、シミュレーション状態を変えるものだけを残す（`SetOwner` / `SetController` / `Annex` など）。
2. **`GameClock` から `speed` / `paused` を削除**。`tick` と暦定義（Step 4 までは既存の固定 365 日暦）のみ持つ。
3. **時間進行は `World::step()` / `World::step_n(n: u32) -> Vec<WorldEvent>`** とし、`SimCommand::AdvanceTicks` は廃止。`DayChanged` / `MonthChanged` / `TickAdvanced` の発火仕様は M2 から変えない。`MAX_ADVANCE_TICKS` 相当の上限は `step_n` 側で維持。
4. **`map_mode` を gsg-app へ移管**。LUT 生成 API は `World::build_lookup(mode: MapMode, ...)` のようにモードを引数で受け取る形にする（`MapMode` の型定義自体は gsg-core に残してよい。LUT 生成に必要なため）。
5. **gsg-app に `AppCommand`** を新設: `SetMapMode` / `SetPaused` / `TogglePause` / `SetSpeed` / `ReloadData` / `Tick(n)`。`speed` / `paused` は既存の `TickDriver` が保持する。
6. **コンソールの 2 段パース**:
   - gsg-app 側が先に `AppCommand`（`pause` / `speed` / `tick` / `mapmode` / `reload`）としてパースし、一致しなければ gsg-core の `parse_console_line` へフォールバックする。
   - gsg-core のパーサーが返すのは `Sim(SimCommand)` と **問い合わせ** `Query(Info | Adj | Path | PathClear)` のみ。問い合わせは状態を変えないので gsg-core で型を持ち、実行は gsg-app が行う（M2 と同じ）。
   - Tab 補完は gsg-app 側で両パーサーの候補を結合する。
7. **reload** は gsg-app の `AppCommand::ReloadData` から gsg-core の `reload_from_dir` を呼ぶ。clock（tick）を引き継ぐ仕様は維持。

### テスト
- 既存の時間系テストを `step_n` ベースへ書き換え（イベント順序・境界の期待値は不変）。
- `World` の `Debug` / 等価比較に `map_mode` / `speed` / `paused` が含まれないこと。
- マップモードを切り替えても `World` が変化しないこと。
- 2 段パーサー: `pause` / `mapmode state` が AppCommand に、`setowner` が Sim に、`path 1 47` が Query になること。補完候補の結合。

---

## Step 2: 最小 Realm ツリー

### 現状（変更対象）
- `CountryId` は 10 ファイル・約 105 箇所で使用（gsg-core: `types.rs` / `world.rs` / `loader.rs` / `command.rs` / `console_parser.rs` / `lib.rs` / `tests/integration_tests.rs`、gsg-app: `main.rs` / `ui/mod.rs` / `ui/console.rs`）。
- 所有は `State.owner: CountryId`、支配は `Province.controller: CountryId`。
- データは `assets/data/countries.json`（`tag` / `name` / `color`）、`states.json` の `owner` はタグ文字列。

### 変更内容
1. `CountryId` → `RealmId`、`Country` → `Realm` に改名。`Realm` に `parent: Option<RealmId>` を追加。
2. **データファイル**: `countries.json` → `realms.json` に改名し、各要素に任意の `"parent": "<tag>"` を追加（省略時は独立）。互換のため、`realms.json` が無く `countries.json` がある場合はそちらを読む（非推奨の警告をログに出す）。
3. **ロード時検証**（`LoadError` に追加）: 存在しない parent タグ、自己参照、循環。
4. **関数は 2 つだけ**追加:
   - `top_realm(id) -> RealmId`（parent を辿った最上位）
   - `same_top_realm(a, b) -> bool`（直接一致 `a == b` とは別物であることを doc コメントに明記）
5. **描画**: 国家モードの色は `top_realm(owner)` の色。占領斜線の判定は「`top_realm(controller) != top_realm(owner)`」とする（宗主国による傀儡国領の駐留は占領扱いしない）。ステート / プロヴィンスモードは変更なし。3 段 LUT と `map.wgsl` の構造は変えない。
6. **HUD**: 選択パネルに直接の所有者と最上位 Realm を併記（同じなら 1 つだけ表示）。
7. **コンソール**: `setowner` / `setcontroller` / `annex` の引数は従来どおりタグ。新規コマンド `setparent <tag> <tag|none>`（SimCommand）を追加し、循環になる指定はエラーにする。
8. `path ... same_owner` は M2 の確定仕様どおり **直接の controller 一致** を維持する（`same_top_realm` への変更はしない。必要なら M3 で別オプションとして追加）。
9. **HoI4 Mod マップ**（`local_maps/hoi4_mod`、git 管理外）: `countries.json` のままでも読めることを確認する（互換読み込み）。

### テスト
- 循環・自己参照・未知 parent のロードエラーと reload ロールバック。
- `top_realm` / `same_top_realm` の単体テスト（3 段以上の連鎖を含む）。
- 傀儡国の領土が国家モードで宗主国色になり、宗主国の駐留では占領斜線が出ないこと（LUT 値で検証）。
- `setparent` の正常系と循環拒否。

---

## Step 3: ProvinceKind（海・湖・通行不可）

### 現状（変更対象）
- 海は `ProvinceId(0)` のみで表現。`map.wgsl` の海判定は `id == 0u`（`:113`, `:164`, `:199`, `:236`）。
- `Province.state_id: StateId` は必須。
- HoI4 Mod マップの変換時に、海 3,133・湖 129 プロヴィンスを ID 0 に統合している（変換スクリプトはリポジトリ外の一時領域で作成されたため、本 Step で `crates/gsg-mapgen` かリポジトリ内 `tools/` に正式に置き直す）。

### 変更内容
1. **`ProvinceKind { Land, Sea, Lake, Impassable }`** を追加。`provinces.json` の各要素に任意の `"kind"`（省略時 `land`）。
2. **データモデル**: `Province.state_id` を `Option<StateId>` に変更。ロード時検証として `Land` は state 必須、`Sea` / `Lake` は state 不可（`Impassable` はどちらも可）。`controller` も陸以外は持たない（`Option`）。
3. **ID 0 の意味**: 「プロヴィンスなし（マップ外・未定義）」として残す。描画上は従来どおり海色。
4. **コマンド制約**: `setowner` / `setcontroller` を陸以外に適用したら `CommandError` を返す。
5. **選択・HUD**: 海プロヴィンスもクリック・ホバーで選択できる。HUD は種別に応じた表示（海なら所有者欄なし）。
6. **隣接グラフ**: 海プロヴィンスもグラフに含める（陸–海の海岸辺ができる）。ただし **陸の経路探索は `can_enter` で `Land` のみ通行可** とし、既存の `path 1 47` の結果（海峡定義経由）を変えない。海軍経路は M3 以降。
7. **GPU**: 種別フラグ用の `flags_lut`（既存 LUT と同じ 256×256、`R8Uint`、64KB）を追加。`map.wgsl` の海判定を `id == 0u || (flags(id) & FLAG_SEA) != 0u` へ変更し、海岸線・境界線・選択枠の判定もこれに合わせる。湖は海と同じ描画でよい。通行不可は陸として描画し、必要なら後で表現を追加。
8. **HoI4 マップ再変換**: `definition.csv` の `sea` / `lake` を `ProvinceKind` 付きの個別プロヴィンスとして出力するよう変換ツールを更新し、`local_maps/hoi4_mod` を再生成する（出力は引き続き git 管理外）。

### テスト
- `kind` の読み込み・既定値・state 有無の検証エラー。
- 海プロヴィンスへの `setowner` がエラー。
- 海を含む合成マップで陸の経路が海を通らないこと、海峡定義があればそれを使うこと。
- 日本地図での `path 1 47` の結果が M2 と同一。
- `map.wgsl` の naga 検証、`flags_lut` の内容テスト。

---

## Step 4: scenario.json（暦・UI ラベル）と正規化データハッシュ

### 変更内容
1. **`assets/data/scenario.json`**（任意。無ければ現在の既定値）:
   ```json
   {
     "start": { "year": 1936, "month": 1, "day": 1, "hour": 0 },
     "tick_unit": "hour",
     "calendar": { "month_days": [31,28,31,30,31,30,31,31,30,31,30,31], "month_names": null },
     "labels": { "realm": "国家", "state": "地方", "province": "県" }
   }
   ```
   - `month_days` の合計で 1 年の日数が決まる（固定暦。うるう年は扱わない）。
   - `month_names` があれば日付表示に使う（無ければ数字）。
   - `labels` は HUD・マップモードボタン・選択パネルの見出しに使う。
2. `GameClock` の暦計算を `month_days` 駆動に置き換える。既定値で M2 と完全に同じ日付・イベントになること。
3. **正規化データハッシュ**: ロード後のコア構造体（realms / states / provinces / adjacency の入力 / scenario / id_grid）から決定論的にハッシュを計算し `World::data_hash()` で公開する。JSON の生バイトは使わない（空白・CRLF/LF の差で値が変わらないこと）。ハッシュ関数は外部依存を増やさず、プラットフォーム非依存のもの（例: FNV-1a 64bit を自前実装）。
4. reload 成功時はハッシュを再計算する（「新しいリプレイセッションの境界」の土台。リプレイログ自体は M3）。

### テスト
- `scenario.json` 無し / 有りでの日付表示と境界イベント（独自の月日数、例: 30 日 × 12 か月）。
- 不正な暦（月数 0、日数 0）のロードエラーと reload ロールバック。
- 改行コード・空白だけが違う JSON で `data_hash` が一致し、値が 1 つ違えば不一致になること。

---

## Definition of Done（M2.5 全体）

1. `cargo test --workspace` 全件パス、`cargo clippy --workspace --all-targets -- -D warnings` 警告ゼロ。
2. `World` に表示・再生制御の状態（`map_mode` / `speed` / `paused`）が存在しない。
3. 日本地図で M2 の操作（時間進行、`adj`、`path 1 47`、`setcontroller` 後の経路）がすべて従来どおり動く。
4. `setparent` で傀儡化した Realm が国家モードで宗主国色になり、HUD に直接所有者と宗主が表示される。
5. 再変換した HoI4 Mod マップで海プロヴィンスが選択でき、海岸線・国境の描画が M2 と同等以上に見える。
6. `scenario.json` で暦を変えると日付表示とイベントが追従し、`data_hash` が正規化されたデータから計算される。
