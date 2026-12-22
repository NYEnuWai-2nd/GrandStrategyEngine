**日本語** | [English](README.en.md)

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="crates/gsg-app/assets/brand/gse_lockup_dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="crates/gsg-app/assets/brand/gse_lockup_light.svg">
    <img alt="Grand Strategy Engine" src="crates/gsg-app/assets/brand/gse_lockup_light.svg" width="480">
  </picture>
</p>

# GrandStrategyEngine

外部クレート最小・完全決定論・AI エージェント連携を前提にした、Rust 製の 2D グランドストラテジーエンジンです（**M6 到達版・技術プレビュー / 勝敗バランスは試遊向けに調整中**）。

![GrandStrategyEngine ゲーム画面（シンプルモード）](docs/screenshot_prototype.png)

- **Web デモ（GitHub Pages）**: https://nyenuwai-2nd.github.io/GrandStrategyEngine/
  - 日本 8 地方（既定、`#regions`）のほか、画面内のメニュー／陣営選択画面または URL 末尾の `#simple`（旧 `#prototype` 互換）でシンプルモード（日本 4 陣営）、`#fictional` で架空の大陸、`#en` / `#ja` で表示言語（未指定時はブラウザ言語から自動判定）、`#webgl` で WebGL2 バックエンドに切り替えられます（技術デモのため勝敗バランスは未調整です）。

## プロジェクト概要

設計は **「完全決定論コアの UI/GPU 非依存」** と **「外部クレート最小」** を軸に 3 層へ分離しています。詳細は [docs/architecture.md](docs/architecture.md) を参照してください。

- **設計思想**: コアのシミュレーションではランタイム浮動小数点を排した固定小数点（`Fixed`）・決定論順序（`BTreeMap`・ID 昇順）・乱数シードと状態ハッシュ検証（`data_hash` / `state_hash`）を徹底し、ネイティブ／CLI／MCP／WebAssembly で同じ手順から同じ結果を再現できます。
- **データ層** (`assets/japan_regions/` / `assets/prototype/` / `assets/examples/fictional_continent/` / `assets/`): シナリオ・暦・マップ・部隊種類・資源・イベント・決定・ローカライズなどの JSON と画像。
  - `assets/japan_regions/`: 57 プロヴィンス（北海道を振興局単位で 7 分割＋他 50 県は変更なし）・8 ステート・8 陣営・外洋航路 6 本の日本 8 地方（Web デモ既定）。
  - `assets/prototype/`: 53 プロヴィンス（北海道を道南・道央・道東に分けた 49 県＋佐渡島・対馬・淡路島・奄美大島）・8 ステート・4 陣営（東日本連邦・中日本同盟・西日本連合・九州連合）・地形 3 種（平地・山地・島）のシンプルモード。
  - `assets/examples/fictional_continent/`: 複数兵科・複数資源・地形・画像アセット・地域語表を含めたデータ駆動の第 2 シナリオ（架空の大陸）。
  - `assets/`: 3 陣営の M3 回帰テスト用ベースライン。
- **シミュレーションコア** (`crates/gsg-core`): UI・GPU・通信に依存しない純 Rust の世界モデル（依存は `serde` / `serde_json` / `image`(png のみ) / `thiserror` のみ）。コマンド・時間・経路探索・決定論ハッシュ・式評価／イベント・NPC AI・VFS を持ちます。
- **フロントエンド / ツール**:
  - デスクトップ／Web GUI (`crates/gsg-app`: eframe + wgpu + egui)
  - ヘッドレス CLI (`crates/gsg-cli`: 検証・再生・長期オブザーバー `observe`)
  - AI エージェント向け MCP サーバ (`crates/gsg-mcp`: stdio JSON-RPC 2.0、詳細は [crates/gsg-mcp/README.md](crates/gsg-mcp/README.md) と [docs/agent_skills/gsg-balance/SKILL.md](docs/agent_skills/gsg-balance/SKILL.md))
  - マップ生成ツール (`crates/gsg-mapgen`)

## 必要環境

- **Rust 1.95 以上**。`crates/gsg-app/Cargo.toml` の `rust-version = "1.95"` に合わせています。`rustup` で stable を入れてください。
- GPU が wgpu のバックエンド（Windows は DirectX 12 / Vulkan など）に対応していること。
- Linux でビルドする場合は、eframe の公式 README で案内されている apt パッケージが必要です（CI の `.github/workflows/ci.yml` と同じ内容）。

  ```sh
  sudo apt-get install -y pkg-config libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libasound2-dev libssl-dev
  ```

## クイックスタート

リポジトリのルートで実行します。

```sh
# GUI の起動（既定の探索で assets/prototype/＝シンプルモードを読み込みます）
cargo run --release -p gsg-app

# 日本 8 地方で GUI を起動する
cargo run --release -p gsg-app -- --assets assets/japan_regions

# 第 2 シナリオ（架空の大陸）で GUI を起動する
cargo run --release -p gsg-app -- --assets assets/examples/fictional_continent

# M3 ベースラインデータ（資源・勝敗なし）を明示する
cargo run --release -p gsg-app -- --assets assets

# 開発者モード + 起動時に指定プロヴィンスを選択しておく
cargo run --release -p gsg-app -- --dev --select 13

# ヘッドレス AI 長期オブザーバー（シード 1〜30 の決着統計）
cargo run --release -p gsg-cli -- observe --assets assets/prototype --seeds 1..30

# AI エージェント向け MCP サーバをビルドする（target/release/gsg-mcp）
cargo build --release -p gsg-mcp
```

`--assets <dir>` を省略した場合、次の順に `data/realms.json`（旧名 `countries.json` も可）があるアセットを探します（各階層で `assets/prototype/` を優先し、無ければ `assets/` を読み込みます）。

1. カレントディレクトリの `assets/prototype/` → `assets/`
2. カレントディレクトリから `../../assets/prototype/` → `../../assets/`（`crates/gsg-app` から実行した場合）
3. 実行ファイルの親フォルダ（以降、祖先を 4 段まで）の `assets/prototype/` → `assets/`

`--assets` で指定したディレクトリが妥当でない場合は探索せず、GUI は空の地図で起動してコンソール（開発者モードで F1）にエラーを表示します。見つからない場合も同様です。

## GUI の基本操作

| 操作 | 内容 |
| :--- | :--- |
| 左クリック | プロヴィンスを選択。ユニットマーカーをクリックするとその場の自陣営ユニット全員を選択（`Shift` / `Ctrl` 押下で追加選択）。戦闘バッジをクリックすると戦場を選択。 |
| `Shift` + ドラッグ / 長押しドラッグ | 範囲選択（枠内の自陣営ユニットをまとめて選択）。 |
| 軍パネル行クリック | その部隊だけを選択（`Ctrl` / `Shift` 押下で個別トグル）。軍パネル下段の「全員選択」「半分選択」も利用可能。 |
| `H` | 選択中の部隊を半分に絞る（2 部隊以上選択時）。 |
| 右クリック | ユニットを選択中に、地図上の行き先へ移動命令を出す（軍パネル「移動先を選ぶ」→ タップでも可）。 |
| ドラッグ | 地図をパン（移動）する。 |
| マウスホイール / ピンチ | カーソル位置を中心にズームする。 |
| `Esc` | 開いているカード（操作ガイドなど）やメニューを閉じる → ユニット選択の解除 → 部隊パネルを閉じる → プロヴィンス選択の解除。 |
| `Space` | 一時停止 / 再生を切り替える。 |
| `+` / `-` | ゲーム速度を 1〜5 で上げ下げする。 |
| `1` / `2` / `3` / `4` | マップモードを 国 / 地方 / 県 / 外交 に切り替える。外交マップは、同盟（緑）・戦争（赤の斜線）・停戦（黄）を色で、戦争中と同盟中の国どうしを線で見せる。国をクリックすると、その国から見た関係に切り替わる。 |
| `Home` / `R` | カメラを初期位置に戻す。 |
| `F5` / `F9` | クイックセーブ / クイックロード（右上メニュー `☰` からは自動一時停止「重要イベントで自動一時停止」のオン・オフ切替も可能。Web 版ではブラウザ更新と重なるためメニューの「クイックセーブ」から保存）。 |
| `☰` →「操作ガイド」 | 初回操作ガイド（部隊を動かす・首都と編成・講和の 3 枚）を開き直す。ガイドは対局を始めたとき最初の 1 回だけ自動で出ます。 |
| `F12`（または `--dev`） | 開発者モードのオン・オフを切り替える。 |
| `F1`（または `` ` ``） | コンソールを開閉する（**開発者モードでのみ有効**）。 |

## コンソール（開発者モード + F1）の主なコマンド

コマンド名と国タグ（`EJP` など）は大文字小文字を区別しません。`help` で全一覧を表示できます。

| コマンド | 例 | 内容 |
| :--- | :--- | :--- |
| `war <TAG> <TAG>` | `war EJP WJP` | 宣戦する |
| `peace <TAG> <TAG> [cede]` | `peace EJP WJP cede` | 講和する（占領を解除。`cede` を付けると占領地を割譲、首都は除く） |
| `propose <FROM> <TO> [cede]` | `propose EJP WJP cede` | 講和を提案する（AI はその場で判定、プレイヤーには保留） |
| `respond <FROM> <TO> <yes\|no>` | `respond WJP EJP yes` | `FROM` からの講和の提案に `TO` が答える |
| `ally <TAG> <TAG>` | `ally KAN KIN` | 同盟を結ばせる（開発者用。条件を飛ばす。別名 `form_alliance`） |
| `propose_ally <FROM> <TO>` | `propose_ally KAN KIN` | 同盟を提案する（AI はその場で判定、プレイヤーには保留。別名 `propose_alliance`） |
| `respond_ally <FROM> <TO> <yes\|no>` | `respond_ally KIN KAN yes` | `FROM` からの同盟の提案に `TO` が答える（別名 `respond_alliance`） |
| `unally <TAG> <TAG>` | `unally KAN KIN` | 同盟を破棄する（停戦が始まる。別名 `break_alliance`） |
| `coalition <TAG> <TARGET>` | `coalition KYU CHU` | `TARGET` への包囲網に加わる（別名 `join_coalition`） |
| `leave_coalition <TAG> <TARGET>` | `leave_coalition KYU CHU` | `TARGET` への包囲網から抜ける |
| `spawn <TAG> <province_id>` | `spawn EJP 1` | ユニットを配置する |
| `move <unit_id> <province_id>` | `move 1 13` | ユニットを移動させる |
| `stop <unit_id>` / `disband <unit_id>` | `stop 1` | 移動を止める / ユニットを解散する |
| `setowner <state_id> <TAG>` | `setowner 6 EJP` | ステートの所有国を変える |
| `setcontroller <province_id> <TAG>` | `setcontroller 34 EJP` | プロヴィンスの占領国を変える |
| `annex <TARGET_TAG> <BY_TAG>` | `annex WJP EJP` | 国を併合する |
| `path <from_id> <to_id> [same_owner]` | `path 23 13` | 経路を地図に表示する（`path clear` で消去） |
| `units [TAG]` | `units EJP` | ユニット一覧（兵力つき） |
| `battles` | `battles` | 進行中の戦闘の一覧 |
| `hash` | `hash` | `data_hash` と `state_hash` を表示 |
| `info [province_id]` / `adj [province_id]` | `info 13` | プロヴィンス情報 / 隣接プロヴィンス |
| `mapmode <country\|state\|province\|diplomacy>` | `mapmode state` | マップモードを切り替える |
| `pause` / `speed <1..5>` / `tick <N>` | `tick 24` | 一時停止 / 速度 / N ティック進める |
| `reload` | `reload` | `assets/` を再読み込みする（失敗時は状態を変えない） |

`setstrength` はデバッグ用に兵力を直接設定します。

## gsg-cli と gsg-mcp

`gsg-cli` は GUI なしでシミュレーションを進めたり、データを検査したりします。`--assets` の扱いは `gsg-app` と同じです。

```sh
# データの整合性を検証する
cargo run --release -p gsg-cli -- validate --assets assets

# 48 ティック進めて結果を JSON で出力する
cargo run --release -p gsg-cli -- run --ticks 48 --json

# コマンドを時刻つきで実行し、24 ティックごとのハッシュとリプレイログを保存する
cargo run --release -p gsg-cli -- run --ticks 48 --cmd "war EJP WJP" --cmd "@24 peace EJP WJP" --checksum-every 24 --replay-out replay.json

# 保存したリプレイを再生して検証する（ハッシュが一致すれば REPLAY OK）
cargo run --release -p gsg-cli -- replay --replay replay.json

# プロトタイプで AI 同士をシード 1〜30 で対局させ、勝者の内訳と決着日数を集計する
cargo run --release -p gsg-cli -- observe --assets assets/prototype --seeds 1..30

# AI の日ごとの判断理由を JSON Lines で保存し、終了時に式の値を出す
cargo run --release -p gsg-cli -- run --assets assets/prototype --ticks 2400 --ai-all --dump-ai ai.jsonl --eval "@EJP: realm.strength"
```

主なオプション:

- `run`: `--ticks <N>`（必須）、`--cmd "[@<tick> ]<コンソール行>"`（繰り返し指定可）、`--seed <u64>`、`--checksum-every <K>`、`--replay-out <file>`、`--strict`（コマンド拒否時に終了コード 2 で止まる）、`--dump-units`、`--dump-battles`、`--dump-realms`、`--ai-all` / `--player <TAG>`、`--dump-ai <file>`（AI の判断理由）、`--eval "[@TAG:] <式>"`（終了時の式の値。繰り返し指定可）、`--json`。
- `replay`: `--replay <file>`（必須）、`--json`。
- `validate`: `--json`。
- `observe`: `--seeds <a>..<b>`（必須）、`--days <n>`（1 局の最大日数）、`--json`（同じシード群なら出力が一致）、`--timing`（実行時間と ms/year）。各局は全陣営を AI 担当にして決着した日で止め、`run --seed <s> --ai-all --ticks <end_tick>` と同じ `end_state_hash` になります。
  M4c-2 で `--years <n>`（100 年オブザーバーは `--years 100`）、`--jobs <n>`（並列。結果は変わらない）、`--timeline <日>`（陣営ごとの陸地の推移）、`--max-win-share <‰>`・`--max-undecided <‰>`・`--max-errors <n>`（バランスの基準。外れたら終了コード 4）を足しました。イベントと決定の回数、効果の失敗も数えます。
- `gsg-mcp`（M4c-2）: AI エージェント向けの stdio MCP サーバー（`validate_assets` / `simulate` / `observe` / `list_decisions` / `list_projects` / `list_buildings`）です。詳細は [crates/gsg-mcp/README.md](crates/gsg-mcp/README.md) と [docs/agent_skills/gsg-balance/SKILL.md](docs/agent_skills/gsg-balance/SKILL.md) を参照してください。

`--cmd` には状態を変えるコマンドだけを指定できます。`hash` / `units` / `path` などの問い合わせは GUI のコンソールで使います。CLI で一覧を見たい場合は `run --dump-units` / `--dump-battles` を、式の値は `run --eval` を使ってください。変数・式・AI 方針（`data/variables.json`・`ai_profiles`）の書き方は [docs/m4b1_reference.md](docs/m4b1_reference.md)、部隊の種類・地形・複数資源・文言の表の書き方は [docs/m4d_reference.md](docs/m4d_reference.md)、イベントと決定（政策）の書き方は [docs/m4b2_reference.md](docs/m4b2_reference.md) にあります。データだけで作った第 2 シナリオ（架空の大陸）は `--assets assets/examples/fictional_continent` で起動できます。

## テストと clippy

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p gsg-app -p gsg-core --target wasm32-unknown-unknown -- -D warnings
```

GitHub Actions では、push（`main`）と pull_request で上のテストおよびネイティブ・`wasm32-unknown-unknown` 両方の clippy を Linux ランナー（`ubuntu-latest`）で実行します（`.github/workflows/ci.yml`）。

## 配布パッケージ（Windows）

`v*` タグの push、または GitHub の Actions 画面からの手動実行（`workflow_dispatch`）で、Windows 向けの zip を作ります（`.github/workflows/release.yml`）。タグ push の場合はドラフトの GitHub Release に添付されます。zip の中身は次のとおりです。

```text
GrandStrategyEngine-<ref>-windows-x64/
  gsg-app.exe
  gsg-cli.exe
  LICENSE-MIT
  LICENSE-APACHE
  assets/
```

展開後、フォルダ内で引数なしに `gsg-app.exe` を起動すれば、隣の `assets/` が使われます。

## Web 版（WebAssembly デモ）

`gsg-app` は WebAssembly（`wasm32-unknown-unknown`）向けに書き出せます。描画はブラウザの WebGPU を優先し、利用できない環境では WebGL2 に自動で切り替わります（GitHub Pages へは `.github/workflows/pages.yml` で自動ビルド・配信されます）。

```bash
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130   # Cargo.lock の wasm-bindgen と同じ版
python3 tools/subset_web_font.py --out web_font.otf        # Noto Sans CJK を JIS X 0208 + 使用文字へ軽量化（任意で --font 指定）
tools/build_web.sh web_out web_font.otf                    # 静的ファイル一式を生成
python3 -m http.server -d web_out 8000                     # http://localhost:8000/ を開く
```

- ページは起動時に `manifest.txt` に並んだアセットと日本語フォントを取得します。
- 陣営選択画面や右上のメニュー `☰` から「日本 8 地方」「シンプルモード」（日本 4 陣営）「架空の大陸」を切り替えられるほか、URL 末尾のハッシュ（`#regions` / `#simple`［旧 `#prototype` 互換］ / `#fictional` / `#en` / `#ja` / `#dev` / `#webgl`、コンマ区切りで併用可）でも指定できます。
- セーブやリプレイはブラウザの `localStorage` に永続化されます（約 5 MB の容量上限に達した場合はコンソールおよび画面通知で警告します）。ブラウザでは `F5` がページ再読み込みになるため、クイックセーブはメニュー `☰` の「クイックセーブ」から行ってください（`F9` でロードできます）。

## 開発の状況（M6）

M5 で「首都を守り、占領地を講和で自国領にする」遊びを通しで試遊できるようにし、M6 では外交（防衛同盟・包囲網）・日本 8 地方シナリオ・英語対応・効果音・大規模マップ性能検証（Wave 1）まで進めました。v0.2.0 までの変更一覧は [docs/release_notes_v0.2.md](docs/release_notes_v0.2.md) を参照してください。

1. **M5a — 首都と要衝**: 修正値レイヤー（`data/modifiers.json`）、`on_actions`、構造化診断ログ、首都・大都市のマーカーと臨時首都、数値の内訳カード。
2. **M5b — 割譲講和**: 県単位の所有、白紙講和と占領地での講和、停戦、受諾見込み（〇/×）、AI からの講和の提案。
3. **M5c — 国名ラベルと初回ガイド**: 国家モードの国名ラベル（支配に合わせて動き、1 陣営に 1 つ）、結果共有カードの国名、初回操作ガイド（3 枚）。
4. **M6 — 外交（防衛同盟と包囲網）・日本 8 地方・英語対応・効果音**: `rules.diplomacy` を持つシナリオ限定の防衛同盟・包囲網、日本 8 地方シナリオ（57 県・8 陣営・外洋航路 6 本）、英語 UI／シナリオ `loc/en.json`、合成＆WAV/OGG 効果音、AI 降伏。

- **大規模マップ性能検証（Wave 1）**: [docs/stress_test_large_map.md](docs/stress_test_large_map.md) の結果（単純矩形格子の合成マップ 10,032 県・80 か国・5632×2048 px、seed 1・Windows ネイティブ実測：Wave 1 最適化後・外交 ON でヘッドレス 365 日 **4.63 秒**・エラー 0、最適化前のヘッドレス ピーク RAM 62 MB［実 GPU GUI は 398.7 MB］、外交パネル 100×、`country_labels` 高速化＋再生中 4 Hz 間引き）。

全体の計画は [docs/architecture.md](docs/architecture.md) にあります。

## ローカル専用データ

`local_maps/` はローカル専用で、git の管理対象外です（`.gitignore` で除外）。リポジトリにも配布パッケージにも含まれません。

## ドキュメント

- [README.en.md](README.en.md): English README
- [docs/scenario_quickstart.md](docs/scenario_quickstart.md): 30 分で自分のシナリオを作るチュートリアル（冒頭に英語概要あり）
- [docs/m6_reference.md](docs/m6_reference.md): M5b 講和・M6 外交のデータ形式の手引き（冒頭に英語概要あり）
- [docs/architecture.md](docs/architecture.md): 全体アーキテクチャ・開発ロードマップ・将来の方針（計画の正本）
- [docs/handoff.md](docs/handoff.md): 最新の引継書（現在地・確認待ち・次の作業・守ること）
- [docs/release_notes_v0.2.md](docs/release_notes_v0.2.md): v0.2.0 のリリースノート
- [docs/stress_test_large_map.md](docs/stress_test_large_map.md): 大規模マップ負荷実験レポート（10,032 県・Wave 1 最適化 Before/After）
- [docs/balance_japan_regions.md](docs/balance_japan_regions.md): 日本 8 地方シナリオのバランス調整記録
- [docs/mockups/m5c/m5c_design_spec.md](docs/mockups/m5c/m5c_design_spec.md): 国名ラベルと初回操作ガイドの画面仕様
- [docs/m4b1_reference.md](docs/m4b1_reference.md) / [docs/m4d_reference.md](docs/m4d_reference.md) / [docs/m4b2_reference.md](docs/m4b2_reference.md): M4b-1・M4d・M4b-2 のデータ形式の手引き
- [docs/roadmap_proposal.md](docs/roadmap_proposal.md): ロードマップの改訂提案（改訂の経緯と各段階の範囲・DoD の詳細。改訂 2.1 まで）
- [crates/gsg-mcp/README.md](crates/gsg-mcp/README.md) / [docs/agent_skills/gsg-balance/SKILL.md](docs/agent_skills/gsg-balance/SKILL.md): AI エージェント向け MCP サーバ・バランス調整手順
- [docs/milestone2_plan.md](docs/milestone2_plan.md) / [docs/milestone2_5_instructions.md](docs/milestone2_5_instructions.md) / [docs/milestone3a_instructions.md](docs/milestone3a_instructions.md) / [docs/milestone3b_instructions.md](docs/milestone3b_instructions.md) / [docs/milestone3c_instructions.md](docs/milestone3c_instructions.md) / [docs/milestone4a_instructions.md](docs/milestone4a_instructions.md): 各マイルストーンの計画・実装記録

## ライセンス

本リポジトリのソースコードは **MIT License** または **Apache License, Version 2.0**（`MIT OR Apache-2.0`）のデュアルライセンスで公開しています。詳細は [LICENSE-MIT](LICENSE-MIT) および [LICENSE-APACHE](LICENSE-APACHE) を参照してください。

Web デモに同梱する日本語サブセットフォント（Noto Sans CJK JP ベース）は **SIL Open Font License 1.1** の下で提供されます。ライセンス本文は [fonts/LICENSE-NotoSansCJK.txt](fonts/LICENSE-NotoSansCJK.txt) を参照してください。
