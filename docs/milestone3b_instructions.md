# Milestone 3b 実装指示：海峡取り込み・ユニット・移動・占領

前提資料: [`docs/architecture.md`](architecture.md)、[`docs/milestone3a_instructions.md`](milestone3a_instructions.md)。
現行コード（M3a 完了時点 `1b9f6b8`）に照らした実装指示です。M3 は M3a（決定論基盤・CLI、完了）→ **M3b（本書）** → M3c（簡易戦闘）の順に進める。

M3b の目的: ユニットを置いて動かし、敵地を占領できるようにする。**戦闘は作らない**（敵ユニットがいるプロヴィンスには入れない、で止める）。すべての処理を M3a の決定論基盤（`Fixed`・`state_hash`・リプレイ）に乗せ、`gsg-cli` で再現性を検証できる状態にする。

## 0. 共通ルール

- M3a の共通ルールをすべて引き継ぐ（gsg-core は UI/GPU 非依存、外部クレート追加なし、tick 中の状態更新に浮動小数・`HashMap` 反復順・時刻・スレッドを使わない）。
- 各 Step の完了条件: `cargo test --workspace` 全件パス、`cargo clippy --workspace --all-targets -- -D warnings` 警告ゼロ、`cargo run -p gsg-app` で日本地図が従来どおり操作できる。
- **着手前の影響調査**: 変更が及ぶファイル・公開 API・JSON フィールドを一覧化して報告に含める。
- `local_maps/`（HoI4 Mod 由来データ）は git 管理外。コミット・テストへの組み込み禁止。Mod の固有名やタグをコードに埋め込まない。
- git commit はユーザーの指示があったときのみ行う。

## 実装順序

```text
Step 1 (並列可) 隣接データ拡張 + HoI4 海峡・通行不可の取り込み
Step 2 (並列可) ユニット・戦争状態・移動・占領 (gsg-core)
                    ↓
Step 3 (直列)   gsg-app: ユニット表示・操作、通行不可/湖の描画
```

Step 1 と Step 2 はどちらも `loader.rs` に触る。Step 1 は隣接の読み込み部分（`adjacency.rs` と `adjacencies.json` 関連）、Step 2 は `units.json` と `scenario.json` の `rules` 部分に限定し、関数単位で分ける。

---

## Step 1: 隣接データ拡張と HoI4 の海峡・通行不可の取り込み

### 1-1. `adjacencies.json` の拡張（gsg-core）
1. `EdgeKind` に **`Blocked`** を追加する。`Blocked` は「画素で隣接していても辺を作らない」指定で、グラフには辺として残さない（`neighbors()` に出ない）。
   - `Blocked` のエントリが画素上で隣接していないペアを指していたら、ロード警告にする（エラーにはしない）。
   - `cost_multiplier` は `Blocked` では無視する（指定されていたら警告）。
2. `AdjacencyEntry` に任意フィールド **`through: Option<u16>`**（海峡が横切る海プロヴィンス）を追加。存在する海・湖プロヴィンスでなければロードエラー。M3b では経路計算に使わない（将来の海上封鎖用に保持するだけ）。
3. 既存の日本地図 `adjacencies.json` の内容・`data_hash` は変えない（`through` 無し・`Blocked` 無しのデータで値が同じになるよう、ハッシュには「値があるときだけ」書き込む等で互換を保つ。変わる場合は理由を報告）。

### 1-2. HoI4 変換ツール（gsg-mapgen `hoi4`）
1. `--mod-dir` 配下の `map/adjacencies.csv` があれば読み込み、`adjacencies.json` を出力する。
   - 列: `From;To;Type;Through;start_x;start_y;stop_x;stop_y;adjacency_rule_name;Comment`。
   - `Type` の対応: `sea` → `strait`（`Through` を `through` に）、空文字 → `strait`（名前付き海峡。`Through` が `-1` なら `through` 無し）、`impassable` → `blocked`、`canal` → `canal`、その他 → 件数を数えてスキップ。
   - HoI4 のプロヴィンス ID は変換後の ID に付け替える（既存の ID 対応表を使う）。対応が無い行・自己参照・重複ペアはスキップして件数を報告。
   - ファイル先頭の BOM、末尾の空行、`-1` 区切り行（HoI4 の終端行）を許容する。
2. 州ファイルの **`impassable = yes`** を読み、その州のプロヴィンスを `ProvinceKind::Impassable` にする（`state_id` は保持、`controller` は `None`）。
   - ステートの所有国は残る（領有済みの通行不可地域）。
3. 変換結果の統計に `straits` / `blocked` / `canals` / `impassable_provinces` / `skipped_adjacencies` を足す。

### テスト
- 合成フィクスチャ: `Blocked` で画素隣接が消える、`through` の検証エラー、`Blocked` が非隣接ペアなら警告。
- 合成 HoI4 フィクスチャ（既存の `converts_synthetic_hoi4_mod_with_land_sea_and_lake` を拡張）: `adjacencies.csv` の 4 種の `Type`、ID 付け替え、`impassable = yes` 州。
- 日本地図の `data_hash` が変わらないこと。
- 手動確認（報告に含める。テストにはしない）: HoI4 を再変換し、`gsg-cli validate --assets local_maps/hoi4_mod --json` の `land_components` と `isolated_land` が M3a 時点（254 / 194）からどれだけ減ったか。

---

## Step 2: ユニット・戦争状態・移動・占領（gsg-core）

### 2-1. データ型
```rust
pub struct UnitId(pub u32);          // 0 は欠番。採番は単調増加、再利用しない

pub struct Unit {
    pub id: UnitId,
    pub owner: RealmId,
    pub location: ProvinceId,
    pub movement: Option<Movement>,
}

pub struct Movement {
    pub path: Vec<ProvinceId>,        // 残りの経路 (現在地は含まない、先頭が次の行き先)
    pub progress: Fixed,              // 次の辺に対する進捗 (辺コストと同じ単位)
}
```
- `World` に `units: Vec<Unit>`（**常に `UnitId` 昇順**）と `next_unit_id: u32`、戦争状態 `wars: BTreeSet<(RealmId, RealmId)>`（`(小さい ID, 大きい ID)` に正規化した最上位 Realm のペア）を持たせる。
- 読み取り API: `units()`、`unit(id)`、`units_at(province)`（ID 昇順）、`at_war(a, b) -> bool`（`top_realm` に射影して判定）。

### 2-2. 初期配置とルール定数
1. 任意ファイル **`assets/data/units.json`**: `[{ "owner": "EJP", "province": 12 }, ...]`（`owner` は realms.json と同じ tag 解決規則）。ロード順に `UnitId(1)` から採番。`data_hash` に含める。陸以外・未定義プロヴィンス・未定義 Realm はロードエラー。
2. `scenario.json` に任意の **`rules.unit_speed`**（`Fixed`。1 tick あたりに進む辺コスト量）。既定値は、日本地図の隣接辺コストの中央値をおよそ 24 tick（1 日）で渡れる値にし、選んだ値と根拠を報告する。`data_hash` に含める。
3. 日本地図の `units.json` に、各 Realm 2〜3 個程度の初期ユニットを置く（手動確認用）。

### 2-3. SimCommand（すべて `serde` 対応、リプレイ記録対象）
| コマンド | 内容・検証 |
| :--- | :--- |
| `SpawnUnit { owner, province }` | 陸プロヴィンスにのみ置ける。採番して追加 |
| `DisbandUnit { unit }` | 削除（ID は再利用しない） |
| `MoveUnit { unit, to }` | 経路を計算して `movement` を設定。経路が無ければエラー。`to == location` なら移動を解除 |
| `StopUnit { unit }` | `movement = None` |
| `DeclareWar { a, b }` | `top_realm` 同士で登録。同じ最上位陣営どうし・既に戦争中はエラー |
| `MakePeace { a, b }` | 戦争を解除し、**双方の間の占領を元に戻す**（`a` 側陣営が所有し `b` 側陣営が占領しているプロヴィンス、およびその逆の `controller` を所有国へ戻す） |

- 経路計算は M2 の `Pathfinder` を使う。`World` は `Pathfinder` を持たず、`MoveUnit` の適用時に一時的に作ってよい（経路探索の作業領域は状態に含めない）。
- 進入可能判定 `can_enter(unit, p)`: `p` が `Land`（`Impassable` は不可）で、かつ `p` の **controller の最上位陣営がユニット所有者と同じ**か、**戦争中**であること。中立国の領土には入れない。経路の始点（現在地）は判定に関係なく可とする（講和後に敵地に取り残されたユニットが帰れるように）。
- 既存の `SetParent` / `Annex` で Realm が最上位でなくなった・消滅した場合、その Realm を含む `wars` のペアを削除し `WarEnded` を出す。
- **戦争終了処理（講和・自動終了で共通）**: 戦争が終わったときは、`MakePeace` と同じく「当事者の陣営間の占領を元に戻す」を行う。
  - 陣営（最上位 Realm とその配下）は **宗主・所有を変更する前の状態**で判定する。つまり `SetParent` / `Annex` では、先に戦争終了処理をしてから宗主の付け替え・領土の移譲を行う。
  - `Annex` の場合は、占領を戻した後で既存の領土移譲（`controller == target` のプロヴィンスを `by` へ）が走るので、被併合国の領土に残っていた相手の占領も宙に浮かない。
  - 相手陣営の領内にいるユニットは、進行中の移動をキャンセルする（`UnitMoveBlocked` ではなく `UnitMoveCancelled { unit, reason: WarEnded }`）。追放（強制移動）は M3b では作らない。そのユニットは現在地を始点として、通常の `can_enter` に従い自陣営領（または別の戦争相手の領土）へ移動できる。中立国の領土は通れないので、帰れないこともある（仕様として許容）。

### 2-4. tick 処理（`World::step` 内、決定論順序）
1. 時計を進める（既存）。
2. ユニットを **`UnitId` 昇順**に 1 つずつ処理する:
   - `movement` が無ければ何もしない。
   - `progress += rules.unit_speed`。次の辺コスト（`AdjacencyGraph` の現在地→次の行き先の辺）に達していなければ終わり。
   - 達したら、行き先に入れるかを**その時点で**再判定する。入れない（`can_enter` が偽、または**敵対ユニットがいる**）なら移動を中止して `UnitMoveBlocked { unit, at, next, reason }` を出す。
   - 入れるなら移動し、`progress -= 辺コスト`（余りは持ち越す）、`UnitMoved { unit, from, to }`。経路が尽きたら `movement = None` と `UnitArrived`。
   - **1 tick に進めるのは最大 1 プロヴィンス**（余りが次の辺コストを超えていても次の tick に回す）。
3. 占領判定（移動直後に、移動したユニットについて行う）:
   - 入ったプロヴィンスの `controller` がユニット所有者と戦争中の陣営なら、
     - プロヴィンスの所有国がユニット所有者と**同じ最上位陣営**なら `controller = 所有国`（解放）、
     - そうでなければ `controller = ユニット所有者`（占領）。
   - 変化したら既存の `ProvinceControllerChanged` を出し、LUT の dirty を立てる。
- 処理順に起因する性質（同 tick に ID の小さいユニットが先に動く）は仕様としてドキュメントに書く。

### 2-5. state_hash とリプレイ
- `STATE_HASH_VERSION` を **2** に上げ、`units`（ID 昇順に id・owner・location・movement の有無・path・progress の raw 値）、`next_unit_id`、`wars`（昇順）を追記する。
- `Fixed` は `raw()` の `i64` として書く。

### 2-6. コンソールと CLI
- コンソール（gsg-core パーサー）: `spawn <realm> <province>`、`move <unit> <province>`、`stop <unit>`、`disband <unit>`、`war <realm> <realm>`、`peace <realm> <realm>`、問い合わせ `units [realm]`。Tab 補完も追加。
- `gsg-cli run` に `--dump-units` を追加: `--json` 出力の `end` に `units: [{ id, owner, location, moving_to }]` を足す。

### テスト
- 単体: 各コマンドの検証エラー、`can_enter` の各条件、1 tick 1 プロヴィンス、進捗の持ち越し、敵ユニットによる `UnitMoveBlocked`、占領と解放、講和での占領解除、`SetParent`（傀儡化）と `Annex` による戦争の自動終了で占領が戻ること・斜線が残らないこと、戦争終了時に相手領内のユニットの移動がキャンセルされ、その後自陣営領へは移動できること。
- 決定論: 複数ユニットが同 tick に動くシナリオを 2 回実行して `state_hash` 列が一致、リプレイ再生で一致。
- CLI 結合テスト: `--cmd "@0 war EJP WJP" --cmd "@0 move 1 <敵地>"` で、所定の tick 後にそのプロヴィンスの占領が変わり、`--replay-out` → `replay` が成功する。
- HoI4 マップ（ローカル）で 100 ユニットを長距離移動させた 1 年分の実行時間を報告（テストにはしない）。

---

## Step 3: gsg-app — ユニット表示・操作と通行不可/湖の描画

### 3-1. ユニット表示
1. ユニットを所在プロヴィンスの重心に、所有国色の小さなマーカー（円＋同じプロヴィンスに複数いれば個数）として egui のペインタで地図の上に描く。ズームに応じて大きさを調整し、`wrap_x` の地図では折り返し位置にも描く。
2. 移動中のユニットは、残り経路を折れ線で描く（M2 の経路表示と同じ見た目の系統で、色を分ける）。
3. 遠くまでズームアウトしたときに 1 万プロヴィンス規模でも描画が重くならないよう、画面外のマーカーは描かない。

### 3-2. 操作
1. マーカーを左クリックでユニット選択（同じプロヴィンスに複数いれば順に切り替え）。選択中は選択パネルにユニット情報（ID・所有国・現在地・行き先・到着見込み tick）を出す。
2. ユニット選択中にプロヴィンスを右クリックすると `SimCommand::MoveUnit` を送る。経路が無ければ HUD にエラーを出す。
3. `Esc` で選択解除。既存のプロヴィンス選択との関係（ユニット選択中はプロヴィンス選択を変えない、など）を決めて報告する。

### 3-3. 通行不可・湖の描画（`map.wgsl`）
1. `PROV_FLAG_IMPASSABLE` のプロヴィンスを暗くし、斜線を重ねる（占領斜線と見分けがつく向き・色にする）。
2. `PROV_FLAG_LAKE` のプロヴィンスを海より明るい水色で塗る（海岸線の処理は海と同じ）。
3. naga 検証と `flags_lut` の内容テストを更新する。

### 確認
- 日本地図: 初期ユニットが見え、`war` → 右クリック移動 → 占領斜線が付き、`peace` で戻ること。
- HoI4 マップ: 通行不可地域と湖が見分けられること、ユニットを置いて移動できること。キャプチャを報告に含める。

---

## Definition of Done（M3b 全体）

1. `cargo test --workspace` 全件パス、`cargo clippy --workspace --all-targets -- -D warnings` 警告ゼロ。
2. HoI4 の再変換で海峡・通行不可が取り込まれ、`validate` の孤立陸地が M3a 時点より減っている。
3. `gsg-cli run` で戦争・移動・占領を含むシナリオを 2 回実行して出力が完全一致し、リプレイ再生でも一致する。
4. GUI で日本地図のユニットを選択・移動・占領でき、`peace` で占領が戻る。
5. 通行不可地域と湖が地図上で区別できる。
