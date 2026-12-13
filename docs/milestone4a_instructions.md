# Milestone 4a 実装指示：遊べる最小プロトタイプ

前提資料: [`docs/architecture.md`](architecture.md)（「開発ロードマップ」「将来の方針」の M4a 項）、[`docs/roadmap_proposal.md`](roadmap_proposal.md)（M4a の詳細とリスク）、[`docs/milestone3c_instructions.md`](milestone3c_instructions.md)。
現行コード（`21c1413`、M3c 完了）に照らした実装指示です。

M4a の目的: **プレイヤー 1 人対 NPC AI で、小規模マップの 1 局を開始から決着まで、コンソールを使わずに遊べる**状態にする。その上で試遊し、M4b（データ駆動）で本当に必要な機能を見極める。

## 0. 共通ルール

- M3 までの共通ルールをすべて引き継ぐ（gsg-core は UI/GPU 非依存、外部クレート追加なし、シミュレーション中に浮動小数・`HashMap` 反復順・時刻・スレッドを使わない、`data_hash` は静的データのみ・`state_hash` は動的状態のみ）。
- 各 Step の完了条件: `cargo test --workspace` 全件パス、`cargo clippy --workspace --all-targets -- -D warnings` 警告ゼロ、`cargo run -p gsg-app` で日本地図が従来どおり操作できる。v0.1 の CI が入った後は CI もグリーンであること。
- **着手前の影響調査**: 変更が及ぶファイル・公開 API・JSON フィールドを一覧化して報告に含める。
- **既存の `assets/`（日本地図）は回帰テストの基準**。新しいルールはすべて任意指定にし、`assets/` の `data_hash` と既存テストの挙動を変えない。プロトタイプ用の設定は `assets/prototype/`（Step 6）に置く。
- **動的状態を足したら、`state_hash` と `WorldSave` の両方に入れる**。Step 1 の継続軌跡テスト（下記）で入れ忘れを検出する。
- `local_maps/` は git 管理外。コミット・テストへの組み込み禁止。
- git commit はユーザーの指示があったときのみ行う。

## 実装順序

```text
Step 1 (並列) セーブ／ロード (gsg-core / gsg-cli)      Step 2 (並列) UI の土台 (gsg-app)
        ↓                                                     │
Step 3 (直列) 資源・補充・編成・勝敗 (gsg-core / gsg-cli)       │
        ↓                                                     │
Step 4 (直列) 決定論 NPC AI (gsg-core / gsg-cli)               │
        ↓                                                     ↓
Step 5 (直列) プレイヤー操作の GUI 統合 (gsg-app)  ←───────────┘
        ↓
Step 6 (直列) プロトタイプシナリオとバランス調整 (assets/prototype/)
```

Step 1 と Step 2 は変更ファイルが重ならないので並行してよい。Step 2 は Step 3・4 とも並行できる。

---

## Step 1: セーブ／ロード（`WorldSave`）

### 変更内容
1. `crates/gsg-core/src/save.rs` を新設し、`WorldSave`（serde JSON）を実装する。
   - `pub const SAVE_FORMAT_VERSION: u32 = 1;`
   - 保存するのは**動的状態だけ**: `save_format_version`、`state_hash_version`、`data_hash`（`"0x"` 16 進文字列）、`expected_state_hash`（同）、`tick`、`rng` の内部状態、`states[].owner`、`provinces[].controller`、`realms[].parent`、`units`（strength・movement を含む）、`next_unit_id`、`wars`、`battles`、`next_battle_id`。静的データ（マップ・画素・名前・色・ルール）は含めない。
   - `#[serde(deny_unknown_fields)]`。`u64` は 16 進文字列で書く（リプレイと同じ規則）。
2. `World::to_save(&self) -> WorldSave` と `World::apply_save(&mut self, save: &WorldSave) -> Result<(), SaveError>`。
   - 手順: バージョン検査 → `data_hash` 照合 → **一時コピー上で**状態を反映し、不変条件（ID 範囲、`units` / `battles` の ID 昇順、戦闘参加ユニットの存在、占領は戦争中の陣営間のみ、など）を検査 → `state_hash` が `expected_state_hash` と一致することを確認 → 成功したら `self` と入れ替え、LUT の dirty を立てる。どこで失敗しても `self` は変えない。
   - `SaveError`: `UnsupportedVersion` / `StateHashVersionMismatch` / `DataHashMismatch { expected, actual }` / `Invalid { reason }` / `StateHashMismatch { expected, actual }`。
3. `gsg-cli run` に `--load <file>`（開始前に復元。開始 tick はセーブの tick になる）と `--save-out <file>`（終了時に保存）を追加。`--load` と `--replay-out` を同時に使う場合、リプレイの `start_tick` はセーブの tick とする。
4. `.gitignore` に `/saves/` を追加。

### テスト
- **継続軌跡ヘルパ** `assert_save_load_trajectory_eq(world, setup, t, n)` を `test_support` に置く: 「`t` tick 進めてセーブ → 別の `World` にロード → さらに `n` tick 進めた `state_hash`」と「止めずに `t + n` tick 進めた `state_hash`」が一致することを検査する。`n` は日付境界・戦闘解決をまたぐ長さにする。**Step 3・4 のテストでもこのヘルパを使う**。
- 戦闘中・移動途中（`progress > 0`）・傀儡あり・複数の戦争中の状態で `to_save → JSON → apply_save` してロード直後の `state_hash` が一致。
- アセットを 1 か所変えると `DataHashMismatch`、JSON を改ざんすると `StateHashMismatch` または `Invalid` になり、どちらも元の `World` が無変更。
- **バージョン番号は定数参照で書く**: テスト中で `STATE_HASH_VERSION` / `SAVE_FORMAT_VERSION` の値をリテラルで書かない（Step 3・4 でバージョンを上げたときに無駄な修正が出ないように）。

---

## Step 2: UI の土台

### 変更内容
1. `crates/gsg-app/src/ui/theme.rs` を新設し、最小のデザイントークンを定義する: パネル背景、枠線、主テキスト、補助テキスト、強調色、成功・警告・危険、余白、角丸、文字サイズの段階（3〜4 段）。起動時に `egui::Style` / `Visuals` に適用する。`hud.rs` / `console.rs` / `units.rs` / `battles.rs` に散らばった色・余白のリテラルをトークン参照に置き換える。
2. `UiMode { Player, Developer }` を gsg-app に追加（既定 `Player`。`--dev` 引数と `F12`、`AppCommand::ToggleDevMode` で切り替え）。`World` には持たせない。
   - **プレイヤーモード**: 上部バーから リロード・隣接線・GPU 転送数・画像サイズ・コンソールボタンを隠す。ツールチップと選択パネルから内部の数値（`ProvinceId` / `StateId` / `UnitId` / RGB）を隠す。`F1` のコンソールは開発者モードでのみ開く。
   - **開発者モード**: 現状の表示すべてと、`state_hash` の短縮表示。
3. 表記の統一: 「国家 (Country)」のような日英併記をやめ、`scenario.labels` の日本語ラベルだけにする。閉じるボタンなどの記号（✕ など）は egui の図形で描いた簡単なアイコンにする。通知文の語尾・用語のゆれを揃える。

### テスト・確認
- `UiMode` の切り替えで `World::state_hash()` が変わらない。
- 既存の GUI テスト（選択パネル、マップモード、2 段コンソール）が全件通る。プレイヤーモードで内部 ID が表示されないことのテストを足す。
- 日本地図で両モードのキャプチャ（リポジトリ外に保存）を報告に含める。

---

## Step 3: 資源・補充・編成・勝敗

### 変更内容
1. **資源**
   - 各 Realm の動的状態として `stockpile: Fixed`（`World` 内の `RealmId` 添字の `Vec<Fixed>` など。`Realm` 構造体は静的データなので混ぜない）。
   - `realms.json` で任意の初期値 `"stockpile"`。省略時は `rules.initial_stockpile`。
   - `scenario.json` の `labels` に `resource`（既定「物資」）。
   - `rules` に追加（すべて任意。**未指定なら資源の仕組み全体が無効で、M3c の挙動・`data_hash` が変わらない**）: `initial_stockpile`、`max_stockpile`、`base_daily_income`、`province_daily_income`（支配している陸プロヴィンス 1 つあたり）、`reinforce_cost_per_strength`、`recruit_cost`、`recruit_initial_strength`。
2. **日次処理の順序**（日付が変わった tick、既存の回復の位置で）: **収入 → 補充（回復） → 勝敗判定**（Step 4 で AI がこの後に入る）。
   - 収入: 最上位でない Realm も自分の支配地ぶんを得る。`max_stockpile` で頭打ち。
   - 補充: `reinforce_cost_per_strength > 0` のとき、回復量 × コストを所有国の `stockpile` から払う。足りないときは **`UnitId` 昇順の先着順**に、払える分だけ回復させる（最後の 1 体は払える量まで部分回復、それ以降は回復しない）。
3. **編成** `SimCommand::RecruitUnit { owner, province }`: `owner` が `controller == Some(owner)` で支配する陸プロヴィンスで、そこで戦闘が起きておらず、`stockpile >= recruit_cost` のとき。兵力 `recruit_initial_strength` のユニットを作る。デバッグ用の `SpawnUnit` は残す。
   - **追補（Step 4 の後に適用）**: 既定では、編成できるのは**自国が所有し、かつ自国が支配している**土地だけ（占領中の敵地では編成できない）。`rules.recruit_in_occupied`（任意、既定 `false`）を `true` にすると、占領地でも編成できる。特殊能力を持つ国や内戦の処理のために、将来は国ごとの設定（M4b のデータ駆動）でも切り替えられるようにする想定。`data_hash` には指定したときだけ含める。
4. **勝敗** `rules.victory_land_ratio`（0〜1、未指定なら勝敗判定なし）と任意の `rules.max_days`:
   - 日次処理の最後に判定する。最上位陣営ごとに「その陣営が支配する陸プロヴィンス数 ÷ 全陸プロヴィンス数」を `Fixed` で求め、`victory_land_ratio` 以上の陣営があれば勝利。他の最上位陣営がすべて陸地を失った場合も勝利。
   - `max_days` に達したら支配率が最も高い陣営の勝ち（同率は `RealmId` の小さい方）。
   - 決着したら `WorldEvent::MatchEnded { winner: Option<RealmId>, reason }` を出し、`World::match_outcome()` に記録する。決着後は上書きしない（シミュレーションは止めない。止めるかどうかは gsg-app が決める）。
5. `STATE_HASH_VERSION` を上げ、`stockpile` と `match_outcome` を `state_hash` と `WorldSave` に入れる。
6. **一括進行の扱い**: `advance_ticks` は「移動中のユニットも戦闘も無ければまとめて進める」最適化をしている。収入・補充・勝敗判定を日数ぶんまとめて適用しても 1 日ずつと同じ結果になることを確かめ、同じにならない場合は日付境界で区切る。`step_n` と `step` の繰り返しが一致するテストを維持する。
7. コンソール（`recruit <realm> <province>`、問い合わせ `realms` で資源と支配率）、`gsg-cli run --dump-realms`。

### テスト
- 収入・上限・資源不足時の先着順の部分補充・`RecruitUnit` の成功と拒否（資源不足、敵の占領地、戦闘中）。
- 勝利（支配率、全滅、`max_days` と同率のタイブレーク）、決着後に上書きされないこと。
- 継続軌跡ヘルパで、資源の増減と編成の途中でセーブ → ロード → 継続しても一致。
- `assets/`（新ルール未指定）の `data_hash` と既存テストが変わらない。

---

## Step 4: 決定論 NPC AI

### 変更内容
1. `World` に `ai_realms: BTreeSet<RealmId>`（動的状態。`state_hash` と `WorldSave` に入れ、`STATE_HASH_VERSION` を上げる）と `SimCommand::SetRealmAi { realm, enabled }`。`realms.json` の任意フィールド `"ai": true` で初期指定。`gsg-cli run` に `--ai-all` と `--player <TAG>`（その陣営以外を AI にする）。
2. `crates/gsg-core/src/ai.rs` に純粋関数 `decide_daily(world: &World, realm: RealmId) -> Vec<SimCommand>`。
   - **実行タイミング**: 日次処理の最後（勝敗判定の後）、`match_outcome` が未決着のとき、`ai_realms` のうち最上位の Realm を `RealmId` 昇順に評価する。返したコマンドは通常の `apply_command` で検証して適用し、失敗したものは捨てる（失敗は AI のバグなのでテストで 0 件を確認する）。
   - **AI のコマンドとイベント**: AI が適用したコマンドで出た `WorldEvent` は **`World::step()` / `step_n()` の戻り値に含める**（GUI の通知や CLI の集計が AI の行動も拾えるように）。AI のコマンドは `ReplayLog` に記録しない（同じ状態から同じ判断が再現されるため）。`SetRealmAi` は外部コマンドなので記録される。
   - **一括進行**: AI 担当の Realm が 1 つでもあれば、日付境界で区切って進める（AI は毎日判断するため）。
3. 判断の中身（すべて `Fixed` と整数、同点は ID の小さい方）:
   - **編成**: 予備（`rules` で調整可能な値）を残しても `recruit_cost` を払えるなら、前線に近く安全な自陣営の支配地で `RecruitUnit`。
   - **宣戦**（`rules.ai_declare_war` が有効なときのみ）: 戦争中でなく、隣接する他の最上位陣営より総兵力が閾値以上大きければ `DeclareWar`。講和は M4a では AI もプレイヤーもしない（総力戦）。
   - **部隊運用**: 移動していない、または**目標が無効になった**自陣営のユニットに、(1) 敵ユニットが近い手薄な自陣営の国境の防衛、(2) 勝算のある隣接敵地・進行中の戦闘への攻撃と増援、(3) 前線への集結、をスコアで比べて最高の行き先へ `MoveUnit`。
   - **目標が無効になる条件**（このどれかに当たるユニットだけ再判断する。それ以外の移動中のユニットは経路を維持して振動を防ぐ）: 行き先が自陣営の支配になった（占領済み）／行き先に入れなくなった（講和・陣営の変化・`can_enter` が偽）／向かっていた戦闘が終わり、行き先がもう敵地でない／移動が取り消された・止められた（`UnitMoveBlocked` / `UnitMoveCancelled`）／退却した。
   - 経路探索の回数を抑える: 1 日に経路探索するのは再判断が必要なユニットだけにする。
4. 必要な読み取り API（前線の判定など）を `World` に足す場合は読み取り専用にする。

### テスト
- 決定論: 3 陣営すべて AI で 1 年または決着まで 2 回走らせ、各チェックポイントの `state_hash` が一致。リプレイ（`SetRealmAi` のみ記録）の再生で一致。
- 継続軌跡ヘルパで、AI 同士の戦争の途中でセーブ → ロード → 継続しても一致。
- AI が出したコマンドの失敗が 0 件。目標が無効になる各条件で再判断されること、そうでない移動中のユニットは再判断されないこと。
- 性能（報告のみ、テストにしない）: 日本地図と `local_maps/hoi4_mod` で全陣営 AI の 1 年分（8,760 tick）の実行時間と `UnitMoved` の総数（往復していないかの目安）。目標は HoI4 規模で数百 ms 以内。

---

## Step 5: プレイヤー操作の GUI 統合

### 変更内容
1. **対局の開始**: 起動時（または `--player <TAG>`）にプレイヤーが操作する最上位 Realm を選ぶ画面。選んだ陣営以外に `SetRealmAi { enabled: true }` を送る。開発者モードでは観戦（全陣営 AI）と操作国の切り替えもできる。
2. **操作の制限**（プレイヤーモード）: 右クリック移動は自陣営のユニットを選んでいるときだけ。他国のユニットは情報を見るだけ。
3. **HUD**: 上部バーに自国名・資源（ラベルは `scenario.labels.resource`）・日次収支・支配率と勝利条件までの進み具合。
4. **選択パネルのボタン**: 自陣営の支配地を選んだら「部隊編成（コスト X）」（条件を満たさないときは押せず、理由をツールチップに出す）。戦争中でない他の最上位陣営の土地を選んだら「宣戦布告」（確認あり）。講和のボタンは置かない（M4a は総力戦）。
5. **セーブ／ロード**: `F5` でクイックセーブ、`F9` でクイックロード、メニューからファイル選択（`saves/` 配下）。ロードに失敗したら理由を表示して現在の状態を保つ。
6. **終局画面**: `MatchEnded` で自動的に一時停止し、勝敗・経過日数・各陣営の最終状態を表示。「最初からやり直す」と「観戦を続ける」。
7. AI の行動による通知（宣戦・編成・戦闘開始など）は、M3c の通知の仕組みに乗せ、プレイヤーに関係するもの（自陣営への宣戦、自陣営の土地での戦闘）を優先する。

### 画面構成（Neon 案を正本とする）
正本モック: [`docs/mockups/m4a_step5/step5_ui_layout_16x9_minimal.png`](mockups/m4a_step5/step5_ui_layout_16x9_minimal.png)（色の HEX は同じフォルダの `.html` を参照）。寸法はモックの値を下の「GUI デザイン原則」の 4 px 格子へ丸めたものを使う（上部バー 34→**32 px**、ログ帯・マップモード 26→**24 px**、インスペクタ幅 **288 px**）。

画面に置くのは次の 4 要素だけ。右側の縦長サイドバー・2 段パネル・見出しの色帯・長い操作ヒント枠は置かない。
1. **上部の全幅バー 1 本**: 左から `[陣営色の小四角 + 国名]` `[物資 数値 +日収]` `[支配率 県数/総数 %]` `[交戦中: 相手国]`（交戦中のみ危険色の地に白文字）。右端に `[日時]` `[▶][1]〜[5]` `[一時停止]` `[メニュー]`。セーブ／ロード・やり直し・開発者モード切替は `[メニュー]` の中に入れる（`F5` / `F9` / `F12` はその近道）。
2. **左下のインスペクタ**（幅 288 px、ログ帯の直上、未選択時は非表示）: 1 つの枠の中で `プロヴィンス` / `選択ユニット` の 2 タブを切り替える（縦に 2 枚積まない）。戦闘中はその枠内に戦闘ボックス（危険色の見出し + 攻撃側／防御側の 2 列）。最下部の操作欄は**文脈に合う操作だけ**を出す（自国領なら「部隊編成（コスト X）」、他国領なら「宣戦布告」、交戦中なら「交戦中」表示）。条件を満たさないときは押せないボタンを並べず、理由を 1 行で出す。`選択ユニット` タブには「移動先を選ぶ」ボタンを置き、押した後のタップ／左クリックで移動先を指定できるようにする（右クリック移動の代替。タッチ対応）。
3. **左下の 1 行ログ**（高さ 24 px、画面左下端）: 最新の出来事を `[MM-DD HH:00] メッセージ` の 1 行で出す。クリックで直近の履歴（10 件程度）を開く。
4. **右下のマップモード切替**（高さ 24 px、画面右下端）: 連結セグメント `[国家][地方][県][初期化]`（初期化 = カメラのリセット）。
- **ユニットの地図記号**: 円ではなく、モックと同じ「枠付き長方形に対角線 2 本」（歩兵の兵科記号）を陣営色で描き、下に兵力バー。選択中は四隅の括弧で囲む。
- **開発者モード**: 上記に加えて、上部バーの下に開発用の 2 段目（リロード・隣接線・GPU 転送数・画像サイズ・状態ハッシュ・コンソール）を出す。プレイヤーモードの見た目は変えない。

### `theme.rs` のトークン（Neon 案の値）
| トークン | 値 | 用途 |
|---|---|---|
| `CORNER_RADIUS` / `SHADOW` | `0` / なし | すべて |
| `BORDER_STROKE` | 1 px `#0B0F14` | 外枠・セグメント境界 |
| `DIVIDER_STROKE` | 1 px `#CBD5E1` | 表の行区切り |
| `SURFACE_BG` | `#FFFFFF` | インスペクタ本文・非選択ボタン |
| `BAR_BG` | `#F4F5F7` | 上部バー・ログ帯 |
| `SUBTLE_BG` | `#E5E8EE` | 非選択タブ・メニュー／初期化ボタン |
| `HEADER_BG` / `HEADER_FG` | `#111827` / `#FFFFFF` | 見出し帯・選択中のタブ／速度／マップモード |
| `TEXT_PRIMARY` / `TEXT_SECONDARY` | `#0B0F14` / `#334155` | 本文・数値 ／ ラベル |
| `POSITIVE` / `ACCENT` | `#0F6B3A` / `#1D4ED8` | 日収などのプラス値 ／ 支配率など強調数値 |
| `PAUSE_BG` / `PAUSE_FG` | `#FEF3C7` / `#92400E` | 一時停止表示 |
| `DANGER_BG` / `DANGER_FG` / `DANGER_SOFT_BG` | `#B91C1C` / `#FFFFFF` / `#FEF2F2` | 交戦中表示・戦闘見出し ／ 戦闘ボックス本文 |

### GUI デザイン原則（Step 5 で `theme.rs` を見直し、以後の GUI すべてに適用）
「数学的に美しい」ことを方針とし、装飾ではなく規則で見た目を決める。
1. **角は直角**: 角丸は 0（ウィンドウ・ボタン・パネル・トースト・ツールチップすべて）。影・グラデーションは使わない。境界は 1 px の線で示し、線は画素の格子にそろえる（にじませない）。
2. **基本単位の格子**: 余白・寸法は基本単位 `U = 4 px` の倍数だけを使う。段階は等比（`U, 2U, 4U, 8U` = 4/8/16/32）。`SPACE_XS + 1.0` のような場当たりの値を残さない。
3. **文字サイズは等比数列**: 本文を基準に一定の比（1.2 前後）で段階を作り、行の高さは `U` の倍数にそろえる。
4. **色はトークン表だけ**: 上の `theme.rs` トークン表（高コントラストの白地＋黒文字＋濃色反転）以外の色を使わない。陣営色・地図の色は別。
5. **アイコンは幾何学図形**: 直線と 45° / 90° の角だけで描く（✕ は 2 本の対角線、▶ は直角三角形でなく正三角形、など）。線の太さは全アイコンで共通。
6. **整列**: パネル内の項目は左揃えの列（ラベル列・値列）にそろえ、数値は右揃え・等幅数字。
7. **入力はタッチでも成り立つように**（将来のスマホ／ブラウザ版の布石）: 右クリック・ホバー・ファンクションキーにしかない操作を作らない。右クリック移動・`F5` / `F9` / `F12` には、画面上のボタンなど同じことができる手段を必ず用意する。ホバーのツールチップに出す情報は、選択パネルでも見られるようにする。
8. **描画の省電力**: 一時停止中で入力もアニメーションもないときは再描画を要求しない（毎フレームの `request_repaint` を常時出さない）。

### 確認
- 日本地図（`--player EJP` など）で、国選択 → 編成・宣戦・移動・戦闘 → `F5` でセーブ → 再起動して `F9` でロード → 終局画面、の通しのキャプチャ（リポジトリ外）。
- プレイヤーモードでコンソールを使わずに上記がすべてできること。
- 主要画面（国選択・通常プレイ・選択パネル・終局画面、プレイヤー／開発者モード）のキャプチャ一式を、外部の UI 評価（Gemini）に渡せる形でまとめる。評価で出た指摘は Step 5 の追加修正として扱う。

---

## Step 6: プロトタイプシナリオとバランス調整

### 変更内容
1. `assets/prototype/` を作る。**マップ（ID 画像・`provinces.json`・`adjacencies.json`）は日本地図をそのままコピー**し、変えるのは勢力分け（3〜4 陣営の `realms.json` と `states.json` の所有国）、初期配置（`units.json`）、ルール（`scenario.json` の資源・編成・勝敗・AI・戦闘の値）だけにする。専用マップは、試遊で必要だと分かってから作る。
2. 1 局が 10〜15 分（実時間、標準速度）で決着する目安で値を調整する。地形（海峡・島）と収入の差で、「補充して守るか、新しい部隊を編成して別の正面を突くか」の判断が生まれるようにする。
3. 既存の `assets/` には手を加えない。

### 確認
- `gsg-cli validate --assets assets/prototype` が警告ゼロ。
- `gsg-cli run --assets assets/prototype --ai-all` をシード 10 個ほどで走らせ、すぐに決着する・永遠に決着しない、のどちらにも偏らないこと（決着日数の分布と勝者の内訳を報告）。
- 人間の試遊: ユーザーに 1 局遊んでもらい、感想と M4b で欲しい機能を集める（このプロジェクトでは Step 6 の最後にユーザーへ依頼する）。

---

## Definition of Done（M4a 全体）

1. `cargo test --workspace` 全件パス、clippy 警告ゼロ、CI グリーン。
2. 戦闘・移動・資源・AI を含む進行中の任意の tick でセーブしてロードした直後の `state_hash` が一致し、**ロード後に継続実行した `state_hash` も止めずに実行した場合と一致する**。
3. `gsg-cli` で AI 対 AI の 1 局が決着まで完走し、同じシードの 2 回実行とリプレイ再生で `end_state_hash` が一致する。
4. `gsg-app --assets assets/prototype` のプレイヤーモードで、内部 ID・RGB・GPU 転送数やコンソールを使わずに「国選択 → 編成・宣戦・移動・戦闘 → セーブ／ロード → 勝利または敗北の画面」まで 1 局を通して遊べる。
5. 既存の `assets/` の `data_hash` と、新ルールを指定しないときの M3c の挙動が変わっていない。
