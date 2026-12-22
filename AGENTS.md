# AGENTS.md

このファイルは、本リポジトリ共通のルール・UI ブラックリスト・モデル分担の**正本**です。
Antigravity / OpenCode / Claude Code（`CLAUDE.md` から `@AGENTS.md` で参照）のいずれで作業を開始しても、まず本ファイルに従い、現在の進捗・未決事項・バックログは必ず `docs/handoff.md` を読んで確認してください。

## 基本ルール

- **公開リポジトリ（MIT OR Apache-2.0）**: `local_maps/`（HoI4 / Mod 由来）、個人のパス、秘密情報を絶対にコミットしない。push 前に差分と追加ファイルを確認する。
- **承認制**: コミット・push はユーザーの明示的な承認を得てから行う。ローカルのタグを勝手に push しない（`git push origin main` を使う）。
- **言語**: ユーザーへの返答は日本語。
- **ゲーム設計**: ゲーム（シナリオ）の基準とエンジンの基準を分ける。詳細は `docs/architecture.md` の「ゲームの方針とエンジンの方針の分離」。
  - **日本シナリオ（日本 8 地方・シンプル）**: シンプルで軽く。新しいルールは画面上で 1 行で説明でき、1 局 10〜15 分で終わること。複雑な領土ルール・過剰な細分化は避ける。
  - **エンジン（`gsg-*`）**: 複数の型のゲームで使える汎用部品なら採用する。工場や POP のような特定のゲームの概念は Rust に直書きせず、シナリオのデータで定義する。部品を使わないシナリオでは、計算量も RAM も増やさない。
- **コアの決定性（`gsg-core`）**:
  - 計算は `Fixed` のみ（浮動小数・`HashMap` の反復順・時刻・スレッド禁止）。
  - 動的状態は `state_hash` と `WorldSave` の両方に入れる（新しいハッシュ節は「あるときだけ」足す）。
  - `gsg-core` に新しいクレートを追加しない。
  - `assets/` の `data_hash`（`0x412409b7a4d549b9`）と `fictional_continent` の `data_hash`（`0xb1a464a88c0645b6`）を変えない。

## UI 原則＆ブラックリスト（厳守）

- 幾何学的、角丸ゼロ（`CornerRadius::ZERO`）、4px グリッド、`ui/theme.rs` のトークンのみ（`theme.rs` 以外で `FontId::new(` を直書きしない）。
- タッチ前提（ホバーだけの情報を作らない）、アイコンは単色ピクトグラム、`844×390` に収める。
- 白は純白 `#FFFFFF`、パネル内の面段差は無彩色グレー（`#F7F7F7` / `#EFEFEF`）のみ。
- エンジンのブランド（新ロゴ）は「外側の表紙」（アイコン・Web ローディング・陣営選択・共有カード下端・README）に限定し、対局中 HUD には置かない。

### UI ブラックリスト（禁止事項）

1. パネル・見出し・ブランド帯・説明枠・時計などの左端に**色付きの縦装飾バー（オレンジ・青・赤 等）を付けない**（旧 `BRAND_BAR_W` / `OP_BAR_W` / 停止中時計の赤帯は廃止・テストで禁止）。`BRAND_ORANGE`（`#FF5426`）はロゴマークの首都領域・Web ローディング進捗バー・共有カード下端の `ENGINE` 文字にのみ使用可。危険赤 `DANGER`（`#C42820`）とも混ぜない。
2. 黄みのあるオフホワイト（`#F0EEE8` / `#ECEAE4` / `#F8F7F3` 等）は使わない（純白 `#FFFFFF` と無彩色グレー `#F7F7F7` / `#EFEFEF` のみ）。
3. 陣営選択の地図強調に白い小四角（旧 `draw_nation_focus`）や補色ボーダーを使わない（C2: 純白内側 `#FFFFFF` ＋ 墨黒外側 `#111111` の二重輪郭を `map.wgsl` で描画する）。
4. 陣営選択の帯に縦組みロックアップを置かない（`ENGINE` が潰れて読めないため正方形マークのみにする）。

## モデル分担表（RustXNG 込み）

| 役割 | 担当モデル | プロバイダ / モデル ID / 設定 | 運用メモ |
|---|---|---|---|
| **メイン司令塔** | Orchestrator (Neon) または Opus 5.6 | `antigravity` / `gemini-pro-orchestrator-neon`、または `claudeAgent` / `claude-opus-5-6` (`effort: high`) | UI 視覚確認・複数委任統括は Orchestrator (Neon)、Core 難設計・バランス・重要リリースは Opus。 |
| **大規模計画** | Gemini Carbon | `antigravity` / `gemini-4-carbon` (`thought_level: high`) | ユーザーが明示的に依頼した大きな計画・長期ロードマップのみ。コストが高いため実装には使わない。 |
| **UI 引き算設計・審美評価** | Gemini Neon | `antigravity` / `gemini-4-neon` (`thought_level: high`) | 引き算デザイン、モック仕様、スクリーンショット目視での違和感・くすみ・ノイズ評価。 |
| **広域調査・大量収集（＋RustXNG）** | Gemini Helium | `antigravity` / `gemini-helium` (`thought_level: high`) | RustXNG MCP で他ゲーム事例・UI/UX 論・競合情報を大量収集。採否はメインまたは Neon が吟味する。旧 Hydrogen の UX 監査・安全側レビューも担当。長文の出力はできないため、結果は要点に絞らせる。 |
| **高速・局所調査＆定型作業（＋RustXNG）** | Claude Haiku 5.5 | `claudeAgent` / `claude-haiku-5-5` (`effort: medium`) | コード横断検索、公式仕様の RustXNG 一次確認、ログ要約、1〜2 ファイルの明白な機械修正・文書同期。設計判断はさせない。 |
| **Core / データ / バランス実装** | Claude Opus 5.6 | `claudeAgent` / `claude-opus-5-6` (`effort: high`) | `gsg-core`、決定性（`Fixed`）、セーブ形式、AI、バランス調整。 |
| **GUI / シェーダー / Web 実装** | Claude Sonnet 5.6 | `claudeAgent` / `claude-sonnet-5-6` (`effort: medium`) | `crates/gsg-app`、WGSL、Web 連携、UI テスト。指示書と UI ブラックリストを必ず明示する。 |
| **小規模な独立 Core 修正（無料）** | DeepSeek V4.1 Flash | `opencode` / `opencode/deepseek-v4.1-flash-free` (`variant: high`, `isolation: "worktree"`) | 独立した小さな Core 修正・テスト追加（約 20 分）。worktree 隔離で並列実行し、メインが確認して取り込む。 |
| **通常レビュー（無料・速い）** | Muse Ember 1.1 | `opencode` / `opencode/muse-ember-1.1-free` (`variant: high`) | Step 完了ごとの標準レビュー（15〜30 分）。基本毎回回す。 |
| **深掘りレビュー（無料・遅い）** | DeepSeek V4.1 Flash | `opencode` / `opencode/deepseek-v4.1-flash-free` (`variant: high`) | 非緊急の深い Core レビュー（約 1 時間 40 分）。セーブ・戦闘・講和など要所の裏で非同期実行。 |

### 委任・RustXNG の鉄則

- **Claude 系（Opus / Sonnet / Haiku）は必ず `providerInstanceId: "claudeAgent"` 経由で呼ぶ。** `antigravity` 経由の Claude は 5 時間サードパーティ枠制限に当たるため使わない。
- **RustXNG（`search` / `read_page` / `scrape_page` / `research`）を使う外部調査**は、オフラインのネイティブ `research` サブエージェントではなく、メイン自身または MCP が使える `delegate_task`（Helium＝広域・大量、Haiku＝高速・局所）で実行する。
- **委任先のコミット**: worktree（`isolation: "worktree"`）の中ではローカルコミットまで可。共有の作業ツリーではコミットしない。push は常にメイン（司令塔）だけが、ユーザーの承認後に行う。
- **標準の進め方**: 委任 → メインが自分でテスト・clippy（native / wasm32）・`--capture-dir` スクリーンショットを目視確認 → Muse Ember レビュー（重要変更の裏で DeepSeek も可） → 小さな指摘はメインが自分で修正 → ユーザー承認後にコミット＆プッシュ。

## 検証コマンド

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p gsg-app -p gsg-core --target wasm32-unknown-unknown -- -D warnings
python tools/balance_sweep.py --seeds 1..256          # held-out は 1001..1256
cargo run --release -p gsg-app -- --assets assets/prototype --capture-dir <出力先>
python tools/gen_brand.py                             # ブランド資産の再生成（2回実行で同一ハッシュ）
```
