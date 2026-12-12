# GrandStrategyEngine 全体アーキテクチャ設計書

**GrandStrategyEngine** は、Rust（`eframe` + `wgpu` + `egui`）で構築する超軽量・完全決定論・AIエージェント連携対応の汎用2Dグランドストラテジーエンジンです。

UI・GPUに一切依存しないシミュレーションコア（`crates/gsg-core`）を中心に据え、デスクトップGUI・マップ生成/自動バリデータ・AIエージェント連携（CLI / MCP）をすべて薄いクライアントとして分離する**3層アーキテクチャ**を採用します。

## 全体アーキテクチャ図

```mermaid
flowchart TB
    subgraph Data["Layer 1: Data & Mod Layer (assets/ & mods/)"]
        D1["シナリオ・暦・ルール・UIラベル (scenario.json) [M2.5-M3c済]"]
        D2["マップ・トポロジー (ID画像 / adjacencies.json / ProvinceKind / units.json) [M1-M3b済]"]
        D3["イベント・ディシジョン (Trigger / Effect AST) [M4b]"]
        D4["i18n & Mod Overlay (loc/*.json / VFSパッチ合成) [Backlog]"]
    end

    subgraph Core["Layer 2: Simulation Core (crates/gsg-core / UI・GPU非依存・完全決定論)"]
        C1["World State: 政治階層 (Realmツリー) & 地理区画 (State/Province) & ユニット・戦争・戦闘 [M1-M3c済]"]
        C2["Topology Graph & Pathfinder (8B CSR / 整数ヒューリスティック / 海峡・通行不可) [M2-M3c済]"]
        C3["Determinism基盤 (GameClock / Fixed / SimRng / state_hash / data_hash) [M3a済] + セーブ/ロード [M4a]"]
        C4["SimCommand Bus & リプレイログ ((Tick, SimCommand) + data_hash) [M3a済]"]
        C5["Systems (移動・占領・戦闘 [M3済] / 資源・編成・勝敗 [M4a] / 変数・式・AST [M4b])"]
        C6["In-Game NPC AI (日次・決定論 [M4a] / 階層プランナー [Backlog])"]
    end

    subgraph Frontends["Layer 3: Frontends & Tooling (すべて gsg-core の薄いクライアント)"]
        F1["crates/gsg-app (eframe + wgpu + egui / TickDriver / AppCommand / ユニット・戦闘表示 [M3済] / UIの土台・プレイヤー操作 [M4a])"]
        F2["crates/gsg-mapgen (マップ生成・HoI4変換・海峡/通行不可取り込み) [M1-M3b済]"]
        F3["crates/gsg-cli (run / replay / validate [M3a済] / observe [M4c])"]
        F4["crates/gsg-mcp (MCPサーバー) [M4c]"]
    end

    subgraph Actors["利用者 (Actors / 3層アーキテクチャの外部)"]
        A1["人間プレイヤー / Mod・シナリオ制作者"]
        A2["外部AIエージェント (Claude Code / Codex / Antigravity)"]
    end

    Data --> Core
    C4 --> C5 --> C1
    C3 --> C5
    C2 --> C5
    C6 --> C4

    Core <--> F1
    Data <--> F2
    Core <--> F3
    Core <--> F4

    A1 <--> F1
    A2 <--> F3
    A2 <--> F4
    A2 -. "データ編集・検証" .-> Data
```

## 設計上の重要原則（コア分離ポリシー）

### 1. 政治の階層（`Realm`）と地理のまとまり（`State`）の分離

| ゲーム例 | 政治の階層（誰が支配・従属しているか） | 地理のまとまり（地図上の区画） |
| :--- | :--- | :--- |
| **HoI 系** | 国家 → 傀儡国 | ステート → プロビンス |
| **CK3 系** | 皇帝 → 王 → 公 → 伯（封臣関係） | 慣習上の帝国・王国・公国・伯領 |
| **EU 系** | 国家 → 属国 | 地域 → エリア → プロビンス |

- **`Realm` ツリー（政治階層）**: `CountryId` を `RealmId` に置き換え、`parent: Option<RealmId>` で宗主・属国・封臣関係のみを表現します。プロビンスの `owner` / `controller` やユニット所属は `RealmId` を指します。
- **ロード時バリデーション**: 存在しない `parent` ID の参照および親子循環（自己参照・ループ）をロード時に必ず検知してエラーにします。
- **`State` / `Province`（地理区画）**: 地図上の区画として分離したまま維持します。
- **M2.5 での最小実装**: 封臣契約や継承などの重い仕様はまだ作らず、型と `top_realm(id)`（最上位Realm取得）・`same_top_realm(a, b)`（最上位陣営の一致判定、直接所有 `a == b` とは明確に区別）の2関数のみを用意します。
- **国家モードの描画仕様**: 国家モードでは `top_realm(owner)` の色で塗ります（傀儡国・従属国は宗主国と同色になり、HUDツールチップで直接所有者と宗主の両方を表示）。直接の支配者ごとに色分けする「Direct Realm / Vassal マップモード」は Backlog のデータ駆動マップモードで追加します。

### 2. `SimCommand` と `AppCommand` の分離、および `GameClock` の純粋化

- **`SimCommand`（`gsg-core`）**: 領土変更・ユニット移動・占領・外交など、シミュレーション状態を変更するコマンドのみを扱います。`(Tick, SimCommand)` としてリプレイログへ記録し、State Checksum の対象とします。
- **`AppCommand` / `TickDriver`（`gsg-app`）**: `SetMapMode`、`SetPaused`、`SetSpeed`、`ReloadData` および `map_mode` / `speed` / `paused` の状態はすべて `gsg-app`（`TickDriver` 等）へ移管します。`gsg-core` の `GameClock` は **`tick` と暦定義のみ**を持ちます。
- **時間進行 API**: 時間進行は `SimCommand::AdvanceTicks` ではなく `World::step()` / `World::step_n(n)` として分離し、リプレイログには「いつ・どの `SimCommand` が入ったか」のみを記録します。
- **コンソールパーサーの2段分離**: `gsg-app` 側が先に `AppCommand` としてパースし、未一致の入力のみ `gsg-core` の `SimCommand` パーサーへフォールバックします（Tab補完候補は `gsg-app` 側で結合）。これにより `gsg-core` に UI 概念が一切漏れません。
- **リプレイと正規化データハッシュ**: JSON の生バイト列ではなく、**ロード・パース後の正規化されたコア構造体**からデータセットハッシュを計算してリプレイログに記録します（空白や CRLF/LF 差による誤不一致を防止）。`ReloadData` は新しいリプレイセッションの開始境界として扱います。

### 3. `ProvinceKind` とシェーダー（`map.wgsl`）の拡張

- 海プロビンスが `id >= 1` を持つようになるため、既存の `id == 0` による海判定を拡張します。
- プロビンス種別（陸 / 海 / 湖 / 通行不可）をGPUへ渡す軽量な **`flags_lut`（`R8Uint` 等、1万プロビンスで約10KB）** を追加し、`map.wgsl` の海判定を `(id == 0u) || ((flags_lut[id] & FLAG_SEA) != 0u)` へ更新します（既存の3段LUT構造自体は `top_realm` 射影でそのまま活用）。
- HoI4 Mod マップは海プロビンス（3,133個）を `id == 0` へ潰していたため、変換ツールを更新して再変換します。

### 4. 固定小数点（`i64`）の適用範囲

- **対象（`i64` ミリ単位固定小数点）**: Tick ごとに更新されるシミュレーション状態（経済・資源・人口・戦闘・移動進捗・モディファイア等）。
- **対象外**: ロード時に一度だけ計算する重心や幾何補助データ。ロード時の計算には浮動小数を使ってよいが、シミュレーション中に使う値（辺コスト、経路探索ヒューリスティック用の整数座標と傾き）はロード時に整数化する（M3c で完了。コマンド適用・tick 処理・経路探索に浮動小数は一切残っていない）。

## レイヤー別責務と実装ステータス

ステータス凡例: **実装済 (M1–M3c)** / **予定 (v0.1・M4a–M4c)** / **Backlog（必要時昇格）**

### Layer 1: Data & Mod Layer（`assets/` & `mods/`）

| コンポーネント | ステータス | 役割・設計方針 |
| :--- | :--- | :--- |
| シナリオ・暦・ルール・UI定義 | 実装済 (M2.5–M3c) | `scenario.json` で独自暦（`month_days`）、UIラベル、乱数シード、移動・戦闘ルール定数をデータ駆動化。資源・勝敗ルールを M4a で追加 |
| マップ・トポロジー定義 | 実装済 (M1–M3b) | プロビンスID画像、`adjacencies.json`（海峡・`blocked`・`through`）、`ProvinceKind`、初期ユニット `units.json`。HoI4 変換は海峡・通行不可州まで取り込み |
| イベント・ディシジョン | 予定 (M4b) | 宣言的 `Trigger / Effect AST`。静的検証可能で、人間・AIエージェント双方が安全に生成可能 |
| i18n & Mod Overlay | Backlog | `loc/*.json` による多言語化と、VFSによるID単位パッチ合成（Mod間競合回避・ホットリロード） |

### Layer 2: Simulation Core（`crates/gsg-core`）

| コンポーネント | ステータス | 役割・設計方針 |
| :--- | :--- | :--- |
| World State（政治階層 & 地理区画） | 実装済 (M1–M3c) | 政治階層（`RealmId` + `parent`、循環/存在検証）と地理区画（`State` / `Province`）を分離管理。ユニット・戦争・戦闘・占領（戦争中の陣営間にのみ存在する不変条件） |
| Topology Graph & Pathfinder | 実装済 (M2–M3c) | 8B CSR隣接グラフ・ゼロアロケーション A*、整数ヒューリスティック（一貫性保証）、`ProvinceKind` と海峡・`blocked` による経路制御 |
| Determinism基盤 | 実装済 (M3a) → M4a | `GameClock`、`Fixed`（1/1000 の `i64`）、`SimRng`、`state_hash`（動的状態のみ）、`data_hash`（静的データのみ）。M4a でセーブ／ロード（ロード後の継続実行まで `state_hash` 一致） |
| SimCommand Bus & リプレイログ | 実装済 (M3a) | `SimCommand` のみを受け付け、`World::step()` で進行。`(Tick, SimCommand)` と `data_hash` を記録。AI の個別行動は記録しない（M4a） |
| Systems | 実装済 (M3) → M4a / M4b | 移動・占領・戦闘・回復・追放（M3）、資源・補充・編成・勝敗（M4a）、変数スキーマ・式・AST 実行（M4b） |
| In-Game NPC AI | 予定 (M4a) → Backlog | M4a で日次・決定論の単層 AI（`&World -> Vec<SimCommand>`）。階層プランナー（国家戦略→戦域→ユニット）は Backlog |

### Layer 3: Frontends & Tooling（Thin Clients）

| クレート | ステータス | 役割・設計方針 |
| :--- | :--- | :--- |
| `crates/gsg-app` | 実装済 (M1–M3c) → M4a | `eframe` + `wgpu` + `egui` GUI。3-LUT＋`flags_lut`＋`map.wgsl`、`TickDriver`、`AppCommand`、2段コンソール、ユニット・戦闘表示。M4a で UI の土台（プレイヤー／開発者モード）とプレイヤー操作 |
| `crates/gsg-mapgen` | 実装済 (M1–M3b) | テストマップ生成、HoI4 Mod マップ変換（海・湖・海峡・通行不可州） |
| `crates/gsg-cli` | 実装済 (M3a–M3c) → M4a / M4c | `run`（`--cmd` / `--checksum-every` / `--replay-out` / `--dump-units` / `--dump-battles`）、`replay`、`validate`。M4a でセーブ／ロード、M4c で `observe`（長期オブザーバー） |
| `crates/gsg-mcp` | 予定 (M4c) | MCP サーバー。`gsg-core` に通信・非同期依存を持ち込まない |

### 利用者（Actors / 3層アーキテクチャの外部）

- **人間プレイヤー / Mod・シナリオ制作者**: GUIでのプレイテスト、コンソールデバッグ、マップ画像・シナリオJSONの設計とバランス確認。
- **外部AIエージェント（Claude Code / Codex / Antigravity）**: `gsg-cli` でヘッドレス検証を自動化し、M4c 以降は MCP 経由でマップ検証・イベント生成・100年オブザーバー戦による自動バランス調整を実行。

## 1 Tick 決定論パイプライン

1. **入力収集**: UI操作・再生制御（`AppCommand` / `TickDriver`）は `gsg-app` 側で完結。シミュレーション入力のみ `Vec<SimCommand>` へ正規化。
2. **検証・記録**: `SimCommand Bus` で妥当性を検証して適用し、正規化データハッシュ付きセッションの `(Tick, SimCommand)` ログへ記録。
3. **決定論ステップ実行 (`World::step()`)**: `GameClock` の `tick` を進め、毎Tick処理（戦闘解決 → 移動・占領）→ 日次処理（兵力回復、M4a で資源収入・NPC AI）→ 周期処理（M4b でイベントTrigger評価）→ Dirty Flag が立ったキャッシュのみ再計算。
4. **差分出力**: `gsg-app` は変化したLUTのみGPUへ再転送して描画。ヘッドレスCLI実行時は状態・経路・メトリクス・State Checksum をJSON出力。

## 開発ロードマップ

M1〜M3c で描画・政治／地理分離・完全決定論基盤・ヘッドレス CLI・移動／戦争／占領／簡易戦闘までが完了している。以降は小さな実験用プロトタイプ（数カ国・1 地域）をエンジン上で実際に動かして遊び、必要になった機能から優先的に実装する。

| マイルストーン | 状態 | 主なスコープ |
| :--- | :--- | :--- |
| **M1: 描画＆入力基盤** | 完了 | `R16Uint` + 3-LUT 描画、1 万プロビンス実証、`Command` パターン、`F1` コンソール |
| **M2: 時間＆移動基盤** | 完了 | `GameClock`、8 バイト CSR 隣接グラフ、ゼロアロケーション `Pathfinder` |
| **M2.5: 汎用化＆コア分離** | 完了 | `SimCommand` / `AppCommand` 分離、最小 `Realm` ツリー、`ProvinceKind` + `flags_lut`、`scenario.json` と `data_hash` |
| **M3: 最小CLI＆基本戦術ループ** | 完了（M3a〜M3c） | M3a: `Fixed`・`SimRng`・`state_hash`・リプレイ・`gsg-cli`（`run` / `replay` / `validate`）。M3b: 海峡／通行不可取り込み・ユニット移動・戦争・占領。M3c: 整数ヒューリスティック・占領正規化・簡易戦闘・追放・GUI 戦闘表示 |
| **v0.1: 最小開発リリース基盤** | 次期 | `README.md`、GitHub Actions CI（push / PR 時は Linux で `test` / `clippy`。Windows の配布 zip 作成はタグ push と手動実行時のみ）、`assets/` 同梱パッケージの検証（`LICENSE` は外部公開前ゲートとして管理） |
| **M4a: 遊べる最小プロトタイプ** | 予定 | UI の土台（プレイヤー／開発者モード分離・最小デザイントークン・表記統一）、セーブ／ロード（ロード後および継続実行の `state_hash` 完全一致）、最小の資源・補充・部隊編成・勝敗判定、決定論 NPC AI、プレイヤー操作の GUI 統合、プロトタイプシナリオ（日本地図を流用した `assets/prototype/`、1 人対 AI で 1 局完走） |
| **M4b: データ駆動基盤** | 予定 | 変数スキーマ（Single Source of Truth）・UTF-8 順 `Token` 採番、`Fixed` 中置式評価器、宣言的 `Trigger / Effect` AST（イベント・ディシジョン）、静的検証拡張、ホットリロード（リプレイ／セーブ境界管理） |
| **M4c: AI エージェント連携** | 予定 | 長期自動検証（100 年オブザーバー：`gsg-cli observe`）、`crates/gsg-mcp`（MCP サーバー＋エージェント用スキル） |
| **Backlog: 拡張機能群（必要時昇格）** | 待機 | プロトタイプ開発で必要になった項目から順次昇格：データ駆動マップモード（Direct Realm/Vassal 等）＆国名配置、Mod Overlay（VFS）＆ i18n、海路・海軍・海峡封鎖、高度階層 AI、内蔵ツリー描画、コンテナ型変数（`List` / `Map`）、宣言的カスタム Mod UI、Mod 2 層化＆ Wasm サンドボックス |

### v0.1〜M4c 推奨実装順序（依存関係ベース）

1. **初手並列トラック**:
   - **v0.1（インフラ）**: CI と `README.md`・同梱パッケージ検証を整備し、以降の Step 分担の自動検証ゲートにする。Private リポジトリの Actions 無料枠を節約するため、push / PR 時の `test` / `clippy` は Linux ランナー（`eframe` / `wgpu` のビルドに必要な `pkg-config` 等の apt パッケージを導入）で回し、Windows ランナーでの配布 zip 作成はタグ push と手動実行（`workflow_dispatch`）時のみとする。
   - **M4a Step 1（`gsg-core` / `gsg-cli`）**: セーブ／ロード基盤（動的状態スナップショット `WorldSave` と継続実行 `state_hash` 一致テスト）を先行構築する。
   - **M4a Step 2（`gsg-app`）**: UI の土台（プレイヤーモード／開発者モード分離、`egui::Style` 最小デザイントークン、日本語表記統一）をコア非接触で並行整備する。
2. **M4a ゲームループ構築（直列）**:
   - **Step 3**: 最小の資源・補充・新規編成（`RecruitUnit`）と勝敗判定を `gsg-core` に追加する。
   - **Step 4**: 日次境界で動作する決定論 NPC AI を `gsg-core` に追加する。
   - **Step 5**: プレイヤー担当国の選択・操作制限・編成／宣戦ボタン・セーブ／ロード・終局画面を `gsg-app` に統合する。
   - **Step 6**: プロトタイプシナリオ `assets/prototype/` を作り、バランスを調整して 1 局通しプレイを検証する。マップは検証済みの日本地図を流用し、勢力分け・初期配置・ルールだけを変える（専用マップは試遊で必要と分かってから作る）。既存の `assets/`（回帰テストの基準）には手を加えない。
3. **M4b と M4c の展開**:
   - M4a のプレイテスト結果をもとに **M4b（データ駆動基盤）** のイベント・ディシジョン語彙を確定して実装する。
   - **M4c（`gsg-cli observe` と `gsg-mcp` 骨格）** は M4a 完了時点から M4b と並行着手でき、M4b 完了後にスキーマ・イベント検証ツールを統合して 100 年オブザーバー自動バランス調整ループを完成させる。

## 将来の方針（M4a〜M4c・Backlog 設計メモ）

**小規模プロトタイプ（数カ国・1 地域）を実際に遊んで必要になった機能から優先度を確定する。** 以下は各段階で守るべき設計境界である。

### UI 土台・セーブ／ロード・最小 NPC AI の境界（M4a）
- **UI モード分離**: プレイヤーモード（既定）と開発者モード（内部 ID・RGB・GPU 統計・デバッグ操作表示）の状態は `gsg-app` 側のみに持ち、`gsg-core` には一切漏らさない。色・余白等の最小デザイントークンは `egui::Style` に集約し、本格的なアートディレクションはゲームループ確立後に行う。
- **セーブ／ロードと決定論**: セーブファイルは静的マップを含めず**動的状態＋`data_hash`＋`state_hash`** のみを保持する。ロード直後の `state_hash` 一致だけでなく、**ロード後に継続実行した `state_hash` 列が無中断実行と完全一致すること**を不変条件とする。
- **決定論 NPC AI の実行境界**: AI の思考処理は `&World` から `Vec<SimCommand>` を返す純粋な決定論関数（`Fixed` 演算・ID 昇順タイブレークのみ）とし、状態変更は必ずコマンド検証を通す。`World::step()` 内の日次境界で AI 担当国を順次に評価・適用し、外部入力用の `ReplayLog` には AI の個別コマンドを積まない（AI 担当フラグの変更 `SetRealmAi` のみを記録する）。

### 変数システムとアクセス境界（M4b）
- スカラー型は `Fixed` / `Bool` / `Token`（インターン ID）/ `EntityRef`（`RealmId` 等）に限定する。任意の `String` と `f32`/`f64` はロジック変数に入れない。カスタム変数のストアは決定論のため `BTreeMap` とする。
- 型・`default`・`min`/`max`・`access`（`readwrite` / `readonly` / `internal`）は**値ではなく変数スキーマ（宣言側）**に持たせ、ロード時と `gsg-cli validate` で静的検証する。
- `gsg-core` の組み込み状態（`realm.parent`、`state.owner` 等）も同じスキーマテーブルに `readonly` として登録し、変更は `SimCommand`（および検証付き `Effect`）経由に限る。
  - **二重持ち禁止（Single Source of Truth）**: スキーマテーブルが持つのは名前・型・`readonly` などのメタデータと読み取りディスパッチだけとし、値の実体は `World` の既存フィールドを直接参照する。
- **Token の採番**: 全データ読み込み後に Token 文字列を UTF-8 バイト順でソートしてから採番する。ファイルや Mod の読み込み順で ID と `state_hash` が変わらないようにする。
- 外部クレートなしの小さな `Fixed` 中置式評価器（`x = (y + z) * 2`）。ロード時に AST 化、再帰禁止、ステップ数上限付き。読み取り側で `sum` / `count` / `any` / `all` / `reduce` に対応。
  - **0 除算・ステップ上限超過**: 黙って丸めず `Err` で評価を中断し、エラーとして記録・報告する。
- **ホットリロード境界**: データ再読み込みで `data_hash` が変化した場合は新しいリプレイセッションの開始境界として扱い、既存のカスタム変数は新スキーマに対して整合検査（ステージング適用、失敗時は直前の `World` を維持）を行う。

### AI エージェント連携と長期オブザーバー（M4c）
- MCP サーバーは新規クレート `crates/gsg-mcp`（Layer 3 の薄いクライアント）として分離し、`gsg-core` には通信・非同期依存を持ち込まない。
- 100 年オブザーバーの集計ロジックは `gsg-cli observe` と `gsg-mcp` で共有し、複数シードの勝率・決着日数・経済異常・式評価 `Err` 件数・`ms/year` を決定論的に再現可能な JSON で出力する。

### Backlog 設計メモ（必要になったものから昇格）
- **データ駆動マップモード・Mod Overlay・海路**: Direct Realm / Vassal 色分けや変数ヒートマップの LUT 投影、VFS による ID 単位パッチ合成と `loc/*.json` 多言語化、`adjacencies.json` の `through` を用いた海峡封鎖・海軍移動は、プロトタイプの規模拡大に伴い必要になった時点で昇格させる。
- **コンテナ・ツリー描画・宣言的 Mod UI**:
  - ネスト可能な `List(Vec<VarValue>)` と `Map(BTreeMap<MapKey, VarValue>)`（最大ネスト深度・要素数上限・安定ソート付き）。
  - 内蔵ツリー描画: 汎用図形ツールではなく「型付きノード＋有向エッジ＋階層自動レイアウト（手動座標上書き可）」を `egui::Painter` で実装。Realm 階層の閲覧から始め、国家方針・技術ツリー・Mod 編集へ広げる。
  - 宣言的カスタム Mod UI: `egui` の自動レイアウト（`vstack` / `hstack` / `collapsible`）、UI ローカル状態と `SimCommand` の分離、副作用なしの純粋式バインディング。
- **Mod の 2 層構成とセキュリティ**:
  - 実行基盤は 1 本に統一し、入り口を上位互換の 2 層にする: 第 1 層「簡易モード」（宣言的 TOML/JSON＋GUI エディタ）、第 2 層「フルモード」（高度な式・カスタム UI・将来的な Wasm サンドボックス）。
  - セキュリティ原則: OS I/O・ネットワーク・時刻は完全遮断（決定論と同じ境界）、Fuel／要素数／ネスト深度の上限、Mod ローダーのパストラバーサル防止、パーサと評価器での `unsafe` 禁止。
  - **Wasm の浮動小数**: 昇格時点で「ロード時に浮動小数命令を含むモジュールを拒否（`i64` の `Fixed` のみ許可）」か「NaN 正規化を有効化」のどちらかに固定する。
