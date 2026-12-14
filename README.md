# GrandStrategyEngine

完全決定論・AI エージェント連携を前提にした、Rust 製の 2D グランドストラテジーエンジンです。既定では 4 陣営（`assets/prototype/`）の最小プロトタイプを起動し、陣営選択から決着・敗北までを一通り試遊できます。

## プロジェクト概要

設計は 3 層に分かれています。詳細は [docs/architecture.md](docs/architecture.md) を参照してください。

- **データ層** (`assets/prototype/` / `assets/`): シナリオ・暦・マップ・ユニットなどの JSON と画像。`assets/prototype/` は 47 プロヴィンス・8 ステート・4 陣営（東日本連邦・中日本同盟・西日本連合・九州連合）の試遊用プロトタイプ、`assets/` は 3 陣営の M3 回帰テスト用ベースラインです。
- **シミュレーションコア** (`crates/gsg-core`): UI と GPU に依存しない純 Rust の世界モデル。コマンド・時間・経路探索・決定論ハッシュ・NPC AI を持つ。
- **フロントエンド / ツール**: デスクトップ GUI (`crates/gsg-app`、eframe + wgpu + egui)、ヘッドレス CLI (`crates/gsg-cli`)、マップ生成ツール (`crates/gsg-mapgen`)。いずれもコアの薄いクライアント。

## 必要環境

- **Rust 1.95 以上**。`crates/gsg-app/Cargo.toml` の `rust-version = "1.95"` に合わせています。`rustup` で stable を入れてください。
- GPU が wgpu のバックエンド（Windows は DirectX 12 / Vulkan など）に対応していること。
- Linux でビルドする場合は、eframe の公式 README で案内されている apt パッケージが必要です（CI の `.github/workflows/ci.yml` と同じ内容）。

  ```sh
  sudo apt-get install -y pkg-config libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev libssl-dev
  ```

## ビルドと起動

リポジトリのルートで実行します。

```sh
# GUI の起動（既定の探索で assets/prototype/ を読み込みます）
cargo run --release -p gsg-app

# M3 ベースラインデータ（資源・勝敗なし）を明示する
cargo run --release -p gsg-app -- --assets assets

# 開発者モード + 起動時に指定プロヴィンスを選択しておく
cargo run --release -p gsg-app -- --dev --select 13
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
| `Esc` | ユニット選択の解除 → 部隊パネルを閉じる → プロヴィンス選択の解除。 |
| `Space` | 一時停止 / 再生を切り替える。 |
| `+` / `-` | ゲーム速度を 1〜5 で上げ下げする。 |
| `1` / `2` / `3` | マップモードを 国 / 地方 / 県 に切り替える。 |
| `Home` / `R` | カメラを初期位置に戻す。 |
| `F5` / `F9` | クイックセーブ / クイックロード（右上メニュー `☰` からは自動一時停止「重要イベントで自動一時停止」のオン・オフ切替も可能）。 |
| `F12`（または `--dev`） | 開発者モードのオン・オフを切り替える。 |
| `F1`（または `` ` ``） | コンソールを開閉する（**開発者モードでのみ有効**）。 |

## コンソール（開発者モード + F1）の主なコマンド

コマンド名と国タグ（`EJP` など）は大文字小文字を区別しません。`help` で全一覧を表示できます。

| コマンド | 例 | 内容 |
| :--- | :--- | :--- |
| `war <TAG> <TAG>` | `war EJP WJP` | 宣戦する |
| `peace <TAG> <TAG>` | `peace EJP WJP` | 講和する（占領を解除） |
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
| `mapmode <country\|state\|province>` | `mapmode state` | マップモードを切り替える |
| `pause` / `speed <1..5>` / `tick <N>` | `tick 24` | 一時停止 / 速度 / N ティック進める |
| `reload` | `reload` | `assets/` を再読み込みする（失敗時は状態を変えない） |

`setstrength` はデバッグ用に兵力を直接設定します。

## gsg-cli（ヘッドレス CLI）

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
- `gsg-mcp`（M4c-2）: AI エージェント向けの MCP サーバーです（`cargo build --release -p gsg-mcp`）。道具と使い方は `crates/gsg-mcp/README.md` と `docs/agent_skills/gsg-balance/SKILL.md` にあります。

`--cmd` には状態を変えるコマンドだけを指定できます。`hash` / `units` / `path` などの問い合わせは GUI のコンソールで使います。CLI で一覧を見たい場合は `run --dump-units` / `--dump-battles` を、式の値は `run --eval` を使ってください。変数・式・AI 方針（`data/variables.json`・`ai_profiles`）の書き方は `docs/m4b1_reference.md` に、部隊の種類・地形・複数資源・文言の表の書き方は `docs/m4d_reference.md` に、イベントと決定（政策）の書き方は `docs/m4b2_reference.md` にあります。データだけで作った第二シナリオ（架空の大陸）は `--assets assets/examples/fictional_continent` で起動できます。

## テストと clippy

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

GitHub Actions では、push（`main`）と pull_request で上の 2 つを Linux ランナー（`ubuntu-latest`）で実行します（`.github/workflows/ci.yml`）。

## 配布パッケージ（Windows）

`v*` タグの push、または GitHub の Actions 画面からの手動実行（`workflow_dispatch`）で、Windows 向けの zip を作ります（`.github/workflows/release.yml`）。タグ push の場合はドラフトの GitHub Release に添付されます。zip の中身は次のとおりです。

```text
GrandStrategyEngine-<ref>-windows-x64/
  gsg-app.exe
  gsg-cli.exe
  assets/
```

展開後、フォルダ内で引数なしに `gsg-app.exe` を起動すれば、隣の `assets/` が使われます。

## Web 版（試作）

`gsg-app` は WebAssembly（`wasm32-unknown-unknown`）にも書き出せます。描画はブラウザの WebGPU を優先し、使えなければ WebGL2 に切り替わります。

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130   # Cargo.lock の wasm-bindgen と同じ版
tools/build_web.sh web_out path/to/NotoSansJP.otf  # 日本語フォントは別に用意する
python3 -m http.server -d web_out 8000             # http://localhost:8000/ を開く
```

ページは起動時に `manifest.txt` に並んだアセットとフォントを取得します。URL の末尾に `#fictional` を付けると架空の大陸、`#dev` で開発者モード、`#webgl` で WebGL2 での描画になります。セーブはブラウザの localStorage に保存されます。ブラウザでは F5 がページの再読み込みになるため、クイックセーブはメニューから行ってください。

## ローカル専用データ

`local_maps/` はローカル専用で、git の管理対象外です（`.gitignore` で除外）。リポジトリにも配布パッケージにも含まれません。

## ドキュメント

- [docs/architecture.md](docs/architecture.md): 全体アーキテクチャ・開発ロードマップ・将来の方針（計画の正本）
- [docs/m4b1_reference.md](docs/m4b1_reference.md) / [docs/m4d_reference.md](docs/m4d_reference.md) / [docs/m4b2_reference.md](docs/m4b2_reference.md): M4b-1・M4d・M4b-2 のデータ形式の手引き
- [docs/roadmap_proposal.md](docs/roadmap_proposal.md): ロードマップの改訂提案（改訂の経緯と各段階の範囲・DoD の詳細。改訂 2.1 まで）
- [docs/milestone2_plan.md](docs/milestone2_plan.md): M2 の計画
- [docs/milestone2_5_instructions.md](docs/milestone2_5_instructions.md): M2.5 の実装指示
- [docs/milestone3a_instructions.md](docs/milestone3a_instructions.md) / [docs/milestone3b_instructions.md](docs/milestone3b_instructions.md) / [docs/milestone3c_instructions.md](docs/milestone3c_instructions.md): M3a〜M3c の実装指示
- [docs/milestone4a_instructions.md](docs/milestone4a_instructions.md): M4a の実装指示（Step 7: 仕上げを含む）

## ライセンス

未定（現在は非公開）。
