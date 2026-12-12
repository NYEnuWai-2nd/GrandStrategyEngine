# GrandStrategyEngine 全体アーキテクチャ設計書

**GrandStrategyEngine** は、Rust（`eframe` + `wgpu` + `egui`）で構築する超軽量・完全決定論・AIエージェント連携対応の汎用2Dグランドストラテジーエンジンです。

UI・GPUに一切依存しないシミュレーションコア（`crates/gsg-core`）を中心に据え、デスクトップGUI・マップ生成/自動バリデータ・AIエージェント連携（CLI / MCP）をすべて薄いクライアントとして分離する**3層アーキテクチャ**を採用します。

## 全体アーキテクチャ図

```mermaid
flowchart TB
    subgraph Data["Layer 1: Data & Mod Layer (assets/ & mods/)"]
        D1["シナリオ・暦・UI定義 (scenario.json) [M2.5]"]
        D2["マップ・トポロジー定義 (ID画像 / adjacencies.json / ProvinceKind) [M1-M2 -> M2.5]"]
        D3["イベント・ディシジョン (Trigger / Effect AST) [M4]"]
        D4["i18n & Mod Overlay (loc/*.json / VFSパッチ合成) [M5]"]
    end

    subgraph Core["Layer 2: Simulation Core (crates/gsg-core / UI・GPU非依存・完全決定論)"]
        C1["World State: 政治階層 (Realmツリー) & 地理区画 (State/Province) [M1 -> M2.5]"]
        C2["Topology Graph & Pathfinder (8B CSR [M2済] + ProvinceKind海/通行不可 [M2.5])"]
        C3["Determinism基盤 (GameClock(tick/暦のみ) [M2->M2.5] / Tick状態i64固定小数点 / PRNG / Checksum [M3])"]
        C4["SimCommand Bus & リプレイログ ((Tick, SimCommand) + 正規化データハッシュ) [M1 -> M2.5/M3]"]
        C5["Systems & Modifier計算 (移動・占領・戦闘・経済・外交・AST) [M3-M4]"]
        C6["In-Game NPC AI (Utility AI / 階層プランナー) [M5]"]
    end

    subgraph Frontends["Layer 3: Frontends & Tooling (すべて gsg-core の薄いクライアント)"]
        F1["crates/gsg-app (eframe + wgpu + egui / TickDriver / AppCommand / map_mode / flags_lut) [M1-M2 -> M2.5]"]
        F2["crates/gsg-mapgen (マップ生成・自動バリデータ・海プロビンス再変換) [M1 -> M2.5/M3]"]
        F3["crates/gsg-cli (最小ヘッドレス実行 [M3] -> MCP & 100年オブザーバー [M4])"]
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

    A1 <--> F1
    A2 <--> F3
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
- **国家モードの描画仕様**: 国家モードでは `top_realm(owner)` の色で塗ります（傀儡国・従属国は宗主国と同色になり、HUDツールチップで直接所有者と宗主の両方を表示）。直接の支配者ごとに色分けする「Direct Realm / Vassal マップモード」は M4〜M5 のデータ駆動マップモードで追加します。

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
- **対象外**: ロード時に一度だけ計算する重心や幾何補助データは既存の `f32`/`f64` のまま維持し、エッジコストのみ既存の整数表現を保ちます。

## レイヤー別責務と実装ステータス

ステータス凡例: **実装済 (M1–M2)** / **次期リファクタ (M2.5)** / **拡張予定 (M3–M5)**

### Layer 1: Data & Mod Layer（`assets/` & `mods/`）

| コンポーネント | ステータス | 役割・設計方針 |
| :--- | :--- | :--- |
| シナリオ・暦・UI定義 | 次期リファクタ (M2.5) | `scenario.json` で独自暦（`month_days`）、UIラベル、ルール定数をデータ駆動化 |
| マップ・トポロジー定義 | M1–M2 → M2.5 | プロビンスID画像と `adjacencies.json`（済）＋ `ProvinceKind` による海・通行不可対応＆HoI4マップ再変換（M2.5） |
| イベント・ディシジョン | 拡張予定 (M4) | 宣言的 `Trigger / Effect AST`。静的検証可能で、人間・AIエージェント双方が安全に生成可能 |
| i18n & Mod Overlay | 拡張予定 (M5) | `loc/*.json` による多言語化と、VFSによるID単位パッチ合成（Mod間競合回避・ホットリロード） |

### Layer 2: Simulation Core（`crates/gsg-core`）

| コンポーネント | ステータス | 役割・設計方針 |
| :--- | :--- | :--- |
| World State（政治階層 & 地理区画） | M1 → M2.5 | 政治階層（`RealmId` + `parent`、循環/存在検証）と地理区画（`State` / `Province`）を分離管理。`top_realm` / `same_top_realm` 提供 |
| Topology Graph & Pathfinder | M2済 → M2.5 | 8B CSR隣接グラフ・ゼロアロケーション探索（M2済）＋ `ProvinceKind` による海/陸/通行不可の経路制御（M2.5） |
| Determinism基盤 | M2済 → M2.5/M3 | `GameClock`（M2.5で `tick`/暦のみに純粋化）＋ Tick更新状態の `i64` 固定小数点・決定論PRNG・State Checksum（M3） |
| SimCommand Bus & リプレイログ | M1 → M2.5/M3 | `SimCommand` のみを受け付け、`World::step()` で進行。`(Tick, SimCommand)` と正規化データハッシュを記録 |
| Systems & Modifier計算 | 拡張予定 (M3–M4) | 移動・占領・戦闘・経済・外交・AST実行。日次/月次更新と Dirty Flag キャッシュによる計算量抑制 |
| In-Game NPC AI | 拡張予定 (M5) | Utility AI（効用評価）＋階層プランナー（国家戦略→戦域→ユニット）。毎Tick高速・完全決定論で動作 |

### Layer 3: Frontends & Tooling（Thin Clients）

| クレート | ステータス | 役割・設計方針 |
| :--- | :--- | :--- |
| `crates/gsg-app` | M1–M2 → M2.5 | `eframe` + `wgpu` + `egui` GUI。3-LUT＋`flags_lut`＋`map.wgsl`、`TickDriver`（`speed`/`paused`）、`AppCommand`・`map_mode` 管理、2段コンソール |
| `crates/gsg-mapgen` | M1 → M2.5/M3 | テストマップ生成＋HoI4海プロビンス再変換（M2.5）、1pxゴミ領域・孤立プロビンス・隣接/重心異常の自動バリデータ（M3） |
| `crates/gsg-cli` & `gsg-mcp` | M3 → M4 | M3で最小ヘッドレスCLI（`gsg-cli run --ticks N --cmd "..." --json`）を導入。M4でMCPサーバー・100年オブザーバー・スキルへ拡張 |

### 利用者（Actors / 3層アーキテクチャの外部）

- **人間プレイヤー / Mod・シナリオ制作者**: GUIでのプレイテスト、コンソールデバッグ、マップ画像・シナリオJSONの設計とバランス確認。
- **外部AIエージェント（Claude Code / Codex / Antigravity）**: M3から最小CLIでヘッドレス検証を自動化し、M4以降はMCP経由でマップ検証・イベント生成・100年オブザーバー戦による自動バランス調整を実行。

## 1 Tick 決定論パイプライン

1. **入力収集**: UI操作・再生制御（`AppCommand` / `TickDriver`）は `gsg-app` 側で完結。シミュレーション入力のみ `Vec<SimCommand>` へ正規化。
2. **検証・記録**: `SimCommand Bus` で妥当性を検証して適用し、正規化データハッシュ付きセッションの `(Tick, SimCommand)` ログへ記録。
3. **決定論ステップ実行 (`World::step()`)**: `GameClock` の `tick` を進め、毎Tick処理（移動・占領・戦闘）→ 周期処理（月次経済・イベントTrigger評価）→ Dirty Flag が立ったキャッシュのみ再計算。
4. **差分出力**: `gsg-app` は変化したLUTのみGPUへ再転送して描画。ヘッドレスCLI実行時は状態・経路・メトリクス・State Checksum をJSON出力。

## 開発ロードマップと M2.5 実装順序

| マイルストーン | 状態 | 主なスコープ |
| :--- | :--- | :--- |
| **M1: 描画＆入力基盤** | 完了 | `R16Uint` + 3-LUT描画、1万プロビンス実証、`Command` パターン、`F1` コンソール |
| **M2: 時間＆移動基盤** | 完了 | `GameClock`、8バイトCSR隣接グラフ、ゼロアロケーション `Pathfinder` |
| **M2.5: 汎用化＆コア分離** | 完了 | 下記 4 ステップで段階実装（1→2は直列、3と4は並列可） |
| **M3: 最小CLI＆ゲームループ** | M3a・M3b 完了 / M3c 次期 | M3a: `gsg-cli`（run/replay/validate）・`Fixed`・決定論PRNG・`state_hash`・リプレイ。M3b: 海峡取り込み・ユニット移動・戦争状態・占領。M3c: 簡易戦闘 |
| **M4: MCP連携＆スクリプト基盤** | 予定 | `gsg-mcp`（MCPサーバー＋エージェント用スキル）、100年オブザーバー自動検証、Trigger/Effect AST、ホットリロード（リプレイセッション境界管理） |
| **M5: NPC AI＆エコシステム** | 予定 | ゲーム内Utility AI、Mod Overlay（VFS）、i18n、データ駆動マップモード（Direct Realm/Vassal等）・国名配置、コンテナ型変数・ツリー描画・宣言的 Mod UI（下記「将来の方針」） |
| **M6: Mod 2層化＆サンドボックス** | 構想 | 簡易モード／フルモードの2層 Mod、将来的な Wasm サンドボックス（下記「将来の方針」） |

### M2.5 推奨実装順序（依存関係ベース）

1. **Step 1（直列）: `SimCommand` / `AppCommand` 分離** — `map_mode`・`speed`・`paused` を `gsg-app`（`TickDriver`）へ移管、`World::step()` 化、コンソール2段パーサー導入。
2. **Step 2（直列）: 最小 `Realm` ツリー導入** — `CountryId` → `RealmId` + `parent`、循環/存在チェック、`top_realm` / `same_top_realm` 追加、`State` は地理区画として維持。
3. **Step 3（並列可）: `ProvinceKind` 対応** — 陸/海/湖/通行不可の種別導入、`flags_lut` 追加＋`map.wgsl` 更新、HoI4マップの海プロビンス再変換。
4. **Step 4（並列可）: `scenario.json` 導入** — 独自暦（`month_days`）・UIラベルのデータ駆動化、正規化データハッシュの計算基盤。

## 将来の方針（M4〜M6 設計メモ）

M3c までには混ぜない。M4 以降の設計インプットとして記録する。**M3c 完了時点で小さな実験用プロトタイプ（数カ国・1 地域）をエンジン上で作り始め**、実際に必要になった機能から M4・M5 の範囲を確定する。

### 変数システムとアクセス境界（M4）
- スカラー型は `Fixed` / `Bool` / `Token`（インターン ID）/ `EntityRef`（`RealmId` 等）に限定する。任意の `String` と `f32`/`f64` はロジック変数に入れない。ストアは決定論のため `BTreeMap`。
- 型・`default`・`min`/`max`・`access`（`readwrite` / `readonly` / `internal`）は**値ではなく変数スキーマ（宣言側）**に持たせ、ロード時と `gsg-cli validate` で静的検証する。
- gsg-core の組み込み状態（`realm.parent`、`state.owner` 等）も同じスキーマテーブルに `readonly` として登録し、変更は `SimCommand` 経由に限る。
  - **二重持ち禁止（Single Source of Truth）**: スキーマテーブルが持つのは名前・型・`readonly` などのメタデータと読み取りディスパッチだけ。値の実体は `World` の既存フィールドを直接参照する。
- **Token の採番**: 全データ読み込み後に Token 文字列を UTF-8 バイト順でソートしてから採番する（または `state_hash` には ID ではなく文字列を書く）。Mod の読み込み順で ID が変わらないようにする。
- 外部クレートなしの小さな `Fixed` 中置式評価器（`x = (y + z) * 2`）。ロード時に AST 化、再帰禁止、ステップ数上限付き。読み取り側で `sum` / `count` / `any` / `all` / `reduce` に対応。
  - **0 除算・ステップ上限超過**: 黙って丸めず `Err` で評価を中断し、ログに出す（M4 着手時に詳細を確定）。

### コンテナ・ツリー描画・宣言的 Mod UI（M5）
- ネスト可能な `List(Vec<VarValue>)` と `Map(BTreeMap<MapKey, VarValue>)` を追加（最大ネスト深度・要素数上限・安定ソート付き）。
- 内蔵ツリー描画: 汎用図形ツールではなく「型付きノード＋有向エッジ＋階層自動レイアウト（手動座標上書き可）」を `egui::Painter` で実装。Realm 階層の閲覧から始め、国家方針・技術ツリー・Mod 編集へ広げる。
- 宣言的カスタム Mod UI: egui の自動レイアウト（vstack / hstack / collapsible）、UI ローカル状態と `SimCommand` の分離、副作用なしの純粋式バインディング。

### Mod の 2 層構成とセキュリティ（M4〜M6）
- 実行基盤は 1 本に統一し、入り口を上位互換の 2 層にする: 第 1 層「簡易モード」（宣言的 TOML/JSON＋GUI エディタ）、第 2 層「フルモード」（高度な式・カスタム UI・将来的な Wasm サンドボックス）。
- セキュリティ原則: OS I/O・ネットワーク・時刻は完全遮断（決定論と同じ境界）、Fuel／要素数／ネスト深度の上限、Mod ローダーのパストラバーサル防止、パーサと評価器での `unsafe` 禁止。
- **Wasm の浮動小数**: M6 時点で「ロード時に浮動小数命令を含むモジュールを拒否（`i64` の `Fixed` のみ許可）」か「NaN 正規化を有効化」のどちらかに固定する。
