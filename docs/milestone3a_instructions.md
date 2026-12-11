# Milestone 3a 実装指示：決定論基盤と最小ヘッドレス CLI

前提資料: [`docs/architecture.md`](architecture.md)（「Determinism 基盤」「1 Tick 決定論パイプライン」「固定小数点の適用範囲」）、[`docs/milestone2_5_instructions.md`](milestone2_5_instructions.md)。
現行コード（M2.5 完了時点 `f7f9226` ＋ M2.5 後始末）に照らした実装指示です。

M3 は次の 3 段に分割する。本書は **M3a** のみを扱う。

| 段 | スコープ |
| :--- | :--- |
| **M3a（本書）** | 固定小数点型・決定論 PRNG・動的状態ハッシュ（`state_hash`）・リプレイログ・最小 `gsg-cli`（`run` / `replay` / `validate`） |
| M3b | ユニット・移動（M2 の A* を使用）・占領・通行不可プロヴィンスの表示 |
| M3c | 簡易戦闘（M3a の PRNG と固定小数点を使用） |

M3a の目的は、M3b 以降のゲームロジックを **最初からヘッドレスの決定論テスト付きで** 書ける状態にすること。M3a 自体はゲームプレイを増やさない。

## 0. 共通ルール

- `gsg-core` は `eframe` / `wgpu` / `egui` に依存しない。**乱数・ハッシュ・固定小数点に外部クレートを追加しない**（自前実装。プラットフォーム・クレート更新で結果が変わらないようにする）。
- シミュレーション状態の更新に `f32` / `f64`、`HashMap` / `HashSet` の反復順、システム時刻、スレッドを使わない。ロード時の幾何計算（重心など）は既存どおり浮動小数で構わない。
- 各 Step の完了条件: `cargo test --workspace` 全件パス、`cargo clippy --workspace --all-targets -- -D warnings` 警告ゼロ、`cargo run -p gsg-app` で日本地図が従来どおり操作できる。
- **着手前の影響調査**: 変更が及ぶファイル・公開 API・JSON フィールドを一覧化して報告に含める。
- git commit はユーザーの指示があったときのみ行う。

## 実装順序

```text
Step 1 (並列可) Fixed 固定小数点      Step 2 (並列可) PRNG + state_hash + リプレイログ
                    ↓                              ↓
                       Step 3 (直列) gsg-cli run / replay
                                     ↓
                       Step 4 (直列) gsg-cli validate
```

Step 1 は新規ファイルのみで他と衝突しない。Step 2 は `world.rs` / `scenario.rs` / `data_hash.rs` / `command.rs` に触る。Step 3・4 は新規 crate が中心。

---

## Step 1: 固定小数点型 `Fixed`

### 変更内容
1. `crates/gsg-core/src/fixed.rs` に `pub struct Fixed(i64)` を追加。**1/1000 単位**（`Fixed::SCALE = 1000`、`Fixed::ONE = Fixed(1000)`）。`Copy` / `Eq` / `Ord` / `Hash` / `Debug` / `Default`。
2. 演算規則（**デバッグ・リリースで同一の結果**になること）:
   - `+` / `-` / 単項 `-`: 飽和演算（`saturating_*`）。
   - 乗算 `a * b`: `i128` で `a.0 * b.0 / 1000`。**0 方向への切り捨て**（Rust の整数除算と同じ）。結果を `i64` 範囲に飽和。
   - 除算 `a / b`: `i128` で `a.0 * 1000 / b.0`、0 方向切り捨て、飽和。`b == 0` は panic。安全版 `checked_div` は `None` を返す。
   - 整数との演算 `mul_int(i64)` / `div_int(i64)`、`from_int(i64)`、`from_milli(i64)`、`raw() -> i64`、`floor_int()` / `ceil_int()`（負数でも数学的な floor / ceil）、`min` / `max` / `clamp`、`abs`（**飽和**: `Fixed(i64::MIN).abs()` は `Fixed(i64::MAX)`。panic もラップもしない）。
   - 比率ヘルパー `Fixed::ratio(num: i64, den: i64)`（`num * 1000 / den`、0 方向切り捨て）。
3. **ロード時専用の変換** `Fixed::from_f64_load(x: f64) -> Result<Fixed, FixedError>`: `x * 1000` を **0.5 は 0 から遠い方へ丸め**（`f64::round`）、非有限値・`i64` 範囲外はエラー。小数第 4 位以下を持つ値はエラー。判定は **`f64` の `Display`（最短往復表記。指数表記にならない）の小数点以下の桁数が 3 を超えるか** で行う（`0.29` は `"0.29"` なので可、`0.2905` は不可）。`(x*1000 - round).abs() > ε` 型の閾値判定は、値が大きいと誤判定するので使わない。tick 中の処理からは呼ばない。
4. `Display`: 末尾の 0 を落とした 10 進表記（`1.5`、`-0.25`、`3`）。`FromStr`: `"1.5"` / `"-0.001"` / `"3"` を受け付け、小数 4 桁以上はエラー。
5. `serde`: `Deserialize` は JSON の整数・小数（`from_f64_load` 経由）と文字列（`FromStr` 経由）の両方を受ける。`Serialize` は文字列（`Display`）で出す。M3a ではまだ `World` の状態には使わない。

### テスト
- 四則演算の境界: 負数の切り捨て方向（`-1.5 * 0.001`、`-7 / 2` 相当）、飽和（`i64::MAX` 付近、`Fixed(i64::MIN).abs()`）、ゼロ除算、`floor_int` / `ceil_int` の負数。
- `from_f64_load(0.29)` / `(0.001)` / `(-123456.789)` が成功し、`(0.0005)` / `(0.2905)` がエラー。
- `from_f64_load` / `FromStr` / `Display` の往復と、小数 4 桁・NaN・無限大のエラー。
- 1 万回の乗除算の連鎖結果を固定値と比較するゴールデンテスト（将来の実装変更で結果が変わったら検知できるように）。

---

## Step 2: 決定論 PRNG・動的状態ハッシュ・リプレイログ

### 2-1. PRNG
1. `crates/gsg-core/src/rng.rs` に **xoshiro256\*\***（シード展開は **SplitMix64**）を自前実装した `pub struct SimRng`。
   - `SimRng::from_seed(u64)`、`next_u64()`、`below(n: u64) -> u64`（`n > 0`。偏りのない棄却法。`%` の単純剰余は使わない）、`range_inclusive(lo: i64, hi: i64) -> i64`、`chance_permille(p: u32) -> bool`（`p >= 1000` は常に真）、`fixed_unit() -> Fixed`（`[0, 1)` を 1/1000 刻み）。
   - 内部状態 `[u64; 4]` を `state()` で読めるようにする（ハッシュとリプレイ検証用）。
   - 公式参照実装の既知ベクタでテストする（SplitMix64 シード 0 からの最初の数値など、出典をテストのコメントに書く）。
2. `World` に `rng: SimRng` を持たせる。読み取りは `World::rng()`、書き込みは `pub(crate) fn rng_mut()`（シミュレーション処理からのみ使う。M3a では使用箇所はテストだけでよい）。
3. シード:
   - `scenario.json` に任意の `"seed": u64`（既定 `0`）。
   - **`seed` は `data_hash` に含めない**（実行パラメータ扱い。リプレイログ側に記録する）。既存の `data_hash` 値は `seed` 追加の前後で変えないこと。
   - `World::reseed(seed)` で上書きできる（CLI の `--seed`）。
   - `ReloadData` 時は tick と同様に **rng 状態を引き継ぐ**。

### 2-2. 動的状態ハッシュ `state_hash`
1. `World::state_hash() -> u64` を追加。`data_hash`（静的データ）とは別物で、**毎 tick 変わりうる動的状態だけ**を対象にする:
   - 先頭に `STATE_HASH_VERSION: u32`（初期値 `1`。対象を増やしたら上げる）
   - `clock.tick`
   - `rng.state()`
   - `states` の `owner`（`Vec` の順）
   - `provinces` の `controller`（`Vec` の順。`None` も区別して書く）
   - `realms` の `parent`（`Vec` の順）
   - M3b 以降: ユニット（このリストに追記し、バージョンを上げる）
2. 実装は `data_hash.rs` の FNV-1a 64bit を再利用する。対象外: 暦定義・名前・色・LUT・dirty フラグ・経路探索キャッシュ・重心などの静的データや派生キャッシュ。
3. 毎 tick 自動では計算しない（呼ばれたときだけ計算）。HoI4 マップ（約 1.3 万プロヴィンス）で 1 ms 未満を目安とし、所要時間を報告に含める。
4. コンソールに問い合わせ `hash` を追加（`Query::Hash`）。`data_hash` と `state_hash` を 16 進（`0x` + 16 桁）で表示する。

### 2-3. リプレイログ
1. `SimCommand` / 関連 ID 型に `Serialize` / `Deserialize` を付ける。
2. `crates/gsg-core/src/replay.rs`:
   ```rust
   pub struct ReplayLog {
       pub format_version: u32,      // 1
       pub data_hash: u64,           // JSON では "0x..." の 16 進文字列
       pub seed: u64,
       pub start_tick: u64,
       pub commands: Vec<ReplayEntry>,   // tick 昇順。同 tick 内は適用順
       pub end_tick: u64,
       pub end_state_hash: u64,      // JSON では "0x..." の 16 進文字列
   }
   pub struct ReplayEntry { pub tick: u64, pub cmd: SimCommand }
   ```
   - `u64` は JSON で精度が落ちないよう、ハッシュは 16 進文字列で書く。
   - **記録するのは成功したコマンドだけ**（`apply_command` が `Err` を返したものは記録しない）。
3. 適用タイミングの定義: エントリ `tick = T` は **`clock.tick == T` の時点、その tick の `step()` より前**に適用する。`T == end_tick` のエントリは、`end_tick` 到達後に `step()` を呼ばずに適用し、その後で `end_state_hash` を取る（`--ticks 0 --cmd "setowner ..."` が意味を持つ）。
4. `ReplayLog::run(world: &mut World, log) -> Result<ReplayOutcome, ReplayError>` を gsg-core に置く（CLI とテストで共用）。手順: `data_hash` 一致を検査 → `reseed(seed)` → `start_tick` 一致を検査 → コマンドを挟みながら `end_tick` まで `step` → `end_state_hash` と比較。
   - 実行前にログ自体を検査し、`tick < start_tick`・`tick > end_tick`・tick が昇順でない（同 tick の連続は可）エントリがあれば `MalformedLog { index, reason }` で止める。破損したリプレイを黙って読み飛ばさない。
   - エラー種別: `MalformedLog { index, reason }` / `DataHashMismatch` / `StartTickMismatch` / `CommandRejected { tick, index }` / `StateHashMismatch { expected, actual }`。
5. GUI（gsg-app）からのリプレイ記録は M3a では行わない。

### テスト
- 同じシード・同じコマンド列で 2 回走らせると、途中の各チェックポイントの `state_hash` が完全一致。
- シードだけ変えると `rng.state()` が変わり `state_hash` が変わる。コマンドを 1 つ変えると変わる。
- マップモードの切り替え・LUT 再生成・`path` 実行で `state_hash` が変わらない。
- 記録 → JSON 保存 → 読み込み → `ReplayLog::run` で `end_state_hash` が一致。データを 1 か所変えると `DataHashMismatch`。
- `tick` の逆順・範囲外を含むログが `MalformedLog` になること。`tick == end_tick` のエントリが適用されること。
- `seed` を足しても既存アセットの `data_hash` が変わらない。

---

## Step 3: 最小ヘッドレス CLI `gsg-cli`

### 変更内容
1. 新規 crate `crates/gsg-cli`（ワークスペースに追加。依存は `gsg-core`・`serde`・`serde_json` のみ。引数解析は手書き、`clap` は使わない）。
2. サブコマンド `run`:
   ```text
   gsg-cli run [--assets <dir>] [--seed <u64>] --ticks <N>
               [--cmd "@<tick> <コンソール行>"]...   (複数指定可、tick 省略時は開始 tick)
               [--checksum-every <K>] [--replay-out <file>] [--strict] [--json]
   ```
   - `--assets` 既定は `assets`（gsg-app と同じ解決規則）。
   - `--cmd` のコンソール行は gsg-core の `parse_console_line` で解釈する。`Sim` だけを受け付け、`Query` は M3a では拒否（エラーメッセージで理由を示す）。
   - `--checksum-every K`: K tick ごと（と最終 tick）の `state_hash` を出力する。
   - `--cmd` は順不同で指定してよい。**`(tick, 指定順)` で安定ソート**してから実行する（エラーにしない）。開始 tick より前・`開始 tick + N` より後の tick はエラー（終了コード 1）。
   - 失敗したコマンドは `rejected` に入れて続行する。`--strict` 指定時は即終了。
   - `--replay-out` で Step 2 の `ReplayLog` を JSON 保存する。
3. サブコマンド `replay`:
   ```text
   gsg-cli replay [--assets <dir>] --replay <file> [--json]
   ```
   `ReplayLog::run` を実行し、一致すれば成功、不一致ならエラー内容を出す。
4. `--json` 時の出力（`run` の例。ハッシュはすべて `"0x"` + 16 桁の 16 進文字列）:
   ```json
   {
     "data_hash": "0x...", "seed": 0,
     "start": { "tick": 0, "date": "1936年1月1日 00:00" },
     "end":   { "tick": 8760, "date": "1937年1月1日 00:00", "state_hash": "0x..." },
     "checksums": [ { "tick": 24, "state_hash": "0x..." } ],
     "applied":  [ { "tick": 0, "line": "setowner 1 2", "message": "..." } ],
     "rejected": [ { "tick": 5, "line": "setowner 999 2", "error": "..." } ],
     "events": { "DayChanged": 365, "MonthChanged": 12 }
   }
   ```
   `--json` なしは同じ内容を人間向けの短い表示で出す。
5. 終了コード: `0` 成功 / `1` 引数・ロードエラー / `2` コマンド拒否（`--strict` 時） / `3` リプレイ不一致。

### テスト
- 引数パーサーの単体テスト（`@tick` 省略、不正な tick、範囲外の tick、未知オプション、順不同の `--cmd` が `(tick, 指定順)` に並ぶこと）。
- `--ticks 0 --cmd "setowner ..."` で変更が `end.state_hash` に反映されること。
- `tests/` に結合テスト: `assets/` を使い `run --ticks 48 --checksum-every 24 --json` を 2 回実行して出力が一致。`--replay-out` の結果を `replay` に渡して終了コード 0。
- HoI4 マップ（`local_maps/hoi4_mod`、存在すれば）で 1 年分（8,760 tick）を走らせた所要時間を報告に含める（自動テストにはしない。`local_maps` は git 管理外）。

---

## Step 4: `gsg-cli validate`（マップ自動バリデータ）

### 変更内容
```text
gsg-cli validate [--assets <dir>] [--json]
```
1. `load_from_dir_with_warnings` の結果（エラー・警告）をそのまま出す。ロードエラーなら終了コード 1。陸プロヴィンスの `state_id` 欠落などは既存のロードエラー（`LoadError::MissingProvinceState` 等）で検出されるので、ここで重複チェックしない。
2. 追加チェック（警告として出す。エラーにはしない）:
   - 陸プロヴィンスで隣接が 0（孤立）。
   - 陸地の連結成分が 2 つ以上ある場合、その数と各成分の代表プロヴィンス（島が海峡定義なしで孤立していないかの確認用）。
   - 所有ステートを 1 つも持たない Realm。
   - ID 画像にあるが定義に無い色、定義にあるが画像に出てこないプロヴィンス（既存の警告で出ていれば重複させない）。
3. `--json` 出力: `{ "ok": bool, "errors": [...], "warnings": [ { "kind": "...", "province": 12, "message": "..." } ], "stats": { "provinces": ..., "land": ..., "sea": ..., "lake": ..., "impassable": ..., "states": ..., "realms": ..., "land_components": ... } }`。

### テスト
- 合成フィクスチャで各警告が 1 件ずつ出ること。
- `assets/`（日本地図）で警告ゼロ（または既知の警告のみ）であることを固定する。

---

## Definition of Done（M3a 全体）

1. `cargo test --workspace` 全件パス、`cargo clippy --workspace --all-targets -- -D warnings` 警告ゼロ。
2. `gsg-cli run --ticks 8760 --checksum-every 720 --json` を 2 回実行して出力が完全一致する。
3. `--replay-out` で保存したリプレイを `gsg-cli replay` で再生すると `end_state_hash` が一致し、アセットを 1 か所変えると不一致として検出される。
4. `Fixed` と `SimRng` に既知値・ゴールデン値のテストがある。
5. `gsg-cli validate` が日本地図と HoI4 マップ（ローカル）で実行でき、結果が JSON で得られる。
6. gsg-app の操作・表示が M2.5 から変わらない（追加はコンソールの `hash` のみ）。
