# Milestone 3c 実装指示：簡易戦闘と M3b の積み残し整理

前提資料: [`docs/architecture.md`](architecture.md)、[`docs/milestone3a_instructions.md`](milestone3a_instructions.md)、[`docs/milestone3b_instructions.md`](milestone3b_instructions.md)。
現行コード（`9be896a`）に照らした実装指示です。M3 の最終段。

M3c の目的:
- 敵ユニットのいるプロヴィンスへ進もうとしたときに**戦闘**が起き、勝てば進める（M3b では `UnitMoveBlocked { HostileUnit }` で止まっていた）。
- M3b の積み残し 2 点（経路探索の浮動小数、陣営が変わったときの占領）を片付け、「シミュレーション中に浮動小数を使わない」「占領は戦争中の陣営間にだけ存在する」を不変条件として固める。

M3c 完了後は、エンジン上で小さな実験用プロトタイプ（数カ国・1 地域）を作り始める（architecture.md「将来の方針」）。そのため、戦闘の数値はすべて `scenario.json` の `rules` から調整できるようにする。

## 0. 共通ルール

- M3a・M3b の共通ルールをすべて引き継ぐ（gsg-core は UI/GPU 非依存、外部クレート追加なし、tick 中の状態更新に浮動小数・`HashMap` 反復順・時刻・スレッドを使わない）。
- 各 Step の完了条件: `cargo test --workspace` 全件パス、`cargo clippy --workspace --all-targets -- -D warnings` 警告ゼロ、`cargo run -p gsg-app` で日本地図が従来どおり操作できる。
- **着手前の影響調査**: 変更が及ぶファイル・公開 API・JSON フィールドを一覧化して報告に含める。
- `local_maps/` は git 管理外。コミット・テストへの組み込み禁止。
- git commit はユーザーの指示があったときのみ行う。

## 実装順序

```text
Step 1 (直列・小) 整数ヒューリスティック + 占領の正規化
        ↓
Step 2 (直列)     戦闘 (gsg-core)
        ↓
Step 3 (直列)     gsg-app: 戦闘表示
```

Step 1 は `adjacency.rs` / `pathfind.rs` / `command.rs` / `units.rs` の一部に触れ、Step 2 と同じファイルが多いので直列にする。

---

## Step 1: 整数ヒューリスティックと占領の正規化

### 1-1. 経路探索から浮動小数を外す
現状、A* のヒューリスティックは `MoveUnit` 適用時に f64 の重心距離から計算している（`AdjacencyGraph::heuristic`）。IEEE 754 の四則演算と `sqrt` だけなので実害は無いが、「シミュレーション中に浮動小数を使わない」を例外なく守るため整数化する。

1. ロード時（`AdjacencyGraph::build`）に、各プロヴィンスの重心を **整数座標**（`DIST_SCALE` と同じ尺度の `i64`）へ変換して保持する。変換は 1 回だけ、ロード時の浮動小数は許容範囲内。
2. `heuristic(from, goal)` は整数座標の差から **整数平方根**（`u128` の `isqrt`、自前実装でも `u128::isqrt` でも可。Rust の MSRV を確認）で距離を出し、`min_cost_multiplier` を掛ける部分も整数（例: 1/1000 単位の整数倍率）で行う。`wrap_x` / `wrap_y` の最短差分も整数で。
3. **許容性（過大評価しないこと）を保つ**: 辺コストは従来どおりロード時に f64 で計算した `u32` のまま。整数化した重心の丸め誤差で過大評価しないよう、ヒューリスティックから丸め誤差の上限ぶん（数単位）を差し引いて 0 で下止めする。差し引く量の根拠をコメントに書く。
4. 経路の結果（`path 1 47` など既存テストの経路・コスト）が変わらないことを確認する。変わる場合は、同コストの経路の選び方が変わっただけ（コストは同じ）であることを確かめて報告する。

### 1-2. 占領の正規化（「占領は戦争中の陣営間にだけ存在する」）
M3b では、傀儡の独立化（`SetParent(realm, None)`）や併合時の傀儡の切り離しで、戦争をしていない陣営どうしの占領が残ることがあった。

1. `World` に内部関数 `normalize_occupation(&mut self, events)` を追加する: 陸プロヴィンスで `controller != owner` かつ「controller の陣営と owner の陣営が戦争中でない」ものは `controller = owner` に戻し、`ProvinceControllerChanged` を出す。
2. 呼ぶ場所: `SetParent`、`Annex`、`MakePeace`（既存の戦争終了処理の後）。**`SetController` / `SetOwner`（デバッグ・シナリオ用コマンド）では呼ばない**（手動で作った占領は残す。既存テスト `set_owner_links_controller_but_keeps_third_party_occupation` を壊さない）。
3. 正規化で中立になった土地にいるユニットは、戦争終了時と同じく移動をキャンセルする（`UnitMoveCancelled { reason: WarEnded }` を流用するか、新しい理由 `SideChanged` を足すかは判断して報告）。

### テスト
- ヒューリスティック: 全プロヴィンスの組（日本地図）で `heuristic(a, b) <= 実際の最短コスト`（許容性）。`wrap_x` の合成地図でも同様。既存の経路テストがすべて通る。
- 正規化: 傀儡が宗主の戦争相手の土地を占領中に独立 → 占領が戻る。併合で切り離された傀儡の占領も戻る。`SetController` で作った占領は `SetParent` 以外の操作では残る。

---

## Step 2: 戦闘（gsg-core）

### 2-1. データ
1. `Unit` に `strength: Fixed`（兵力。初期値 `rules.unit_max_strength`、既定 `100`）を追加。`units.json` で任意に `"strength"` を指定可（上限超過はロードエラー）。
2. 新しい型:
   ```rust
   pub struct BattleId(pub u32);      // 0 は欠番、単調増加、再利用しない
   pub struct Battle {
       pub id: BattleId,
       pub province: ProvinceId,      // 戦場 (防御側のいるプロヴィンス)
       pub attackers: Vec<UnitId>,    // ID 昇順
       pub defenders: Vec<UnitId>,    // ID 昇順
       pub start_tick: u64,
   }
   ```
   `World` に `battles: Vec<Battle>`（`BattleId` 昇順）と `next_battle_id` を持たせる。1 プロヴィンスにつき戦闘は最大 1 つ。
3. `scenario.json` の `rules` に追加（すべて任意、`Fixed`、既定値は下記。`data_hash` には指定があるときだけ書く）:
   | キー | 既定 | 意味 |
   | :--- | :--- | :--- |
   | `unit_max_strength` | `100` | 兵力の上限・初期値 |
   | `combat_damage_rate` | `0.01` | 1 tick に与える損害 = 自軍総兵力 × この値 |
   | `defender_bonus` | `1.25` | 防御側の与える損害の倍率 |
   | `combat_spread_permille` | `200` | 損害のばらつき（±20%、整数） |
   | `retreat_threshold` | `0.3` | 兵力がこの割合（対上限）を下回ったユニットは退却する |
   | `recovery_per_day` | `5` | 戦闘していない自陣営領内のユニットが 1 日に回復する兵力 |

   既定値は「同兵力 1 対 1 で防御側が 2〜3 日で勝つ」程度の目安。実際にかかる日数を CLI で測って報告する。

### 2-2. 戦闘の開始と参加
- **開始**: ユニットの移動で次の行き先に**敵対ユニットがいる**とき、`UnitMoveBlocked { HostileUnit }` で止める代わりに、そのプロヴィンスで戦闘を始める（既にあればそこへ攻撃側として参加）。攻撃側ユニットは自分のプロヴィンスに留まったまま、`movement` も保持する（戦闘に勝てばそのまま進む）。`BattleStarted { battle, province }` / `UnitJoinedBattle { battle, unit, side }`。
- **防御側**: 戦場プロヴィンスにいる、攻撃側と戦争中の陣営のユニット全員。戦闘中に戦場へ入ってきた防御側陣営のユニットも防御側に加わる。
- 攻撃側として参加できるのは、戦場の隣にいて、戦場へ向かう移動中のユニットだけ。
- **三つ巴の禁止**: 既存の戦闘に攻撃側として合流できるのは、現在の `attackers` の陣営と戦争中でないユニットだけ。`attackers` と戦争中の第三陣営のユニットは合流させず、M3b と同じ `UnitMoveBlocked { HostileUnit }` で止める。
- **攻撃側の進捗を凍結する**: 攻撃側として戦闘に参加しているユニットは、(3) の移動処理で `progress` を加算しない（移動ステップ自体を飛ばす）。参加した時点で `progress` を次の辺のコストに切り詰める（`min(progress, 辺コスト)`）。これで勝った tick に余りゼロで戦場へ入り、以降の移動が数プロヴィンス分まとめて進むことがない。
- **複数の戦闘への同時参加**: 1 つのユニットが「ある戦闘の攻撃側」と「自分のいるプロヴィンスでの戦闘の防御側」を兼ねることはあり得る（許容する）。損害は両方の戦闘から受ける。
- 防御側ユニットは戦場に留まっている限り移動命令を受けられるが、命令を受けて戦場を離れたら戦闘から抜ける（離脱先へ通常の移動）。攻撃側ユニットが `StopUnit` や別の行き先への `MoveUnit` を受けたら戦闘から抜ける。

### 2-3. 戦闘の解決（毎 tick、決定論順序）
tick 処理の順序を次に固定する: **(1) 時計 → (2) 戦闘の解決 → (3) ユニットの移動 → (4) 兵力の回復（日付が変わった tick のみ）**。

戦闘は `BattleId` 昇順に処理する。各戦闘で:
1. 両陣営の総兵力 `S_att` / `S_def` を求める。
2. 乱数は**攻撃側の分 → 防御側の分の順に 1 回ずつ**引く（`SimRng::range_inclusive(-spread, +spread)`、1/1000 単位）。乱数を引く回数は状況によらず一定にする。
3. 防御側が受ける損害 `D_def = S_att × combat_damage_rate × (1 + r_att/1000)`、攻撃側が受ける損害 `D_att = S_def × combat_damage_rate × defender_bonus × (1 + r_def/1000)`。すべて `Fixed` 演算。
4. 各陣営の損害を、そのユニットの兵力に比例して配分する（`Fixed::ratio`、0 方向切り捨て）。切り捨てで余った端数 `rem`（`raw` 単位。必ずユニット数未満）は、**ID 昇順に 1 raw（0.001）ずつ** `rem` 個のユニットへ配る。
5. 兵力が 0 以下になったユニットは壊滅（`UnitDestroyed { unit, battle }`、ユニットを削除）。
6. 兵力が `retreat_threshold × unit_max_strength` を下回ったユニットは退却:
   - 攻撃側: 戦闘から抜け、`movement` をキャンセル（自分のプロヴィンスに留まる）。
   - 防御側: 戦場の隣接プロヴィンスのうち、自陣営が支配していて敵対ユニットのいない陸プロヴィンスへ**即座に**移る（候補が複数なら `ProvinceId` 昇順の最初）。候補が無ければ壊滅。`UnitRetreated { unit, from, to }`。退却したユニットは `movement = None` にする。
   - **壊滅・退却したユニットは、参加しているすべての戦闘から外す**（別の戦闘の攻撃側を兼ねていた場合も含む）。片側が空になった戦闘は、その場で終了処理する（その戦闘の解決がまだならこの tick は解決しない）。
7. どちらかの陣営のユニットがいなくなったら戦闘終了（`BattleEnded { battle, winner: Side }`）。防御側がいなくなった場合、攻撃側ユニットはそのまま移動を続け、(3) の移動処理で戦場へ入れる（通常の占領処理が走る）。

### 2-4. 回復
日付が変わった tick に、戦闘に参加しておらず、自陣営が支配するプロヴィンスにいるユニットの兵力を `recovery_per_day` だけ回復する（上限 `unit_max_strength`）。

### 2-5. 他の処理との整合
- **戦争終了**（講和・自動終了）: その 2 陣営間の戦闘を、損害を出さずに終了する（`BattleEnded { winner: None }`）。攻撃側の移動は M3b の戦争終了処理どおりキャンセル。
- **ユニットの削除**（`DisbandUnit`、併合による解散、壊滅）: 戦闘から外し、片側が空になった戦闘は終了する。
- **リロード**: 戦闘は初期状態（無し）に戻る。

### 2-6. state_hash・コンソール・CLI
- `STATE_HASH_VERSION` を **3** に上げ、各ユニットの `strength`（`raw()`）、`battles`（ID 昇順に id・province・attackers・defenders・start_tick）、`next_battle_id` を追記する。
- コンソール: 問い合わせ `battles`（進行中の戦闘の一覧）。`units` の表示に兵力を足す。デバッグ用 `setstrength <unit> <value>`（`SimCommand::SetStrength`）。
- `gsg-cli run --dump-units` の各ユニットに `strength`（文字列の `Fixed`）を足す。`--dump-battles` で進行中の戦闘を出す。

### テスト
- 単体: 戦闘開始・参加・離脱、三つ巴の合流拒否、攻撃側の進捗凍結（長期戦の勝利後も 1 tick 1 プロヴィンスのまま）、攻撃側と防御側を兼ねるユニットの退却で両方の戦闘から外れること、損害の配分と端数の割り当て、壊滅、攻撃側と防御側の退却（候補なしでの壊滅を含む）、勝利後に攻撃側が進んで占領すること、講和による戦闘終了、`Disband` / 併合で戦闘から外れること、回復。
- 決定論: 複数の戦闘が同時に進むシナリオを 2 回実行して `state_hash` 列が一致、リプレイ再生で一致。乱数を引く回数が戦況で変わらないこと（同じシード・同じ tick 数なら、戦闘の数が同じ限り `rng.state()` が一致）。
- CLI 結合テスト: 日本地図で `war EJP WJP` → EJP ユニットを WJP ユニットのいるプロヴィンスへ移動 → 戦闘が始まり、所定 tick 後に決着がつき、`--replay-out` → `replay` が成功する。
- 既定値での 1 対 1（同兵力）の決着日数、2 対 1 の決着日数を報告（テストで固定してよい）。

---

## Step 3: gsg-app — 戦闘表示

1. **戦場マーカー**: 戦闘中のプロヴィンスの重心に、ユニットマーカーと区別できる戦闘マーカー（交差した剣の簡単な図形、または赤い枠）を描く。攻撃側ユニットから戦場へ赤い矢印。カリング・`wrap_x`・ズームの扱いはユニットマーカーと同じ。
2. **兵力表示**: ユニットマーカーに兵力バー（上限に対する割合）を付ける。選択パネルに兵力の数値と、戦闘中なら戦闘の情報。
3. **戦闘パネル**: 戦場プロヴィンスを選択したとき、選択パネルに両陣営のユニット一覧・総兵力・開始からの経過時間を出す。
4. **通知**: 戦闘開始・決着・選択中ユニットの壊滅と退却を HUD に通知する（M3b の移動停止通知と同じ仕組み）。

### 確認
- 日本地図: `war EJP WJP` → EJP ユニットを大阪（WJP ユニットあり）へ移動 → 戦闘マーカーと兵力バーが減っていく様子 → 決着 → 勝った側が進んで占領、のキャプチャ。

---

## Definition of Done（M3c 全体）

1. `cargo test --workspace` 全件パス、`cargo clippy --workspace --all-targets -- -D warnings` 警告ゼロ。
2. シミュレーション中（コマンド適用・tick 処理）に浮動小数を使っていない（ロード時の変換を除く）。
3. 戦争中でない陣営どうしの占領が、`SetParent` / `Annex` / `MakePeace` の後に残らない。
4. `gsg-cli run` で戦闘を含むシナリオを 2 回実行して出力が完全一致し、リプレイ再生でも一致する。
5. GUI で戦闘の開始・経過・決着・占領までを日本地図で確認できる。
6. 戦闘の数値をすべて `scenario.json` の `rules` から変えられる。
