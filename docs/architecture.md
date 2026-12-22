# GrandStrategyEngine 全体アーキテクチャ設計書

**GrandStrategyEngine** は、Rust（`eframe` + `wgpu` + `egui`）で構築する超軽量・完全決定論・AIエージェント連携対応の汎用2Dグランドストラテジーエンジンです。

UI・GPUに一切依存しないシミュレーションコア（`crates/gsg-core`）を中心に据え、デスクトップGUI・マップ生成/自動バリデータ・AIエージェント連携（CLI / MCP）をすべて薄いクライアントとして分離する**3層アーキテクチャ**を採用します。

## 全体アーキテクチャ図

```mermaid
flowchart TB
    subgraph Data["Layer 1: Data & Mod Layer (assets/ & mods/)"]
        D1["シナリオ・暦・ルール・UIラベル (scenario.json) [M2.5-M3c済]"]
        D2["マップ・トポロジー (ID画像 / adjacencies.json / ProvinceKind / units.json) [M1-M3b済]"]
        D3["イベント・ディシジョン (Trigger / Effect AST) [M4b-2] / 部隊の種類・地形・資源の定義 [M4d]"]
        D4["文言の表 (loc/ja.json・loc/en.json) [M4d/英語対応済] / Mod Overlay (VFSパッチ合成) [Backlog]"]
    end

    subgraph Core["Layer 2: Simulation Core (crates/gsg-core / UI・GPU非依存・完全決定論)"]
        C1["World State: 政治階層 (Realmツリー) & 地理区画 (State/Province) & ユニット・戦争・戦闘 [M1-M3c済]"]
        C2["Topology Graph & Pathfinder (8B CSR / 整数ヒューリスティック / 海峡・通行不可) [M2-M3c済]"]
        C3["Determinism基盤 (GameClock / Fixed / SimRng / state_hash / data_hash) [M3a済] + セーブ/ロード [M4a済]"]
        C4["SimCommand Bus & リプレイログ ((Tick, SimCommand) + data_hash) [M3a済]"]
        C5["Systems (移動・占領・戦闘 [M3済] / 資源・編成・勝敗 [M4a済] / 変数・式 [M4b-1] / AST [M4b-2] / 部隊の種類・地形・複数資源 [M4d])"]
        C6["In-Game NPC AI (日次・決定論 [M4a済] / 必要兵力に揃えた判断 [M4a Step 7] / AI 方針のデータ化 [M4b-1] / 階層プランナー [Backlog])"]
    end

    subgraph Frontends["Layer 3: Frontends & Tooling (すべて gsg-core の薄いクライアント)"]
        F1["crates/gsg-app (eframe + wgpu + egui / TickDriver / AppCommand / UI Rev4 / 国名ラベル・初回ガイド・効果音・英語対応・外交 GUI [M5–M6・Wave 1 済])"]
        F2["crates/gsg-mapgen (マップ生成・HoI4変換・海峡/通行不可取り込み) [M1-M3b済]"]
        F3["crates/gsg-cli (run / replay / validate [M3a済] / observe [M4c-1])"]
        F4["crates/gsg-mcp (MCPサーバー) [M4c-2済]"]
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
- **外交マップの実装（M7b）**: マップモードの型は `gsg-app` の `MapView`（コアの `MapMode` と外交マップ）で、`gsg-core` には外交マップの概念を入れません。`ui/diplomacy_map.rs` の `Scene` が、中心の国から見た関係・線の端の位置・元になった関係の写しを持ち、関係か領土が変わったときだけ作り直します。宣戦や同盟では `World::lookup_dirty` が立たないためです。色と包囲網の番号は表示用の LUT にだけ入れます（番号は `hierarchy` の `flags` 列の上位 8 bit）。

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

### 5. ゲームの方針とエンジンの方針の分離

「手軽さ」はゲーム（シナリオ）の基準であり、エンジンの機能を採用するかどうかの基準にはしない（2026-12-22 決定）。

| 対象 | 基準 |
| :--- | :--- |
| 日本シナリオ（日本 8 地方・シンプル） | 新しいルールは画面上で 1 行で説明でき、1 局 10〜15 分で終わる。操作の手数を増やさない |
| エンジン（`gsg-*`） | 複数の型のゲームで使える汎用部品なら採用する。特定のゲームの概念（工場・POP・人物など）は Rust に直書きせず、シナリオのデータで定義する |

汎用部品は、使わないシナリオに負担を掛けないことを条件に入れる。

- **計算**: 部品がデータで定義されていなければ、定義の有無を見るだけで処理を抜け、県・国・部隊を走査しない（`rules.diplomacy` と同じ方式）。
- **RAM**: 使わない項目を県や部隊の構造体に常に持たせず、使うシナリオだけ領域を確保する。
- **確認**: 部品を足すたびに、既存シナリオの `data_hash`・対局結果（`end_state_hash`）・速度が変わらないことを確かめる。
- **Web 版のサイズ**: 使わない部品のコードも wasm には入る。CI の警告基準（3.5 MiB）で監視し、超えるようになったらビルド時に外せるようにする。

## レイヤー別責務と実装ステータス

ステータス凡例: **実装済 (M1–M4a、M4c-1、M4b-1、M4d、M4b-2、M4c-2、M5、M6、Wave 1)** / **Backlog（必要時昇格）**

### Layer 1: Data & Mod Layer（`assets/` & `mods/`）

| コンポーネント | ステータス | 役割・設計方針 |
| :--- | :--- | :--- |
| シナリオ・暦・ルール・UI定義 | 実装済 (M2.5–M4a) | `scenario.json` で独自暦（`month_days`）、UIラベル、乱数シード、移動・戦闘ルール定数をデータ駆動化。資源・勝敗・AI ルールを M4a で追加。陣営ごとの AI 方針 `ai_profiles`（固定値と倍率）を M4b-1 で追加 |
| マップ・トポロジー定義 | 実装済 (M1–M3b) | プロビンスID画像、`adjacencies.json`（海峡・`blocked`・`through`）、`ProvinceKind`、初期ユニット `units.json`。HoI4 変換は海峡・通行不可州まで取り込み |
| イベント・ディシジョン | 実装済 (M4b-2) | 宣言的 `Trigger / Effect AST`。静的検証可能で、人間・AIエージェント双方が安全に生成可能 |
| ルール部品（部隊の種類・地形・資源） | 実装済 (M4d) | `unit_types.json`・`terrains.json`・`resources.json` で部隊・地形補正・資源を宣言。未指定のシナリオは現在の歩兵 1 種・全体共通の防御補正・資源 1 種として扱う |
| i18n & Mod Overlay | 英語対応済 / Mod Overlay は Backlog | 日本語・英語の UI / シナリオ `loc/en.json`・OS/ブラウザ言語自動判定・メニュー切替を実装済（`labels` による用語上書き含む）。VFSによるID単位パッチ合成（Mod間競合回避・ホットリロード）は Backlog |

### Layer 2: Simulation Core（`crates/gsg-core`）

| コンポーネント | ステータス | 役割・設計方針 |
| :--- | :--- | :--- |
| World State（政治階層 & 地理区画） | 実装済 (M1–M3c) | 政治階層（`RealmId` + `parent`、循環/存在検証）と地理区画（`State` / `Province`）を分離管理。ユニット・戦争・戦闘・占領（戦争中の陣営間にのみ存在する不変条件） |
| Topology Graph & Pathfinder | 実装済 (M2–M3c) | 8B CSR隣接グラフ・ゼロアロケーション A*、整数ヒューリスティック（一貫性保証）、`ProvinceKind` と海峡・`blocked` による経路制御 |
| Determinism基盤 | 実装済 (M3a・M4a) | `GameClock`、`Fixed`（1/1000 の `i64`）、`SimRng`、`state_hash`（動的状態のみ）、`data_hash`（静的データのみ）。M4a でセーブ／ロード（ロード後の継続実行まで `state_hash` 一致） |
| SimCommand Bus & リプレイログ | 実装済 (M3a) | `SimCommand` のみを受け付け、`World::step()` で進行。`(Tick, SimCommand)` と `data_hash` を記録。AI の個別行動は記録しない（M4a） |
| Systems | 実装済 (M3・M4a) → M4b-1 / M4b-2 / M4d | 移動・占領・戦闘・回復・追放（M3）、資源・補充・編成・勝敗（M4a）、変数スキーマ・式（M4b-1）、AST 実行（M4b-2）、部隊の種類・地形補正・複数資源（M4d） |
| In-Game NPC AI | 実装済 (M4a) → M4a Step 7 / M4b-1 / Backlog | M4a で日次・決定論の単層 AI（`&World -> Vec<SimCommand>`）。M4a Step 7 で局地攻撃の割り当てを戦闘ルールから求めた必要兵力に揃え（宣戦判断は総兵力と必要兵力の比の単純な式）、M4b-1 で陣営ごとの AI 方針（固定値と倍率）と判断理由の出力（`--dump-ai`）を足す。条件つきの判断は M4b-2 の `ai_weight`。階層プランナー（国家戦略→戦域→ユニット）は Backlog |

### Layer 3: Frontends & Tooling（Thin Clients）

| クレート | ステータス | 役割・設計方針 |
| :--- | :--- | :--- |
| `crates/gsg-app` | 実装済 (M1–M6・Wave 1) | `eframe` + `wgpu` + `egui` GUI。3-LUT＋`flags_lut`＋`map.wgsl`、`TickDriver`、`AppCommand`、2段コンソール、ユニット・戦闘表示、UI Rev4、M5c 国名ラベル・初回ガイド、合成＆WAV/OGG 効果音、日本語／英語対応、M6 外交 GUI、Wave 1 最適化（外交パネルの `DiplomacySnapshot` 共有・`country_labels` 高速化＆再生中 4 Hz 間引き） |
| `crates/gsg-mapgen` | 実装済 (M1–M3b) | テストマップ生成、HoI4 Mod マップ変換（海・湖・海峡・通行不可州） |
| `crates/gsg-cli` | 実装済 (M3a–M4a) → M4b-1 / M4c-1 | `run`（`--cmd` / `--checksum-every` / `--replay-out` / `--dump-units` / `--dump-battles`）、`replay`、`validate`。M4a でセーブ／ロードと AI 指定（`--player` / `--ai-all`）、M4c-1 で `observe`（勝率集計）、M4c-2 で `observe` の長期化（`--years`・`--jobs`・`--timeline`・バランスの基準と終了コード 4）、M4b-1 で `--dump-ai` |
| `crates/gsg-mcp` | 実装済 (M4c-2) | MCP サーバー。`gsg-core` に通信・非同期依存を持ち込まない |

### 利用者（Actors / 3層アーキテクチャの外部）

- **人間プレイヤー / Mod・シナリオ制作者**: GUIでのプレイテスト、コンソールデバッグ、マップ画像・シナリオJSONの設計とバランス確認。
- **外部AIエージェント（Claude Code / Codex / Antigravity）**: `gsg-cli` でヘッドレス検証を自動化し、M4c-1 で勝率集計、M4c-2 以降は MCP 経由でマップ検証・イベント生成・100年オブザーバー戦による自動バランス調整を実行。

## 1 Tick 決定論パイプライン

1. **入力収集**: UI操作・再生制御（`AppCommand` / `TickDriver`）は `gsg-app` 側で完結。シミュレーション入力のみ `Vec<SimCommand>` へ正規化。
2. **検証・記録**: `SimCommand Bus` で妥当性を検証して適用し、正規化データハッシュ付きセッションの `(Tick, SimCommand)` ログへ記録。
3. **決定論ステップ実行 (`World::step()`)**: `GameClock` の `tick` を進め、毎Tick処理（戦闘解決 → 移動・占領）→ 日次処理（兵力回復、M4a で資源収入・NPC AI）→ 周期処理（M4b-2 でイベントTrigger評価）→ Dirty Flag が立ったキャッシュのみ再計算。
4. **差分出力**: `gsg-app` は変化したLUTのみGPUへ再転送して描画。ヘッドレスCLI実行時は状態・経路・メトリクス・State Checksum をJSON出力。

## 開発ロードマップ

M1〜M3c で描画・政治／地理分離・完全決定論基盤・ヘッドレス CLI・移動／戦争／占領／簡易戦闘までが完了し、v0.1 と M4a Step 1〜6 で CI・セーブ／ロード・資源・編成・勝敗・決定論 NPC AI・プレイヤー操作・4 陣営のプロトタイプシナリオまでが完了している。M6 までは小さな実験用プロトタイプ（数カ国・1 地域）をエンジン上で実際に動かして遊び、必要になった機能から優先的に実装してきた。M7 からは、複数の型のゲームを作れるエンジンにするための汎用部品と、それを試す見本シナリオを進める。

**計画の正本は本書の「開発ロードマップ」と「将来の方針」の 2 節とする**（ロードマップ改訂 2.1、2026-12-14。M7 以降は 2026-12-22 に追加）。`docs/roadmap_proposal.md` は改訂の経緯と各段階の範囲・DoD の詳細を置く参考資料で、本書と食い違うときは本書に従う。下の表は M4a 以降を番号順ではなく実行する順に並べている。

| マイルストーン | 状態 | 主なスコープ |
| :--- | :--- | :--- |
| **M1: 描画＆入力基盤** | 完了 | `R16Uint` + 3-LUT 描画、1 万プロビンス実証、`Command` パターン、`F1` コンソール |
| **M2: 時間＆移動基盤** | 完了 | `GameClock`、8 バイト CSR 隣接グラフ、ゼロアロケーション `Pathfinder` |
| **M2.5: 汎用化＆コア分離** | 完了 | `SimCommand` / `AppCommand` 分離、最小 `Realm` ツリー、`ProvinceKind` + `flags_lut`、`scenario.json` と `data_hash` |
| **M3: 最小CLI＆基本戦術ループ** | 完了（M3a〜M3c） | M3a: `Fixed`・`SimRng`・`state_hash`・リプレイ・`gsg-cli`（`run` / `replay` / `validate`）。M3b: 海峡／通行不可取り込み・ユニット移動・戦争・占領。M3c: 整数ヒューリスティック・占領正規化・簡易戦闘・追放・GUI 戦闘表示 |
| **v0.1: 最小開発リリース基盤** | 完了 | `README.md`、GitHub Actions CI（push / PR 時は Linux で `test` / `clippy`。Windows の配布 zip 作成はタグ push と手動実行時のみ）、`assets/` 同梱パッケージの検証（`LICENSE` は外部公開前ゲートとして管理） |
| **M4a: 遊べる最小プロトタイプ** | 完了（Step 1〜7。Step 7 の残りは 2026-12-14 に実装） | UI の土台（プレイヤー／開発者モード分離・最小デザイントークン・表記統一）、セーブ／ロード（ロード後および継続実行の `state_hash` 完全一致）、最小の資源・補充・部隊編成・勝敗判定、決定論 NPC AI、プレイヤー操作の GUI 統合、プロトタイプシナリオ（日本地図を流用した `assets/prototype/`、1 人対 AI で 1 局完走）。**Step 7（仕上げ）**: プレイヤー陣営の脱落時の敗北画面・重なった部隊の一括選択・移動できない理由の区別・自動一時停止・README の更新（以上 `b578d05` で完了）、戦闘ルールから必要兵力を求める関数を AI の局地攻撃と GUI の攻撃予測で使うこと、脱落（陸地 0 かつ部隊 0）の定義の統一と `WorldEvent::RealmEliminated`（以上 2026-12-14 に完了）。AI 同士の勝率は DoD にせず報告事項とする |
| **M4c-1: 勝率集計** | 完了（2026-12-14） | `gsg-cli observe` の最小版。複数シードの AI 対 AI の勝者・終局理由・決着日数・勢力ごとの生存と最大支配数・戦争の一覧を決定論的に再現可能な JSON で出す |
| **M4b-1: 変数・式・AI 方針** | 完了（2026-12-14） | 変数スキーマ（Single Source of Truth）・UTF-8 順 `Token` 採番、`Fixed` 中置式評価器、静的検証拡張、名前空間 `resource.<id>`・`realm.resource.<id>`・`unit_type.<id>`・`terrain.<id>` の予約、陣営ごとの AI 方針 `ai_profiles`（固定値と、必要兵力に掛ける余裕の倍率に限る）と判断理由の出力 `--dump-ai`。書き方は `docs/m4b1_reference.md` |
| **M4d: ルール部品のデータ化** | 完了（2026-12-14。文言の表は一部。書き方は `docs/m4d_reference.md`、見本は `assets/examples/fictional_continent/`） | 部隊の種類・地形補正・複数資源の宣言、文言の表 `loc/ja.json`（Backlog B2 の一部を昇格）、地図上の兵力と攻撃予測の表示の拡張（地形と部隊の種類を含める）。軍の編成は Backlog B10。完了条件は「日本地図以外の小さなシナリオを Rust の変更なしにデータだけで作れる」こと |
| **M4b-2: イベント・ディシジョン** | 実装済（`docs/m4b2_reference.md`） | 宣言的 `Trigger / Effect` AST（イベント・ディシジョン）、AI の選択重み `ai_weight`（条件つきの AI の判断もここで書く）、データの読み直し（失敗時ロールバック、`data_hash` 変化時はリプレイ記録を打ち切る） |
| **M4c-2: AI エージェント連携** | 実装済（`observe --years/--jobs/--timeline/--max-*`、`crates/gsg-mcp`、`docs/agent_skills/gsg-balance`） | 長期自動検証（100 年オブザーバー：`gsg-cli observe` の拡張）、`crates/gsg-mcp`（MCP サーバー＋エージェント用スキル） |
| **M5: 首都と要衝・割譲講和・国名ラベル・初回ガイド・UI Rev4・効果音（v0.2.0）** | 完了 | 修正値レイヤー（`data/modifiers.json`）・州タグ・`on_actions`・構造化診断ログ・勝利点と臨時首都、県ごとの所有と割譲講和・停戦・講和提案と受諾見込み、国家モードの国名ラベル・結果共有カードの国名・初回操作ガイド（3 枚）、UI Rev4（3 段階紙面トーン・統一インスペクトカード・新ブランド）、合成＆WAV/OGG 効果音 |
| **M6: 外交（防衛同盟と包囲網）・日本 8 地方シナリオ・英語対応・Wave 1 性能最適化** | 完了 | `rules.diplomacy` を持つシナリオ限定の防衛同盟・包囲網・非再帰自動参戦（セーブ v10）、日本 8 地方シナリオ（57 県・8 陣営・外洋航路 6 本）、英語 UI／シナリオ `loc/en.json`・自動言語判定、AI 降伏、Wave 1 最適化（`DiplomacySnapshot` 共有・`country_labels` ビット等価高速化＆再生中 4 Hz 間引き） |
| **M7: 汎用部品と HoI4 風の見本シナリオ「日本・本格」（仮称）** | M7a・M7a-2・M7b・M7c-1・M7c-2・M7d-1 と、M7d-2 の Core 完了。次は M7d-2 の画面 | M7a 土台の修正 → M7a-2 首都陥落のデバフの修正 → M7b 外交マップ → M7c-1 県・ステート・相手国への効果 → M7c-2 数値と修正値 → M7d プロジェクトと施設 → M7e 見本シナリオ。範囲と依存関係は下の「M7 の段階と依存関係」 |
| **戦国シナリオ** | M7 の後 | 番号と範囲は未定。以前は M7 の候補だった |
| **Backlog: 拡張機能群（必要時昇格）** | 待機 | プロトタイプ開発で必要になった項目から順次昇格：データ駆動マップモード（Direct Realm/Vassal 等）、Mod Overlay（VFS）、海路・海軍・海峡封鎖、高度階層 AI、内蔵ツリー描画、コンテナ型変数（`List` / `Map`）、宣言的カスタム Mod UI、Mod 2 層化＆ Wasm サンドボックス、ホットリロードのリプレイ／セーブ境界管理（B9）、軍の編成（B10） |

### M7 の段階と依存関係

5 段階（M7a〜M7e）の順番と、M7a の直後に M7a-2 を入れることは 2026-12-22 に決定した。M7c を M7c-1（効果）と M7c-2（数値と修正値）に分けることも、同じ日に決定した。各段階の呼び名と、施設・領有の単位・戦争の目標・遷都をどの段階に入れるかは提案で、各段階の指示書を書くときに確定する。

| 段階 | 範囲 | 依存 | 完了の目安 |
| :--- | :--- | :--- | :--- |
| **M7a: 土台の修正**（完了） | イベント判定の集計、必須データの未知キーの拒否、方針の文書の修正、シナリオの表示名・バージョン・区分。指示書は [`milestone7a_instructions.md`](milestone7a_instructions.md) | なし | 既存 4 アセットの `data_hash` と対局結果が不変 |
| **M7a-2: 首都陥落のデバフの修正**（完了） | 首都陥落のデバフを、自国の本来の首都の陥落と奪還だけで付け外しする。以前は、取り込んだ他国の首都を奪われても付き、取り返しても外れた。指示書は [`milestone7a2_instructions.md`](milestone7a2_instructions.md) | M7a（表示バージョンの欄を使う） | 日本 8 地方とシンプルを v1.1 にする。2 つの `data_hash` と対局結果は変わるので、バランスを確かめ直す |
| **M7b: 外交マップ**（完了） | 自国がどこと戦っているか、どことどこが争っているか、どことどこが同盟しているかを地図で見せるマップモード。`gsg-app` だけの変更。指示書は [`milestone7b_instructions.md`](milestone7b_instructions.md) | なし（M7a と並行してよい） | `state_hash` 不変。844×390 とタッチ操作で読める |
| **M7c-1: 県・ステート・相手国への効果**（完了） | イベント・決定の効果から、県とステートの変数への書き込み、相手国への効果、既存の `SimCommand` の呼び出し、対象の選び方（条件に合うものすべて、式の値が最大のもの 1 つ）、講和の成立のフックをできるようにする。指示書は [`milestone7c1_instructions.md`](milestone7c1_instructions.md)、書き方は [`m4b2_reference.md`](m4b2_reference.md) | M7a のイベント判定の集計（イベントを増やしても重くならないようにする） | 県の人口を毎月増やす、相手国に資源を渡す、VP が最大のステートを選ぶ、の 3 つをデータだけで書ける |
| **M7c-2: 数値と修正値**（完了） | シナリオが宣言する数値、式で決まる修正値の強さ、ステートと県への修正値と効く相手、合成後の値を式から読む機能、条件つきの修正値、変数の毎日の自動変化。指示書は [`milestone7c2_instructions.md`](milestone7c2_instructions.md)、書き方は [`m7c2_reference.md`](m7c2_reference.md) | M7c-1 | 「厭戦度に応じて建設速度が下がる」をデータだけで書け、内訳画面に理由が出る |
| **M7d: プロジェクトと施設** | 対象・必要量・1 日の進み・同時に進められる数・完了時と中止時の効果を持つ汎用のプロジェクト（M7d-1。完了）。建設・研究・国家方針・戦争の正当化を同じ仕組みで表す。施設（下の設計メモ）は M7d-2 で入れる（Core は完了、画面はこれから。指示書は [`milestone7d2_instructions.md`](milestone7d2_instructions.md)、書き方は [`m7d2_reference.md`](m7d2_reference.md)）。全体に共通の完了のフックは作らず、プロジェクトごとの `on_complete` を使う。指示書は [`milestone7d1_instructions.md`](milestone7d1_instructions.md)、書き方は [`m7d1_reference.md`](m7d1_reference.md) | M7c-1・M7c-2（完了時の効果が県やステートに働き、建設速度などの数値を読む必要がある） | プロジェクトと施設の定義がないシナリオで計算・RAM・ハッシュが不変 |
| **M7e: 見本シナリオ「日本・本格」** | 先に領有の単位、戦争の種類と目標、遷都（遷都のフックを含む）をエンジンに入れ、その後はデータだけで作る。工場の建設、国家方針、戦争の正当化、開戦までを通しで遊べるようにする | M7c-1・M7c-2・M7d | Rust にシナリオ固有の分岐がない。データで表せずに止まった箇所を、次に足す部品の候補として記録する |

外交マップの表示の仕様と、最初の案から変えた点は [`milestone7b_instructions.md`](milestone7b_instructions.md) にある。

### M4a Step 7〜M4c-2 推奨実装順序（依存関係ベース）

v0.1 と M4a Step 1〜6 の順序と分担は `docs/roadmap_proposal.md` の 2 節（改訂 1）に残してある。ロードマップ改訂 2.1（2026-12-14、`b578d05` 時点）以降の順序は次のとおり。

1. **M4a の仕上げと勝率集計（並行）**:
   - **M4a Step 7 の残り（`gsg-core` / `gsg-app`、完了）**: 戦闘の式から求める必要兵力の関数 `required_attack_strength` を AI の局地攻撃の割り当てと GUI の攻撃予測で使う。宣戦判断は総兵力と必要兵力の比の単純な式に留める。脱落を「陸地 0 かつ部隊 0」に統一してコアで `WorldEvent::RealmEliminated` を出し、終局の判定と `gsg-app` の敗北画面も同じ判定を使う。`CommandError::NoPath` の細分化は余力があれば行う。
   - **M4c-1（`gsg-cli`、完了）**: `gsg-cli observe` の勝率集計。Step 7 の AI 修正の効果を 31 シードの勝者内訳で確かめるため Step 7 と同時か先に入れる。
2. **再試遊**: Step 7 の後に `assets/prototype/` をもう一度遊び、M4c-1 で勝率の偏りを確かめてから、M4b-1 で扱う調整項目を確定する。勝率の偏りは M4a の DoD にしない。
3. **M4b-1（データ駆動の土台、完了）**: 変数スキーマ・`Fixed` 中置式・静的検証、資源・部隊の種類・地形の名前空間の予約、陣営ごとの AI 方針（固定値と倍率）と判断理由の出力。
4. **M4d（ルール部品のデータ化）**: 部隊の種類・地形補正・複数資源・文言の表・兵力と攻撃予測の表示の拡張。日本地図以外の小さなシナリオをデータだけで作り、汎用性を確かめる。文言の表 `loc/ja.json` は式に依存しないので先に入れてもよい。
5. **M4b-2（イベント・ディシジョン）**: イベント・ディシジョンと AI の選択重み `ai_weight`。条件つきの AI の判断もここで書く。M4d とは変更範囲がほぼ重ならないので、人手があれば並行してもよい。
6. **M4c-2**: `gsg-mcp` と長期オブザーバー。M4b-2 と M4d の検証項目を MCP に露出させ、100 年オブザーバーの自動バランス調整ループを完成させる。

## 将来の方針（M4a〜M7・Backlog 設計メモ）

**小規模プロトタイプ（数カ国・1 地域）を実際に遊んで必要になった機能から優先度を確定する。** 以下は各段階で守るべき設計境界である。

### UI 土台・セーブ／ロード・最小 NPC AI の境界（M4a）
- **UI モード分離**: プレイヤーモード（既定）と開発者モード（内部 ID・RGB・GPU 統計・デバッグ操作表示）の状態は `gsg-app` 側のみに持ち、`gsg-core` には一切漏らさない。色・余白等の最小デザイントークンは `egui::Style` に集約し、本格的なアートディレクションはゲームループ確立後に行う。
- **セーブ／ロードと決定論**: セーブファイルは静的マップを含めず**動的状態＋`data_hash`＋`state_hash`** のみを保持する。ロード直後の `state_hash` 一致だけでなく、**ロード後に継続実行した `state_hash` 列が無中断実行と完全一致すること**を不変条件とする。
- **決定論 NPC AI の実行境界**: AI の思考処理は `&World` から `Vec<SimCommand>` を返す純粋な決定論関数（`Fixed` 演算・ID 昇順タイブレークのみ）とし、状態変更は必ずコマンド検証を通す。`World::step()` 内の日次境界で AI 担当国を順次に評価・適用し、外部入力用の `ReplayLog` には AI の個別コマンドを積まない（AI 担当フラグの変更 `SetRealmAi` のみを記録する）。
- **必要兵力の一元化（M4a Step 7）**: 攻め勝つのに要る兵力は戦闘の式から求める 1 つの関数 `required_attack_strength`（`combat.rs`、`Fixed` のみ。今の式では守備兵力のおよそ √`defender_bonus` 倍）で計算し、AI の局地攻撃の割り当てと GUI の攻撃予測（`b578d05` で追加、M4d で地形と部隊の種類に広げる）が同じ関数を使う。AI の基準を戦闘の式と別の定数で決めない。宣戦判断は膠着を避けるため「自陣営の総兵力 ≥ 必要兵力(相手の総兵力) × 余裕の倍率」の単純な式に留める。境界の単体テストは乱数の振れ幅を 0 にしたルールで行う。
- **脱落の扱い（M4a Step 7）**: 脱落は「陸地 0 かつ部隊 0」とし、判定する関数を `gsg-core` に 1 つだけ置く。日次処理で初めて満たした陣営について `WorldEvent::RealmEliminated` を 1 回出し（1 回だけにする印は `state_hash` と `WorldSave` に入れる）、AI の `is_active`・終局の `MatchEndReason::Elimination`（脱落していない陣営が 1 つだけ残った）・`gsg-app` の敗北画面が同じ判定を使う。プレイヤー陣営が脱落しても、敗北画面のあと観戦を続けられる。

### 変数システムとアクセス境界（M4b-1 / M4b-2）
- スカラー型は `Fixed` / `Bool` / `Token`（インターン ID）/ `EntityRef`（`RealmId` 等）に限定する。任意の `String` と `f32`/`f64` はロジック変数に入れない。カスタム変数のストアは決定論のため `BTreeMap` とする。
- 型・`default`・`min`/`max`・`access`（`readwrite` / `readonly` / `internal`）は**値ではなく変数スキーマ（宣言側）**に持たせ、ロード時と `gsg-cli validate` で静的検証する。
- `gsg-core` の組み込み状態（`realm.parent`、`state.owner` 等）も同じスキーマテーブルに `readonly` として登録し、変更は `SimCommand`（および検証付き `Effect`）経由に限る。
- **名前空間の予約（M4b-1）**: M4d で宣言する静的データの値を引く名前は、M4b-1 の時点で `resource.<id>`・`realm.resource.<id>`・`unit_type.<id>`・`terrain.<id>` として予約する。M4a の資源 1 種は既定の資源の id で引き、M4d で資源や種類を足しても変数名を変えない。
  - **二重持ち禁止（Single Source of Truth）**: スキーマテーブルが持つのは名前・型・`readonly` などのメタデータと読み取りディスパッチだけとし、値の実体は `World` の既存フィールドを直接参照する。
- **Token の採番**: 全データ読み込み後に Token 文字列を UTF-8 バイト順でソートしてから採番する。ファイルや Mod の読み込み順で ID と `state_hash` が変わらないようにする。
- 外部クレートなしの小さな `Fixed` 中置式評価器（`x = (y + z) * 2`）。ロード時に AST 化、再帰禁止、ステップ数上限付き。読み取り側で `sum` / `count` / `any` / `all` / `reduce` に対応。
  - **0 除算・ステップ上限超過**: 黙って丸めず `Err` で評価を中断し、エラーとして記録・報告する。
- **ホットリロード境界**: データ再読み込みで `data_hash` が変化した場合、M4b-2 ではリプレイ記録をその時点で打ち切り、失敗時は直前の `World` を維持する。新しいリプレイセッションの自動開始と、既存のカスタム変数の新スキーマへの整合検査・移行は Backlog B9 で行う。

### AI 方針のデータ化（M4b-1 / M4b-2）
- AI の判断の重み（優先度の段階、割り当ての回数、前線あたりの兵力上限）と余裕の倍率は、名前付きの AI 方針 `ai_profiles` としてデータに持ち、陣営ごとに指定する。未指定の項目は `default` から引き継ぎ、`ai_profiles` を書かないシナリオの挙動は変えない。値は `data_hash` に入れて決定論を保つ。
- M4b-1 の AI 方針は固定値と倍率に限る。余裕の倍率は M4a Step 7 の必要兵力関数が返す値に掛ける倍率とし、戦闘ルールを変えても AI の基準が追従するようにする。条件で値を変える判断は M4b-1 では書かない。
- AI は判断ごとに比べた値と基準を出力できるようにする（`gsg-cli run --dump-ai`）。ディシジョンとイベント選択肢の AI の選択重み `ai_weight` と、条件つきの AI の判断（例: 資源が少ないときは宣戦しない）は M4b-2 で M4b-1 の式として書く。

- **M4b-1 の実装で決めたこと**:
  - 変数の定義は `data/variables.json`（任意）。カスタム変数の値は `state_hash`（v7）と `WorldSave`（v5）の対象で、変更は `SimCommand::SetVariable` だけ（リプレイに残る）。初期値（`initial`）はロード時に、他のカスタム変数を既定値とみなして評価する。
  - カスタム変数は `global` / `realm` / `province` / `state` にだけ置ける。`unit` は式（`formulas`）だけ（ユニットは生まれて消えるので値の持ち主がいなくなる）。
  - M4a の資源 1 種の id は `main`（`realm.resource.main`）。
  - `ai_profiles` は `rules.ai_*` → `ai_profiles.default` → 陣営の `ai_profile` の順に重ねる。項目名は `declare_war` / `recruit` / `war_margin` / `attack_margin` / `reserve_stockpile` / `max_strength_per_front` / `assign_rounds` / `priorities.*`。`rules.ai_*` は互換のため残し、プロファイルを書かないシナリオの挙動と `data_hash` は変えない。
  - `--dump-ai` の記録は `World` の外から有効にするデバッグ用の情報で、`state_hash` とセーブに入れない（記録の有無で結果が変わらないことをテストで確かめる）。CLI の `run --eval` で終了時の式の値も出せる。

### AI エージェント連携と長期オブザーバー（M4c-1 / M4c-2）
- 勝率集計（`gsg-cli observe` の最小版）は M4c-1 として M4b より先に作り、データや AI 方針を変えるたびに複数シードの勝者内訳を確かめられるようにする。
- MCP サーバーは新規クレート `crates/gsg-mcp`（Layer 3 の薄いクライアント）として分離し、`gsg-core` には通信・非同期依存を持ち込まない。
- 100 年オブザーバー（M4c-2）の集計ロジックは `gsg-cli observe` と `gsg-mcp` で共有し、複数シードの勝率・決着日数・経済異常・式評価 `Err` 件数・`ms/year` を決定論的に再現可能な JSON で出力する。
- M4c-2 の実装: 集計は `gsg_cli::observe` を `gsg-cli` と `gsg-mcp` が呼ぶ。並列実行（`--jobs`）でも結果はシード順に並べるので JSON は一致する。自動バランス調整のループは「データを変える → `observe` の基準（`--max-win-share` など）で合否を見る」の形でエージェントに渡し、データの書き換えそのものは人が確かめる（`docs/agent_skills/gsg-balance/SKILL.md`）。基準を外れた数値を自動で探索して書き換える仕組みは Backlog。

### ルール部品のデータ化と汎用性の確認（M4d）
- 部隊の種類（`unit_types.json`）、地形補正（`terrains.json` と `provinces.json` の `terrain`）、複数資源（`resources.json`）を宣言できるようにする。未指定のシナリオは今の歩兵 1 種・全体共通の `defender_bonus`・資源 1 種として扱い、`data_hash` と挙動を変えない。
- 戦闘・移動・AI の必要兵力計算・GUI の地形の表示と攻撃予測は、同じ値と同じ関数を使う。
- `gsg-app` に直書きされた用語と UI 文言は文言の表 `loc/ja.json` に移し、シナリオの `labels` で上書きできるようにする（Backlog B2 のうち文言の表だけを昇格）。式に依存しないので、M4b-1 と並行して先に入れてもよい。
- 軍の編成は M4d に入れない（Backlog B10）。
- **汎用性の確認**: 日本地図と無関係な小さなシナリオ（架空の地図、2 種類以上の部隊と地形、2 種類の資源、日本の行政用語を使わない）を Rust の変更なしにデータだけで作れることを M4d の完了条件とする。

### 修正値・州タグ・`on_actions`（M5a Step 1）
- **修正値の層**（`gsg_core::modifiers`、任意の `data/modifiers.json`）: 修正値は id と効果の列（対象数値ごとに `add` か `mult` のどちらか 1 つ）。対象数値は `unit_attack` / `unit_defense` / `unit_speed` / `resource_income`（`resource` 指定可、既定は主資源）/ `recruit_cost` / `reinforce_rate` の 6 つ。値は `clamp((基礎値 + Σadd) × max(0, 1 + Σmult), min, max)` を `Fixed` で計算し、足す順は修正値 id の昇順 → 同じ修正値なら「付与された分」→ 州タグの州 ID 昇順で固定する（ファイル内の書き順に依らない）。下限・上限は `bounds` で対象ごとに変えられる（既定は下限 0・上限なし）。
- **宣言する数値と日次の評価**（M7c-2、`gsg_core::stats`）: `modifiers.json` の `stats` でシナリオが数値を宣言し、修正値の `target: stat.<id>` で変え、式から `<スコープ>.stat.<id>` で読む。修正値は `scope`（陣営・ステート・県）、条件 `when`、式で決まる強さを持てる。式（基礎値・条件・強さ）は日次処理の最初に、参照される側から順に 1 回だけ評価して `HeldValues` に保持し、数値そのものは読むたびに合成する。保持した値と `World::place_modifiers` は、使うシナリオだけ `state_hash` に書き、セーブ（v11）に入れる。循環はロードエラー。
- **プロジェクト**（M7d-1、`gsg_core::projects`）: 任意の `data/projects.json` に、枠を分け合うグループと、対象（なし・ステート・県・相手国）・必要量・1 日の進み・費用・完了時と中止時の効果を持つプロジェクトを書く。`run_daily` の `check_victory` と `run_ai` の間で、全件の判定と進みを先に計算し、その後に消滅と完了を (陣営, プロジェクトの番号, 対象) の昇順に適用する。適用の直前に、対象と陣営が残っているかを確かめ直す。番号は id の昇順なので、定義の書き順は処理の順に影響しない。止まっているかどうかは保存せず、支配と所有から求める。AI は `run_scripted` の後に 1 日 1 つ始める。進行中のものと完了した回数は、`projects.json` があるシナリオだけ `state_hash` に書き、セーブ（v12）に入れる。
- **施設**（M7d-2、`gsg_core::buildings`）: 任意の `data/buildings.json` に、枠を分け合うまとまり、施設（置く場所・枠・最大レベル・1 レベルあたりの効果）、開始時のレベルを書く。レベルは（施設の番号, 場所）→ レベルの `BTreeMap` に持ち、国には付けない。効果は修正値の列の末尾に「場所の修正値」として足し、読むときにレベルを掛けるので、合成・日次の評価・内訳・循環の検査は修正値と同じ処理を通る。建設と撤去はプロジェクトの `builds`・`removes` と効果 `change_building` だけで、建設中の数は保存せず進行中のプロジェクトから数える。レベルは、`buildings.json` があるシナリオだけ `state_hash` に書き、セーブ（v13）に入れる。
- **州タグ**: `provinces.json` の州に任意の `tags`（英小文字の id、最大 16）を書く。タグの意味は Rust に持たず、`modifiers.json` の `province_tags`（タグ → 修正値 id の列）で「その州を**支配**している陣営に効く静的な修正値」として対応づける。式からは `province.tag.<tag>` で読める。
- **期限つき修正値**: 陣営ごとの `(realm, 修正値)` → `{until_day, source}` を ID 順の `BTreeMap` に持つ。効果 `add_modifier {id, days?}`（同じものを付け直すと期限を更新）と `remove_modifier {id}` で増減し、日次処理の最初に `until_day <= 今日` のものを外す。式からは `realm.has_modifier.<id>` で読める。
- **結線**: 戦闘力（攻撃・防御と、AI と GUI が使う必要兵力 `required_attack_strength_with` の補正）と移動速度は部隊の所有陣営、収入は陣営、編成費用は編成する陣営、補充量は部隊の所有陣営の修正値で計算する。UI には `World::modifier_breakdown` が基礎値・寄与ごとの出どころ・残り日数・合成後の値を返す。
- **`on_actions`**（`data/events.json` の任意の節）: `on_startup`（ロード時、各陣営）/ `on_monthly`（毎月 1 日、各陣営）/ `on_war_declared`（宣戦した側 → された側）/ `on_province_controller_changed`（旧支配者 → 新支配者。`province` と `this` に州を束縛）/ `on_realm_eliminated`（脱落した陣営）/ `on_province_owner_changed`（M5b。旧所有者 → 新所有者、州を束縛）/ `on_peace`（M7c-1。講和の成立 `PeaceConcluded` で `a` → `b`、相手を `other` に束縛。`on_war_declared` も `other` を束縛する）。効果は既存の scripted effects をそのまま使い、`realm` は上記の陣営に束縛される。発火は tick の処理・日次処理・コマンド適用の後に、出たイベントの順に幅優先で行い、連鎖は 8 世代まで。決着後は発火しない。
- **決定論と互換**: 修正値・タグ・`on_actions` の無いシナリオは `data_hash`・`state_hash`・セーブの形が変わらない（それぞれ「あるときだけ足す節」）。`SAVE_FORMAT_VERSION` は 6 で、期限つき修正値を `modifiers` に保存する。同じ `data_hash` の v5 セーブは修正値なしとして読める。
- **診断**: 効果の失敗と `on_actions` の発火を `gsg-core` が構造化して貯め（I/O はしない）、`gsg-cli run/observe --diagnostics <file>` と `gsg-mcp simulate` の `diagnostics: true` が JSON Lines で出す。診断は状態にもセーブにも入らない。
- **AI の要所評価**（M5a Step 3）: `ai_profiles.<name>.province_tags.<tag>` に `attack` / `defend`（優先度の段階を上げる数、0..=16）と `garrison`（前線・国境のその州の駐屯に求める兵力、兵力上限の倍率 0..=10）を書く。敵の支配するタグの州への目標（攻撃・攻撃戦闘への増援・空き地の占領）は `attack`、自陣営の支配するタグの州の目標（防衛戦闘・脅威への守り・駐屯）は `defend` だけ段階から引く。タグと重みはどちらもデータで、首都の意味は Rust に持たない。重みを書かないシナリオの判断と `data_hash` は変わらない。`--dump-ai` の `units.tagged` に重みで変えた目標（州・タグ・種類・段階の前後・必要兵力）を出す。
- **式の追加**（M5a Step 3）: `realm.free_land_count`（支配している陸地のうち戦闘の無いものの数。`spawn_units` が部隊を置けるのは 1 以上のとき）。

### 勝利点と臨時首都（M5a Step 4、`gsg_core::capitals`）
- **勝利点**: `provinces.json` の州に任意の `victory_points`（0..=10000、既定 0）。静的データで、0 でない値が 1 つでもあるときだけ `data_hash` に入る。式からは `province.victory_points`。
- **本来の首都**: `scenario.json` の `rules.capital_tag`（任意）が首都を表す州タグの名前。ロード時に各陣営が所有するそのタグの州のうち ID 最小のものが本来の首都で、占領・併合でも変わらない（`World::original_capital` / `original_capital_of`）。`capital_tag` を書かないシナリオでは仕組み全体が動かない。
- **今の首都（式の `realm.capital`、M7a-2）**: その国の今の首都の県を返す（型は `province`）。遷都の仕組みがない間は本来の首都と同じで、占領中も臨時首都がある間も変わらず、臨時首都は返さない。首都のない国・無所属・`capital_tag` のないシナリオでは「なし」（`ProvinceId(0)`）で、どの県とも等しくならない。首都の州タグは国が滅んでも県に残るので、「自国の首都か」は `province.tag.capital` ではなく `realm.capital == province` で判定する。値を決めるのは `World::capital` の 1 か所で、遷都を入れるときはここだけを変える。
- **臨時首都**: 本来の首都を直接支配していない陣営だけが持つ。候補は所有かつ直接支配する陸地で、VP 最大（同点は州 ID 最小）。支配・所有が変わりうるイベント（`ProvinceControllerChanged` / `ProvinceOwnerChanged`（M5b）/ `StateOwnerChanged` / `RealmAnnexed`）の後に全陣営を計算し直し、変わった陣営ごとに `WorldEvent::TemporaryCapitalChanged { realm, from, to }` を出す。計算し直すのは `dispatch_on_actions` の入口と各世代の後なので、イベントは支配の変化の後・その `on_actions` の前に並ぶ（`World::temporary_capital` / `temporary_capital_of` / `temporary_capitals`）。式からは `province.is_temporary_capital` と `realm.has_temporary_capital`。
- **修正値**: `modifiers.json` の `province_tags` の予約名 `@temporary_capital` に修正値を書くと、臨時首都を持つ陣営に 1 回寄与する（内訳の出典は `ModifierSource::TemporaryCapital { province }`）。`capital_tag` が無いと誤り。`@` で始まる他の名前は予約。
- **状態とセーブ**: 臨時首都は `capital_tag` があるときだけ `state_hash` に入る（版は 7 のまま、見出しつきの節）。`SAVE_FORMAT_VERSION` は 7 で `temporary_capitals`（読み込み時に支配・所有から計算し直した値と一致しなければ拒否）と下の `ai_war_jitter` を保存する。v6 セーブは臨時首都・揺らぎなしで読める。
- **AI**: `ai_profiles.<name>.victory_points { attack, defend }`（VP 1 あたりの段階、0..=16）で `floor(VP × 重み)` だけ目標の段階を上げる。州タグの重みとは `attack` / `defend` ごとに大きい方を使い、二重には効かない。`war_margin_jitter`（0..=1）を書くと、最初に AI が判断する日に陣営ごとの揺らぎ `u ∈ [-1, 1]` を乱数で 1 回引き（`World::ai_war_jitter`、`state_hash` とセーブ v7 の対象）、宣戦の閾値を `war_margin × (1 + jitter × u)` にする。どちらも書かないシナリオは判断・乱数の消費・ハッシュが変わらない。

### 県ごとの所有・割譲講和・停戦（M5b Step 1、`gsg_core::cession`）
- **県ごとの所有の上書き**: 所有はステート単位（`State.owner`）を基本に、県ごとの上書きを `World` の `owner_overrides`（州 ID → 所有者の `BTreeMap`。`Province` の構造体は変えない）に持つ。`World::province_owner` が上書き → ステートの所有者の順に引くので、所有を読む処理（占領・解放・占領の正規化・追放・編成できる県・臨時首都の候補・LUT と国境・式の `province.owner`・GUI/CLI/MCP の表示）はそのまま上書き込みになる。収入・勝敗・AI は支配（`controller`）で数える。読み取りは `World::owner_override` / `owner_overrides`。
- **正規化**: 所有が変わるコマンドの最後に、ステートの所有者と同じ上書きを消し（州 ID 昇順）、陸地がすべて同じ陣営の上書きのステートはステートの所有者を移して上書きを消す（ステート ID 昇順に `StateOwnerChanged`）。`SetOwner` は上書きのある県の支配を連動させない。`Annex` は被併合国への上書きも併合した側へ移す（`ProvinceOwnerChanged`）。
- **割譲講和**: `SimCommand::MakePeace { a, b, terms }`（`terms` は `white` 既定・JSON では省略 / `cede_occupied`）。`cede_occupied` は双方間で「片方が所有し、もう片方が支配している」陸地を支配者の所有へ移す。**本来の首都は割譲できない**（`World::is_uncedable`）: 白紙講和と同じく所有者の支配に戻り、その `ProvinceControllerChanged` で首都陥落の修正値の解除（データの `on_province_controller_changed`）と臨時首都の消滅が通常の奪還と同じに起きる。臨時首都は自陣営が支配する県なので対象にならない。事前の見込みは `World::peace_cessions(a, b) -> Vec<Cession>`。イベント順は `WarEnded` → `ProvinceOwnerChanged`（州 ID 昇順）→ 統合の `StateOwnerChanged` → 残った占領の返還 → 移動の取消 → 戦闘の終了 → 占領の正規化 → 追放 → （`on_actions` の前に）`TemporaryCapitalChanged`。
- **イベントと `on_actions`**: `WorldEvent::ProvinceOwnerChanged { province, from, to }`（県ごとの所有の変化だけ。ステート単位は `StateOwnerChanged` / `RealmAnnexed`）。`on_actions.on_province_owner_changed` が旧所有者 → 新所有者の順に走り、州を束縛する。臨時首都の計算し直しのきっかけにも入る。
- **停戦**: `rules.truce_days`（任意、0..=36500、既定 0 = 停戦なし。あるときだけ `data_hash`）。`MakePeace`（条件によらない）の成功で、講和した最上位陣営の組に「明ける日」を記録し（`World::truces` / `truce_until`）、それまでの `DeclareWar` は `CommandError::Truce { a, b, until_day }`。日次処理の最初（修正値の期限切れの直後）に明けた停戦を外す。AI は停戦中の相手を宣戦の候補から外す。`SetParent` / `Annex` による戦争の自動終了は停戦を作らない。
- **コンソールとスクリプト**: `peace <TAG> <TAG> [cede]`、効果 `make_peace { target, terms? }`。
- **状態とセーブ**: 上書きと停戦はそれぞれ 1 件以上あるときだけ `state_hash` に見出しつきで入る（版は 7 のまま。使わない軌跡のハッシュは M5a と同じ）。上書きは `data_hash`（現在値。アセットの `asset_data_hash` は不変）にも入る。`SAVE_FORMAT_VERSION` は 8 で `owner_overrides` と `truces`（どちらも無ければ書かない）。v7 セーブは上書き・停戦なしとして読め、v8 で読んだ上書きが正規化済みでなければ拒否する。

### 講和の判断・提案と応答（M5b Step 2、`gsg_core::peace`）
- **受諾判定**: 純粋関数 `peace_acceptance(world, proposer, target, terms) -> PeaceVerdict { accept, reason, factors }`（`Fixed` と整数だけ。状態を変えない）。`target` の陣営の継戦意欲 `score` を「兵力（`strength × (自 − 相手) / 合計`）＋ 占領（`occupation × (相手の領土の占領率 − 自領土の被占領率)`、県の価値は `1 + VP × victory_points`）＋ 首都（両陣営の間だけ: 自分の本来の首都を相手が支配 `−capital`、相手の首都を自分が支配 `+capital`）− 期間（`per_year × 日数 / 365`、10 年で頭打ち）− 膠着（`stalled_per_year × 両陣営の間で支配が最後に変わってからの日数 / 365`）− 厭戦（式、±100 に収める）＋ 割譲（割譲講和だけ `cession × (失う割合 − 得る割合)`、本来の首都を除く）」で求め、`score < threshold` なら受諾。内訳は `PeaceFactors`（GUI・`--dump-ai` 用）。
- **理由コード** `PeaceReason`（JSON は snake_case、`code()` と 1 行の日本語 `text_ja()`）: 受諾 `losing` 劣勢である / `capital_lost` 首都を失っている / `stalemate` 戦線が膠着している / `war_weariness` 厭戦が高い / `long_war` 戦争が長引いている / `favorable_terms` 条件が有利、拒否 `can_still_fight` まだ戦える / `cession_too_large` 割譲が大きすぎる / `not_at_war` 戦争中ではない、応答 `expired` 期限切れ / `player_choice` プレイヤーの判断。受諾の理由は最も負に効いた項（兵力＋占領 → 首都 → 期間 → 膠着 → 厭戦 → 割譲の順で同点を決める）、拒否は「割譲の項が無ければ受けた」なら `cession_too_large`。
- **重みはデータ**: `ai_profiles.<name>.peace { propose, strength, occupation, victory_points, capital, per_year, stalled_per_year, cession, threshold, min_days, weariness }`（重み 0..=100、閾値 −100..=100、`weariness` は陣営を束縛した fixed の式でロード時に型検査）。`peace` が無いシナリオは何も記録せず、軌跡も `data_hash` も変わらない（`peace` を書いたときだけ `data_hash` に入る）。プレイヤーが答える提案の期限は `rules.peace_proposal_days`（1..=3650、既定 30）。
- **コマンドとイベント**: `SimCommand::ProposePeace { from, to, terms }` は相手の陣営が AI 担当ならその場で判定して `WorldEvent::PeaceAnswered { from, to, terms, accepted, reason }`（受諾なら続けて `MakePeace` と同じ講和）、プレイヤーなら保留にして `WorldEvent::PeaceProposed { from, to, terms, expires_day }`。保留は組ごとに 1 件（`CommandError::PeaceProposalPending`）。`SimCommand::RespondPeace { from, to, accept }` で答える（無ければ `CommandError::NoPeaceProposal`、理由は `player_choice`）。日次処理の最初（停戦の明けの直後）に `expires_day <= 今日` の提案を `expired` で拒否する。戦争が他の方法で終わった組の提案は黙って消える。コンソールは `propose <FROM> <TO> [cede]` / `respond <FROM> <TO> <yes|no>`。
- **AI**: `peace.propose` が真の AI は毎月 1 日、宣戦より先に、`min_days` 以上続いた戦争の相手ごと（ID 昇順）に「割譲（現状のまま）→ 白紙」の順で自分が受ける条件を探し、相手が AI なら相手も受ける最初の条件で講和してその日の残りの判断をしない（AI の 1 日のキャッシュは講和の後に作り直す）。相手がプレイヤーなら最初の条件を提案する。白紙を先にしないのは、膠着した戦争で負けている側が占領地をすべて取り戻し、ほぼ滅んだ陣営が立ち直って決着が遠のくため（`docs/balance_m5b.md`）。平時の編成の目標は停戦中でない隣国を優先する。
- **戦争の日付**: `peace` を書いたシナリオだけ、宣戦した日と戦線が最後に動いた日（戦争中の 2 陣営の間の `ProvinceControllerChanged`。tick・日次処理・コマンドのイベントを `on_actions` の前に見る）を記録する（`World::war_dates` / `war_days` / `all_war_dates`）。読み取りは `World::peace_proposals` / `peace_proposals_to` / `peace_proposal_between` / `is_month_start` / `peace_ai_enabled`。
- **状態とセーブ**: 戦争の日付と保留中の提案は 1 件以上あるときだけ `state_hash` に見出しつきで入る（版は 7 のまま）。`SAVE_FORMAT_VERSION` は 9 で `war_started` と `peace_proposals`（無ければ書かない）。v8 以前のセーブはどちらも無しとして読め、v8 以前に講和の状態があるもの・戦争の無い組・期限切れ・逆向きの重複は拒否する。
- **観測**: `--dump-ai` の各判断に `peace`（相手・日数・条件・自分と相手の判定の内訳・`too_early` / `pending` / `self_rejects` / `enemy_rejects` / `peace` / `proposed`）。`observe` は戦争ごとの終わり方（`peace` / `elimination` / `ongoing`）と日数の分布、講和の条件と応答の理由を `summary.wars` に出す。

### 外交（防衛同盟と包囲網）と `DiplomacySnapshot`（M6 / Wave 1、`gsg_core::diplomacy`）
- **非干渉設計**: `scenario.json` の `rules.diplomacy` を持つシナリオでのみ有効。省略したシナリオでは同盟・包囲網の判定が一切走らず、既存シナリオの `data_hash`・`state_hash`・挙動を変えない。
- **通行・補給と自動参戦**: 友好判定は `World::is_friendly(a, b)`（同一最上位陣営、防衛同盟、または共通の包囲網戦争中で互いに非交戦）で統一する。宣戦時の同盟国・包囲網メンバーの自動参戦は、宣戦開始時点の外交関係スナップショットから非再帰で解決し、連鎖的な無限ループを防ぐ。
- **状態とセーブ**: `SAVE_FORMAT_VERSION = 10` で同盟・同盟提案・クールダウン・包囲網を保存する（v9 以前のセーブに外交状態が含まれる場合は拒否）。`STATE_HASH_VERSION` は `7` のまま、外交状態が存在するときだけ見出し付きの条件節を `state_hash` に含める。
- **Wave 1 の `DiplomacySnapshot`**: 1 回の全県走査で陣営隣接・陸地割合・脱落判定をまとめて保持する `DiplomacySnapshot` を導入し、AI の日次キャッシュ（`AiDay`、支配変化・`UnitDisbanded` 時に遅延再構築）と `gsg-app` の外交パネル（1 フレーム 1 回構築）で共有することで、月初・パネル展開時の $O(R^2 \cdot P)$ ボトルネックを解消した（`docs/stress_test_large_map.md`）。

### 効果音（UI だけ、`gsg-app::audio`）
- **音は UI の都合**: 効果音は `gsg-app` の表示状態で、`World` / `WorldSave` / `state_hash` / `gsg-core` の決定性には触れない。`WorldEvent` と UI 操作を読んで鳴らすだけで、シミュレーションへは何も返さない（`gsg-core` に音の型やクレートを足さない）。
- **合成して鳴らす**: 音声ファイルは同梱せず、`crates/gsg-app/assets/sfx.json`（`include_str!` で埋め込み。シナリオの `data/sfx.json` があれば項目単位で上書き）の sfxr 風パラメータ（波形・周波数とスライド・半音の列 `steps`・和音 `chord`・立ち上がりと減衰・音量）から、起動時に 1 度だけ全 12 音を 44.1 kHz モノラルの `f32` PCM に合成する（`audio/synth.rs`、ノイズは固定シードの LCG で毎回同じ波形）。読めない・範囲外・未知のキーは既定値のままにして、コンソールに 1 行ずつ出す（`audio/params.rs`、panic しない）。
- **バックエンド**: `AudioBackend` トレイト 1 本。Native は `rodio`（`playback`＋小さなデコーダ `hound`（WAV）/ `lewton`（OGG Vorbis）。出力デバイスは別スレッドで開き、準備ができるまで・壊れたあとの音は捨てる。音は共有 PCM を複製せずミキサーへ足す）、Web は Web Audio（`AudioBuffer`。最初のタップ・キーの中で `AudioContext` を作って `resume()`。操作の待ち受けは window の捕捉段階。`running` のときだけ鳴らし、すべての音は 1 つのマスターゲインを通る）。出力先が開けない・`--capture-dir`・テストは無音 / 記録だけのバックエンドで、失敗はすべて無音に落ちる（理由は 1 行だけコンソールへ）。全体に余裕（`MASTER_HEADROOM` 0.65）を掛け、既定の合成音を同一フレームで最大 3 つ開始した場合は音量 100% で割れない（シナリオの上書き・音声ファイル・複数フレームにまたがる重なりではクリップし得る）。
- **音声ファイル（`sfx.json` の `"file"`）**: 各音は合成パラメータか音声ファイルのどちらか。エンジンは音声ファイルを同梱せず、ファイルはシナリオが持つ（ライセンスはシナリオ側の責任）。形式は **WAV と OGG Vorbis だけ**（MP3 は扱わない）。
  ```json
  { "version": 1, "sfx": {
      "tap":  { "file": "sfx/tap.ogg" },
      "bell": { "file": "sfx/bell.wav", "volume": 0.8 },
      "war":  { "wave": "square", "freq": 82.4, "steps": [0, 7, 12], "chord": true, "step_ms": 420 }
  } }
  ```
  - `file`: `<シナリオ>/data/` からの `/` 区切りの相対パス（絶対パス・`..`・`\`・ドライブ名は拒否）。拡張子 `.wav` / `.ogg`。`volume`（0〜1、既定 1）はファイルの音への倍率で、合成の `volume`（最大振幅）とは別。`file` と合成パラメータは同じ音に併記できない（併記した合成側は無視して 1 行出す）。
  - 上限: ファイル 4 MB・長さ 10 秒（超えたら使わない）。Native は起動時にデコードして合成音と同じ形（モノラル・44.1 kHz・`[-1, 1]`）に直す（ステレオは平均、他のレートは線形補間）。Web は**その音を最初に鳴らすとき**に読み込み（vfs に無ければ fetch）、`decodeAudioData` の結果をキャッシュする。読み込み中は合成音。
  - 無い・壊れている・大きすぎる・長すぎる・形式違いのファイルは、コンソールに 1 行出して**その音の合成の既定値**のまま（起動を止めず、panic しない）。レート制限の間隔はファイルの長さから決まる（Web は読み込み前は合成音の長さ、読み込み完了後はファイルの長さで更新）。
  - 将来の BGM（ループする別チャンネル）は、同じ `ClipKind` / デコードを使える形にしてある（未実装）。
- **鳴らす条件**: 自分の操作（ボタン・メニュー・部隊選択・移動命令・拒否のトースト）と、自陣営に関わる出来事（戦闘開始・占領 / 喪失・宣戦・講和・講和の提案・出来事の窓・勝敗）だけ。観戦では何も鳴らさない（`audio/triggers.rs`）。同じ音は音の長さの 3/4（0.1〜0.6 秒）の間隔を空け、1 フレームに最大 3 つまで。数えるのは egui の入力時刻（UI の時間）なので、5 倍速でも増えない。
- **設定**: メニュー「サウンド」の効果音オン / オフと音量（20〜100%、既定 40%）。`prefs.rs`（Native は `saves/.ui_prefs`、Web は `localStorage`）に残し、セーブには入れない。

### 「日本・本格」と汎用部品の設計メモ（M7）

2026-12-22 の話し合いの結果。「決定」はユーザーが賛成した方針、「提案」は個別には確認していない案で、担当する段階の指示書で確定する。日数や割合の数字はすべて仮の値とし、AI 同士の対局で調整する。

**シナリオの位置づけ**
- 決定: 今までのシナリオは残す。シナリオの表示名にはシナリオごとのバージョンを付ける。
- 決定: 最初の見本は今の日本の地図と 57 県をそのまま使い、ステートを今より細かく分けて 3 か国ほどにする。
- 提案: 区分は「手軽」と「本格」の 2 つ。バージョンはエンジンの版とは別に付け、ルールやバランスを変えたら小数点以下、遊び方が大きく変わったら整数を上げる。
- 提案: ステート数の目安は 16〜20（今は 8）で、1 か国が 5〜7 ステートを持つ。補給と包囲を作る段階では、横に広い別の地図を用意する。

**施設（工場・要塞など）**
- 決定: 県やステートに置く要素は汎用部品として作り、ほかの施設への転換もできるようにする。エンジンは「工場」という語を持たない。
- 決定（M7d-2）: 施設の種類ごとに、置き場所（県 / ステート）、最大レベルと共有する枠、レベルごとの効果をデータで定義する。建てられる条件はプロジェクトの側に書く。占領と講和では壊れずに残り、占領した側が使う。
- 決定（M7d-2）: 転換は「A を 1 減らして B を 1 増やす、日数のかかるプロジェクト」で表し、専用の処理は作らない。
- 提案: 見本の施設は民需工場・軍需工場（ステート）と要塞（県）の 3 種類。
- 提案: 人口や資源の埋蔵量は施設に含めず、県やステートの変数として持ち、施設の効果の式から参照する。

**占領と領有**
- 決定: 占領は、どのシナリオも今までどおり県単位。領有の単位は、シナリオの設定で県かステートを選ぶ。既定は県で、既存シナリオの結果は変わらない。「日本・本格」はステート単位にする。
- 決定: ステート単位の講和では、ステートの勝利点（VP）の過半数を占領した国がステートを丸ごと獲得する。目標戦争では、この判定を目標のステートだけに当てはめる。
- 提案: ちょうど半分は過半数に含めず、元の所有国に返す。VP の合計が 0 のステートは県の数で数える。
- 提案: ステートを分けるときは、VP の過半数を 1 県だけで持つかどうかを意識して決める（例: 福岡 5・佐賀 1・長崎 3 を 1 つにすると、福岡だけで獲得できる）。
- 提案: 戦争中の工場の生産は、支配している VP の割合で分ける。建設は、所有国がステートの全県を支配しているときだけできる。

**戦争の種類（「日本・本格」）**
- 決定: 目標戦争を基本とし、全面戦争を準備に手間のかかる上位の選択肢にする。戦争ごとに種類と目標を持たせる。日本 8 地方などの手軽なシナリオの講和は変えない。
- 決定: 目標戦争は、狙うステートを 1〜3 つ選んで正当化する。数が多いほど日数がかかる。講和で得られるのは、VP の過半数を占領した目標だけとする。
- 決定: 全面戦争は、長い正当化が要り、始めると他国に警戒されて包囲網が生まれやすい。相手の VP の 8 割ほどを取ると相手が降伏し、占領したステートをすべて獲得する。
- 決定: 守る側が勝てば、相手が狙った数と同じ数までステートを取り返しに行ける。

**首都と遷都（「日本・本格」）**
- 決定: 首都も奪える。その代わり、首都を狙う正当化にかかる日数と、獲得に必要な VP を、普通のステートより重くする。
- 提案: 首都のあるステートは目標 2 つ分として数える。目標は 3 つまでなので、一緒に狙えるのはあと 1 つになる。
- 提案: 獲得に必要な VP は、普通のステートが過半数、首都のあるステートが 4 分の 3 以上とする。
- 提案: 全面戦争で相手を降伏させたら、占領した首都のステートも普通のステートと同じ条件で獲得する。
- 提案: 首都のあるステートを失った国は、残った所有地で VP が最大の県（同点は ID が最小の県）へ遷都して続く。自国が支配している県を優先し、占領されただけの間は遷都せず、今の臨時首都の仕組みを使う。
- 提案: ステートを分けるときは、首都の県の VP がステートの合計の 4 分の 1 を超えるようにする。超えていれば、首都の県を占領せずに 4 分の 3 に届くことはない。例: 東京 10・神奈川 5・埼玉 2・千葉 2 の 1 ステート（合計 19）では 15 が必要で、東京と神奈川を取れば届き、東京を取らなければ届かない。
- 手軽なシナリオの「本来の首都は割譲できない」は変えない。

**遷都に必要なエンジンの改修（提案）**

今の本来の首都（`World::original_capitals`）はロード時に決まり、その後は変わらない。首都のステートの所有権だけを移すと、次の不具合が起きる。

- 失った国は首都を取り返すまで「臨時首都」の扱いが続き、講和の判断でも「首都を失っている」という減点（`peace.rs` の `capital`）を受け続ける。
- 獲得した県は元の国の本来の首都のままなので、その国が滅ぶまで誰にも割譲できない（`World::is_uncedable`）。
- 首都の収入や AI の優先度は、固定の州タグ `capital` に結びついている。遷都しても新しい首都には移らず、獲得した国が首都 2 つ分の収入を得る。

改修の範囲は次のとおり。首都陥落のデバフの条件は、M7a-2 で足した式 `realm.capital` を使う。

1. **設定**: 遷都を有効にする任意の設定を `rules` に足す。書いたときだけ `data_hash` に入れる。書かないシナリオは今の規則のままにする。
2. **状態**: `original_capitals` は静的なまま残し、遷都した国だけを `moved_capitals`（国 ID → 県 ID の `BTreeMap`）に持つ。今の首都は「`moved_capitals` → `original_capitals`」の順に引く 1 つの関数で返す。
3. **参照の置き換え**: 臨時首都の計算、割譲できるかの判定、講和の判断、GUI の要所マーカー・開始時のカメラ・首都奪還の通知を、今の首都を返す関数に揃える。
4. **首都の効果**: 修正値の `province_tags` に、`@temporary_capital` と同様の予約名（例 `@capital`）を足し、今の首都に効果を付けられるようにする。AI の優先度の指定も足す。M7a-2 の式 `realm.capital` は、遷都した国では新しい首都を返すようにする。シナリオ側では `capital` タグの代わりにこれらを使う。
5. **順序とイベント**: 講和で所有を移した後、臨時首都を計算し直す前に遷都する。遷都を知らせる `WorldEvent` を足し、首都陥落の修正値の解除などをデータで書けるように `on_actions` にも加える。
6. **ハッシュとセーブ**: `moved_capitals` は 1 件以上あるときだけ、見出しつきで `state_hash` に入れる（`owner_overrides` と同じ方式）。セーブは版を 1 つ上げ、空なら書かず、以前の版は遷都なしとして読む。セーブの臨時首都は読み込み時に計算し直して照合されるので、`moved_capitals` をその前に復元する。

確認の条件: 遷都の設定がない既存 4 アセットで、`data_hash`・`state_hash`・対局結果が変わらないこと。遷都の前後をまたぐセーブとロードで、継続実行の `state_hash` が一致すること。

**M7e の指示書を書く前に決めること**
1. 全面戦争の「占領したステート」を、目標戦争と同じく VP の過半数で判定するか。
2. 守る側の「勝ち」を何で判定するか。
3. 守る側が取り返しに行くときも、首都のあるステートを 2 つ分と数えるか。
4. 同盟国と一緒に占領したステートを、どの国が獲得するか。
5. 遷都した国が元の首都を取り返したとき、首都を元に戻すか。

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
- **ホットリロードのリプレイ／セーブ境界管理（B9）**: `data_hash` が変わる読み直しで新しいリプレイセッションを自動で始め、既存のカスタム変数を新スキーマへ移す（削除は破棄＋警告、`min`/`max` 変更はクランプ＋警告、新規は `default` 補完）。データ調整のたびに再起動して読み直す往復が作業の大半を占めるようになった時点で昇格させる。
- **軍の編成（B10）**: 必要になったら、まず `gsg-app` の表示上のまとまり（選択グループ）として軽く作る。`gsg-core` の状態にして AI も軍単位で動かすかは、高度 NPC AI（B4）の昇格時に決める。
