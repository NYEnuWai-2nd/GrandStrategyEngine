# Milestone 2 実装計画書・詳細設計書：時間進行（GameClock）・CSR隣接グラフ・高速A*経路探索

対象リポジトリ: `GrandStrategyEngine`（ベースコミット: `main` / `af7e54f`）  
対象スコープ: `crates/gsg-core` / `crates/gsg-app` / `assets/data/adjacencies.json`

---

## 1. 既存コードの現状把握と指示書との差分・衝突点

### 1.1 関連モジュール・箇所の現状整理

| 領域 | ファイル:行 | 現状の設計・実装内容 | Milestone 2 での関わり |
| :--- | :--- | :--- | :--- |
| **World 本体** | `crates/gsg-core/src/world.rs:27-95` | `#[derive(Clone, Debug)] pub struct World`。ID `0` を予約（`ProvinceId(0)`=海、`StateId(0)`=海域ダミーステート、`CountryId(0)`=`NONE`）。`map_width`, `map_height`, `wrap_x`, `wrap_y`, `id_grid: Vec<u16>`, `map_mode`, `id_texture_dirty`, `lookup_dirty` を保持。 | `clock: GameClock` と `adjacency: AdjacencyGraph` をフィールド追加（`World::empty` でも空グラフ・デフォルト時計で初期化）。`Pathfinder` は検索用ワークスペース（可変スクラッチ）のため `World` 外に分離。 |
| **ローダーと Staging `reload`** | `crates/gsg-core/src/loader.rs:223-316` | `load_from_dir`（282-292行）で JSON 3種と `map/japan_provinces.png` を読み込み `id_grid` を構築。`World::reload_from_dir`（304-315行）は一時 `staged = load_from_dir(assets_dir)?` が完全成功したときのみ `*self = staged` で差し替え、`self.map_mode` を引き継ぎ、dirty フラグ2種を立てて `WorldEvent::WorldReloaded` を返す。 | `load_from_dir` 内で任意ファイル `data/adjacencies.json` の読み込み・検証と `AdjacencyGraph` 構築を実行。これにより不正な `adjacencies.json` は `*self = staged` 到達前に `Err(LoadError)` で失敗し、既存の Staging ロールバック保証がそのまま機能する。`reload_from_dir` では `map_mode` に加え `clock` も引き継ぐ。 |
| **Command / WorldEvent / Error** | `crates/gsg-core/src/command.rs:8-99`<br>`crates/gsg-core/src/types.rs:87-109, 117-239` | `Command` は `SetOwner`, `SetController`, `Annex`, `SetMapMode`, `ReloadData` の5種。`World::apply_command(&mut self, cmd, assets_dir)` で一元適用し、`CommandResult { events: Vec<WorldEvent>, message: String }` を返す。失敗時は `self` 無変更。 | `Command` に時間系4種（`AdvanceTicks`, `SetSpeed`, `SetPaused`, `TogglePause`）、`WorldEvent` に `TickAdvanced`, `DayChanged`, `MonthChanged`, `SpeedChanged`, `PauseChanged`、`LoadError` / `CommandError` / `ParseError` に隣接・時間・経路関連バリアントを追加。 |
| **コンソールパーサ・補完** | `crates/gsg-core/src/console_parser.rs:21-311`<br>`crates/gsg-app/src/ui/console.rs:162-238` | `parse_console_line(world, input) -> Result<ConsoleAction, ParseError>`、`autocomplete_candidates(world, prefix) -> Vec<String>`、`help_text() -> &'static str`（3行目に「公開 API のシグネチャは固定」と明記）。`Console::submit` が `ConsoleAction` を実行。 | 公開関数シグネチャを維持したまま、`COMMAND_NAMES` / `ConsoleAction` を拡張し `pause`, `speed`, `tick`, `adj`, `path`, `path clear` に対応。 |
| **2D カメラ** | `crates/gsg-app/src/camera.rs:19-173` | `Camera2D { center_uv, zoom, wrap_x, wrap_y }`。`visible_uv_bounds`（60-67行）を唯一の真実源とし、`screen_to_uv`（97-108行）を実装。**`uv_to_screen` は 111-122行に既に実装済みだが `#[cfg(test)]` 限定**。 | `camera.rs:111` の `#[cfg(test)]` を外して `Camera2D::uv_to_screen` を公開し、`wrap_x` / `wrap_y` 対応の最短側投影ヘルパと矩形クリップを追加。 |
| **HUD / パネル配置** | `crates/gsg-app/src/ui/hud.rs:10-84, 126-221`<br>`crates/gsg-app/src/ui/console.rs:338-343` | `top_bar` はマップモード切替・コンソール開閉・リロード・カメラリセット・GPU統計を表示。`selection_panel`（`hud.rs:137-140`）は `Align2::LEFT_BOTTOM, vec2(12.0, -12.0)` に配置されており、左下既定位置の `Console`（`console.rs:341`, `left()+12, bottom()-340`）と重なる。 | `hud.rs:139` のアンカーを `Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -12.0)` へ変更。`top_bar` に現在日時・`▶/⏸`・`1〜5速`・`隣接線` トグルを追加。 |
| **マップ描画とフレーム駆動** | `crates/gsg-app/src/main.rs:199-364`<br>`crates/gsg-app/src/render.rs:303-369, 410-413` | `handle_shortcuts`（199-224行）は `ctx.egui_wants_keyboard_input()` でガード。`map_panel`（227-308行）で `render::paint_map(ui.painter(), rect, uniforms)`（293行）によりカスタム wgpu コールバックを描画。GPU テクスチャ転送は `id_texture_dirty` / `lookup_dirty` 時のみ実行。`request_repaint` は未呼び出し（イベント駆動）。 | `GsgApp` に `dt` アキュムレータと `Pathfinder`・オーバーレイ状態を保持。`!world.clock.paused` 時のみ `ctx.request_repaint()` を呼ぶ。`paint_map` 直後に同一 `CentralPanel` のクリップ済み `egui::Painter` で隣接線・経路オーバーレイを描画。 |

### 1.2 指示書との差分・既存コードとの衝突点（実装時の要注意事項）

1. **`Camera2D::uv_to_screen` は既に `#[cfg(test)]` で存在する（`crates/gsg-app/src/camera.rs:111-122`）**
   - 新規に別シグネチャで重複定義するとテストコード（`camera.rs:242`）と衝突する。既存の `pub fn uv_to_screen(&self, uv: [f32; 2], viewport_rect: Rect, map_size: (u32, u32)) -> Pos2` から `#[cfg(test)]` を除去してそのまま採用する。
2. **既存のオートコンプリート完全一致テスト2箇所との衝突**
   - `crates/gsg-core/src/console_parser.rs:416-428` および `crates/gsg-core/tests/integration_tests.rs:618-639` が、`autocomplete_candidates(&world, "")` の全コマンド配列および `autocomplete_candidates(&world, "s")`（638行、現在は `["setcontroller", "setowner"]`）を `assert_eq!` で完全一致検証している。
   - `COMMAND_NAMES` に `"adj"`, `"path"`, `"pause"`, `"speed"`, `"tick"` を追加すると、空文字候補が8件→13件、`"s"` 候補に `"speed"` が加わるため、これら2テストの期待値更新が必須となる（`help_text` の検証 `integration_tests.rs:743-768` は `contains` 判定のため破壊されないが、新コマンドの検証を追加する）。
3. **既存ロールバックテストにおける `format!("{world:?}")` 比較（`loader.rs:520-522`, `integration_tests.rs:326, 347, 358, 367`）**
   - リロード失敗時に `World` が 1 ビットも変化していないことを `Debug` 文字列完全一致で検証している。
   - `World` に追加する `GameClock` と `AdjacencyGraph` は必ず `Clone, Debug` を derive し、失敗パスでは `self` に一切触れない Staging 方式を厳守する必要がある。また、探索のたびに `generation` や `seen_gen` が書き換わる `Pathfinder` を `World` の外（`GsgApp` 側および呼び出し側）に置くことで、読み取り専用の経路探索で `World` の状態や `Debug` 出力が汚染されない。
4. **`console_parser.rs:3` の「公開 API のシグネチャは固定」制約**
   - `parse_console_line`, `autocomplete_candidates`, `help_text` の引数・戻り値型は変更せず、`ConsoleAction` / `Command` / `ParseError` の enum バリアント追加のみで機能拡張する。
5. **Windows / JIS キーボード配列における `+` ショートカットの扱い**
   - `main.rs:204` の `i.key_pressed(...)` だけでは、日本語 JIS 配列の `+`（`Shift + ;`）や US 配列の `+`（`Shift + =`）を `egui::Key::Plus` 単体で拾えないケースがある。`Key::Plus` / `Key::Equals` と文字イベント `egui::Event::Text("+")` / `Text("-")` を併用する必要がある（詳細は §3.3）。

---

## 2. `gsg-core` モジュール詳細設計

`crates/gsg-core/src/lib.rs` に以下の3モジュールを公開追加し、主要型を再エクスポートする。
- `pub mod clock;`（再エクスポート: `CalendarDate`, `GameClock`, `TickUnit`）
- `pub mod adjacency;`（再エクスポート: `AdjacencyEdge`, `AdjacencyEntry`, `AdjacencyGraph`, `DIST_SCALE`, `EdgeKind`）
- `pub mod pathfind;`（再エクスポート: `PathResult`, `Pathfinder`）

### 2.1 `crates/gsg-core/src/clock.rs`（決定論的時間進行）

#### 型定義・公開 API シグネチャ

```rust
use serde::{Deserialize, Serialize};

pub const MIN_SPEED: u8 = 1;
pub const MAX_SPEED: u8 = 5;
pub const DEFAULT_SPEED: u8 = 3;
pub const DEFAULT_START_YEAR: i32 = 1936;

/// 1 ティックが表す時間単位。
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TickUnit {
    #[default]
    Hour,
    Day,
}

/// 表示・イベント通知用のカレンダー日時（`tick` からの純粋変換結果）。
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CalendarDate {
    pub year: i32,
    pub month: u8, // 1..=12
    pub day: u8,   // 1..=31
    pub hour: u8,  // 0..=23 (TickUnit::Day のときは常に 0)
}

/// ゲーム内時計。`tick` を唯一の正 (Single Source of Truth) とする。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameClock {
    pub tick: u64,
    pub speed: u8, // 1..=5
    pub paused: bool,
    pub tick_unit: TickUnit,
    pub start_year: i32,
}

impl Default for GameClock {
    fn default() -> Self {
        Self {
            tick: 0,
            speed: DEFAULT_SPEED, // 3
            paused: true,
            tick_unit: TickUnit::Hour,
            start_year: DEFAULT_START_YEAR, // 1936 (1936-01-01 00:00)
        }
    }
}

impl GameClock {
    pub fn new(start_year: i32, tick_unit: TickUnit) -> Self;

    /// 開始時点 (`start_year-01-01 00:00`) からの経過日数。
    /// `Hour` の場合は `tick / 24`、`Day` の場合は `tick`。
    pub fn total_days(&self) -> u64;

    /// 現在ティックに対応するカレンダー日時を返す。
    pub fn current_date(&self) -> CalendarDate;

    /// HUD・ログ表示用フォーマット。
    /// `TickUnit::Hour` → `"1936-01-01 00:00"`、`TickUnit::Day` → `"1936-01-01"`。
    pub fn format_datetime(&self) -> String;

    /// 指定された経過日数 (`0` = `start_year-01-01`) を `(year, month, day)` に変換する。
    pub fn days_to_ymd(start_year: i32, total_days: u64) -> (i32, u8, u8);
}
```

#### `Command` / `WorldEvent` / `CommandError` の拡張

- `Command`（`crates/gsg-core/src/command.rs`）に追加:
  - `AdvanceTicks(u32)`
  - `SetSpeed(u8)`
  - `SetPaused(bool)`
  - `TogglePause`
- `WorldEvent`（`crates/gsg-core/src/types.rs`）に追加:
  - `TickAdvanced { tick: u64 }`
  - `DayChanged { year: i32, month: u8, day: u8 }`
  - `MonthChanged { year: i32, month: u8 }`
  - `SpeedChanged { speed: u8 }`
  - `PauseChanged { paused: bool }`
- `CommandError`（`crates/gsg-core/src/types.rs`）に追加:
  - `InvalidSpeed(u8)`（`1..=5` 範囲外）
  - `TickCountTooLarge { requested: u32, max: u32 }`（コンソール等からの異常値防御、上限 `MAX_ADVANCE_TICKS: u32 = 1_000_000` ≒ 114年分）

#### 日・月境界イベントの発火アルゴリズム（`O(経過日数)`）

`AdvanceTicks(n)` 適用時:
1. `n == 0` の場合は `clock.tick` を変更せず `events: Vec::new()` を返す。
2. `n > MAX_ADVANCE_TICKS` の場合は `Err(CommandError::TickCountTooLarge { ... })` を返し `self` 無変更。
3. 更新前の経過日数 `old_days = self.clock.total_days()` を記録し、`self.clock.tick = self.clock.tick.saturating_add(u64::from(n))` に進めた後の経過日数 `new_days = self.clock.total_days()` を求める。
4. `for d in (old_days + 1)..=new_days` を走査:
   - `let (year, month, day) = GameClock::days_to_ymd(self.clock.start_year, d);`
   - `events.push(WorldEvent::DayChanged { year, month, day });`
   - `if day == 1 { events.push(WorldEvent::MonthChanged { year, month }); }`
     （※ `d >= old_days + 1 >= 1` なので開始日 `d = 0` は含まれず、`day == 1` は月境界を跨いだ日と完全に同値。`TickUnit::Hour` でも `TickUnit::Day` でも同一ロジックで動作する。）
5. 最後に `events.push(WorldEvent::TickAdvanced { tick: self.clock.tick })` を追加する。
6. **重要**: `AdvanceTicks` / `SetSpeed` / `SetPaused` / `TogglePause` はマップ描画色を一切変えないため、`self.lookup_dirty` および `self.id_texture_dirty` は **変更しない**（再生中の不要な GPU テクスチャ再転送をゼロに保つ）。

---

### 2.2 `crates/gsg-core/src/adjacency.rs`（CSR隣接グラフ・海峡・重心）

#### 型定義・公開 API シグネチャ

```rust
use serde::{Deserialize, Serialize};
use crate::types::{LoadError, ProvinceId};

/// UV 距離 `1.0` あたりの整数コストスケール。
pub const DIST_SCALE: f64 = 10_000.0;

/// 隣接エッジの種別。`#[repr(u8)]` により `AdjacencyEdge` 全体を 8 bytes に収める。
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Land = 0,
    Strait = 1,
    Canal = 2,
}

impl EdgeKind {
    pub fn as_str(self) -> &'static str;
    /// JSON で `cost_multiplier` 省略時の既定係数 (`Land` = 1.0, `Strait` = 1.5, `Canal` = 1.0)。
    pub fn default_multiplier(self) -> f64;
}

/// CSR の 1 有向エッジ (`size_of::<AdjacencyEdge>() == 8`)。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct AdjacencyEdge {
    pub to: ProvinceId,
    pub kind: EdgeKind,
    pub cost: u32,
}

/// `adjacencies.json` の 1 エントリ（デシリアライズおよび構築入力用）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdjacencyEntry {
    pub from: u16,
    pub to: u16,
    pub kind: EdgeKind,
    #[serde(default)]
    pub cost_multiplier: Option<f64>,
}

/// CSR (Compressed Sparse Row) 形式の無向隣接グラフ。
#[derive(Clone, Debug, PartialEq)]
pub struct AdjacencyGraph {
    /// 長さ `num_provinces + 1`（`ProvinceId(0)` を含む）。
    pub offsets: Vec<u32>,
    /// 双方向展開済みの有向エッジ列。各頂点のスライス内は `to` 昇順。
    pub edges: Vec<AdjacencyEdge>,
    /// 長さ `num_provinces`。正規化 UV 重心 `[u, v]` (`0.0..1.0`)。
    pub centroids: Vec<[f32; 2]>,
    pub wrap_x: bool,
    pub wrap_y: bool,
    /// A* ヒューリスティックの許容性を保証するための最小エッジ係数 `min(1.0, min_e multiplier)`。
    min_cost_multiplier: f64,
}

impl AdjacencyGraph {
    /// `World::empty` 用の空グラフ（`ProvinceId(0)` の1頂点のみ、エッジ0本）。
    pub fn empty() -> Self;

    /// `O(1)` で指定プロヴィンスの隣接エッジスライスを返す。
    /// `ProvinceId(0)` や範囲外 ID に対してもパニックせず `&[]` を返す。
    #[inline]
    pub fn neighbors(&self, id: ProvinceId) -> &[AdjacencyEdge];

    /// `id_grid` と任意の追加接続定義 (`extra`) から CSR グラフと UV 重心を一括構築する。
    pub fn build(
        num_provinces: usize, // world.provinces.len() (海 0 を含む)
        width: u32,
        height: u32,
        wrap_x: bool,
        wrap_y: bool,
        id_grid: &[u16],
        extra: &[AdjacencyEntry],
    ) -> Result<Self, LoadError>;

    /// 2 プロヴィンス重心間の最短正規化 UV 距離 (`wrap_x` / `wrap_y` 考慮、`f64`)。
    pub fn centroid_uv_distance(&self, a: ProvinceId, b: ProvinceId) -> f64;

    /// A* 用の許容的・一貫的ヒューリスティック値 (`u32`)。
    #[inline]
    pub fn heuristic(&self, from: ProvinceId, goal: ProvinceId) -> u32;
}
```

#### 1パス `id_grid` 走査と `wrap_x` 跨ぎ対応の重心計算方式

`5632×2304`（約1,300万ピクセル）規模でも三角関数（`sin`/`cos`/`atan2`）を一切使わず、**純粋整数演算のみ**で日付変更線（`x = W - 1` ↔ `x = 0`）を跨ぐプロヴィンスの重心を正確に求める「先頭ピクセル基準アンラップ法（Anchor-Relative Unwrapping）」を採用する。

1. **前提**: 単一プロヴィンスの横幅はマップ全幅の半分（`W / 2`）未満である。
2. **作業配列**（長さ `num_provinces`）:
   - `count: Vec<u32>`、`first_x: Vec<u32>`、`sum_dx: Vec<i64>`、`first_y: Vec<u32>`、`sum_dy: Vec<i64>`
3. **1パス走査**（`y in 0..H`, `x in 0..W`, `a = id_grid[y * W + x]`）:
   - **`a == 0`（海域）のとき**: 重心加算も右隣・下隣ペア検査も即 `continue` でスキップする（有効な陸路エッジは両端とも非0であるため、`a == 0` を飛ばしても非0同士の隣接ペアは 100% 捕捉でき、海洋ピクセル7割超のマップで大幅に高速化される）。
   - **重心累積（`a != 0`）**:
     - `count[a] == 0` なら `first_x[a] = x`、`first_y[a] = y`。
     - 2ピクセル目以降は `dx = x as i64 - first_x[a] as i64` を計算し、`wrap_x` 有効時は:
       - `dx > (W / 2) as i64` なら `dx -= W as i64`
       - `dx < -((W / 2) as i64)` なら `dx += W as i64`
       として `sum_dx[a] += dx`（`wrap_y` 有効時の `dy` も同様。無効時は `dy = y as i64 - first_y[a] as i64` のまま）。
     - `count[a] += 1`。
   - **隣接収集（`a != 0`）**:
     - 右隣: `x + 1 < W` なら `b = id_grid[row + x + 1]`、`x + 1 == W && wrap_x && W > 1` なら `b = id_grid[row]`。`b != 0 && b != a` のとき正規化ペア `(a.min(b), a.max(b))` を `land_pairs: Vec<(u16, u16)>` に追加（直前に push したペアと同一ならスキップする1要素レジスタキャッシュで `Vec` 肥大化を抑制）。
     - 下隣: `y + 1 < H` なら `b = id_grid[row + W + x]`、`y + 1 == H && wrap_y && H > 1` なら `b = id_grid[x]`。同様に `b != 0 && b != a` なら `(a.min(b), a.max(b))` を追加。
4. **重心確定**:
   - `count[p] > 0` の各プロヴィンスについて:
     - `mean_x = first_x[p] as f64 + (sum_dx[p] as f64) / (count[p] as f64) + 0.5`
     - `u = (mean_x / W as f64)`（`wrap_x` 時は `rem_euclid(1.0)` で `[0.0, 1.0)` に正規化）
     - 同様に `v` を算出して `[u as f32, v as f32]` を格納。
   - **利点**: 境界を跨がない通常プロヴィンスでは算術平均 `(Σx / N + 0.5) / W` と数学的に厳密一致し、境界を跨ぐプロヴィンスでもマップ中央（`u = 0.5`）へ飛ぶ破綻が一切起きない。また加算順序が整数 `i64` なので完全に決定論的である。
5. **重複除去と `adjacencies.json` マージ**:
   - `land_pairs.sort_unstable(); land_pairs.dedup();` で陸路無向ペア集合を得る。
   - `extra: &[AdjacencyEntry]` を検証:
     - `from == 0 || to == 0 || from as usize >= num_provinces || to as usize >= num_provinces` → `LoadError::UnknownAdjacencyProvince { from, to }`
     - `from == to` → `LoadError::SelfAdjacency { province: from }`
     - `!multiplier.is_finite() || multiplier <= 0.0` → `LoadError::InvalidAdjacencyMultiplier { from, to, multiplier }`
     - `extra` 内で同じ無向ペア `(from.min(to), from.max(to))` が複数回定義されている場合 → `LoadError::DuplicateAdjacency { from, to }`
   - 同一無向ペアが `land_pairs` と `extra` の両方にある場合は `extra` の種別・係数で上書きする。
   - 各無向ペア `(u, v, kind, mult)` のコストを計算し、有向エッジ `(u -> v)` と `(v -> u)` の2本を生成、`(from, to)` 昇順ソート後に `offsets` と `edges` を1パスで詰めて CSR を完成させる。

#### コスト・ヒューリスティックの整数スケールと許容性（Admissibility & Consistency）の証明

- **距離定義**: 重心 `c_u = [u_x, u_y]`, `c_v = [v_x, v_y]` 間の正規化 UV 最短距離 $d(u, v)$ を `f64` で計算する:
  $$\Delta x = \begin{cases} \min(|u_x - v_x|, 1 - |u_x - v_x|) & (\text{wrap\_x}) \\ |u_x - v_x| & (\text{otherwise}) \end{cases}, \quad \Delta y = \begin{cases} \min(|u_y - v_y|, 1 - |u_y - v_y|) & (\text{wrap\_y}) \\ |u_y - v_y| & (\text{otherwise}) \end{cases}$$
  $$d(u, v) = \sqrt{(\Delta x)^2 + (\Delta y)^2} \in [0, \sqrt{2}]$$
- **整数スケール**: $S = \text{DIST\_SCALE} = 10{,}000.0$。
  - マップ全幅 = $10{,}000$ コスト単位。1万プロヴィンスの世界地図（隣接重心距離 $\approx 0.005$）でも隣接コストが約 $50$ となり十分な分解能を持ち、かつ全65,535頂点を経由する最悪経路でも総コスト $< 10^9 < \text{u32::MAX} (4.29 \times 10^9)$ でオーバーフローしない。
- **丸め規則（エッジは切り上げ `ceil`、ヒューリスティックは切り捨て `floor`）**:
  - エッジ $(u, v)$（係数 $m(u, v) > 0$）のコスト:
    $$\text{cost}(u, v) = \max\left(1,\; \lceil S \cdot m(u, v) \cdot d(u, v) \rceil\right)$$
  - グラフ全体の最小係数 $m_{\min} = \min\left(1.0,\; \min_{e \in E} m(e)\right)$（通常の陸路 `1.0`・海峡 `1.5` のみなら $m_{\min} = 1.0$）を用いたヒューリスティック:
    $$h(u) = \lfloor S \cdot m_{\min} \cdot d(u, \text{goal}) \rfloor$$
- **許容性（Admissibility）および一貫性（Consistency / Monotonicity）の数学的根拠**:
  - 注意: 仮にエッジコストに `round` や `floor` を使うと、同一直線上に $S \cdot d = 100.4$ のエッジが3本並んだ場合に $\text{cost} = 100 \times 3 = 300$ となる一方、$h = \lfloor 301.2 \rfloor = 301 > 300$ となり **許容性が破綻する**。
  - これに対し、エッジに $\lceil \cdot \rceil$、ヒューリスティックに $\lfloor \cdot \rfloor$ を用いると、任意の実数 $A, B \ge 0$ について $B = \lfloor B \rfloor + \{B\}\;(0 \le \{B\} < 1)$ より $A + B < \lceil A \rceil + \lfloor B \rfloor + 1$ が成り立ち、右辺の $\lceil A \rceil + \lfloor B \rfloor$ は整数であるため必ず
    $$\lfloor A + B \rfloor \le \lceil A \rceil + \lfloor B \rfloor$$
    が成立する。トーラス／円筒ユークリッド距離の三角不等式 $d(u, g) \le d(u, v) + d(v, g)$ の両辺に $S \cdot m_{\min} > 0$ を掛け、$m_{\min} \le m(u, v)$ を用いると:
    $$h(u) = \lfloor S m_{\min} d(u, g) \rfloor \le \lfloor S m(u, v) d(u, v) + S m_{\min} d(v, g) \rfloor \le \lceil S m(u, v) d(u, v) \rceil + \lfloor S m_{\min} d(v, g) \rfloor \le \text{cost}(u, v) + h(v)$$
    かつ $h(g) = 0$ が厳密に成り立つ。したがって $h$ は常に **一貫的（consistent）かつ許容的（admissible）** であり、A* で最初にポップされた頂点の `g_score` は常に最短コストであることが保証される。

#### `World` への組み込みと `reload` ロールバック

- `loader.rs` に `pub const ADJACENCIES_FILE: &str = "data/adjacencies.json";` を追加。
- `read_optional_json<T>(&dir.join(ADJACENCIES_FILE))`:
  - ファイルが存在しない（`io::ErrorKind::NotFound`）場合のみ `Ok(Vec::new())` として陸路のみで続行。
  - ファイルが存在して IO エラー・JSON 構文エラー・スキーマ違反・存在しない `ProvinceId`（`0` または `>= world.provinces.len()`）がある場合は `Err(LoadError)` を返す。
- `load_from_dir` の末尾（`load_id_grid` 直後）で `world.adjacency = AdjacencyGraph::build(...)` を呼ぶ。
- `World::reload_from_dir` は `let mut staged = load_from_dir(assets_dir)?;` が成功した後にのみ `staged.map_mode = self.map_mode; staged.clock = self.clock; *self = staged;` を実行するため、`adjacencies.json` の検証失敗時は直前の正常な `World`（`adjacency` 含む）が無傷で維持される。

---

### 2.3 `crates/gsg-core/src/pathfind.rs`（世代カウンタ式ゼロアロケーション A*）

#### 型定義・公開 API シグネチャ

```rust
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use crate::adjacency::AdjacencyGraph;
use crate::types::ProvinceId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathResult {
    pub provinces: Vec<ProvinceId>,
    pub total_cost: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Pathfinder {
    generation: u32,
    seen_gen: Vec<u32>,
    g_score: Vec<u32>,
    came_from: Vec<u16>,
    open: BinaryHeap<Reverse<(u32, u16)>>,
}

impl Pathfinder {
    pub fn new() -> Self;
    pub fn with_capacity(num_provinces: usize) -> Self;

    /// ゼロアロケーション（初回リサイズおよび結果 `PathResult.provinces` を除く）の A* 経路探索。
    pub fn find_path(
        &mut self,
        graph: &AdjacencyGraph,
        start: ProvinceId,
        goal: ProvinceId,
        can_enter: impl Fn(ProvinceId) -> bool,
    ) -> Option<PathResult>;
}
```

#### 世代カウンタ2値マーキング方式（追加配列なしで `open` / `closed` を `O(1)` 判別）

指示書の5フィールドのみ（追加の `closed: Vec<u32>` を持たず）でポップ時の `sqrt` 再計算も不要にするため、`generation` を探索ごとに **2ずつ加算** する:
- `if self.generation >= u32::MAX - 2 { self.seen_gen.fill(0); self.generation = 0; }`
- `self.generation += 2;`
- `let open_mark = self.generation - 1;`（今探索で発見済み・未確定）
- `let closed_mark = self.generation;`（今探索で最短コスト確定済み）
- **早期リターン**:
  - `start.0 == 0 || goal.0 == 0` または頂点数範囲外 → `None`
  - `!can_enter(start) || !can_enter(goal)` → `None`
  - `start == goal` → `Some(PathResult { provinces: vec![start], total_cost: 0 })`
- **探索ループ**:
  - `self.open.clear();`（ヒープ容量は維持）
  - `seen_gen[start] = open_mark; g_score[start] = 0; came_from[start] = start.0;`
  - `open.push(Reverse((graph.heuristic(start, goal), start.0)));`
  - `while let Some(Reverse((_, u_raw))) = self.open.pop()`:
    - `if self.seen_gen[u] == closed_mark { continue; }`（古い重複エントリを `O(1)` で破棄）
    - `if u_raw == goal.0`: `came_from` を `goal` から `start` まで逆追跡して `reverse()` し、`Some(PathResult { provinces, total_cost: self.g_score[u] })` を返す。
    - `self.seen_gen[u] = closed_mark;`
    - `for edge in graph.neighbors(ProvinceId(u_raw))`:
      - `v = edge.to.0 as usize;`
      - `if self.seen_gen[v] == closed_mark || !can_enter(edge.to) { continue; }`
      - `tentative_g = self.g_score[u].saturating_add(edge.cost);`
      - `prev_g = if self.seen_gen[v] == open_mark { self.g_score[v] } else { u32::MAX };`
      - `if tentative_g < prev_g`: `seen_gen[v] = open_mark; g_score[v] = tentative_g; came_from[v] = u_raw; open.push(Reverse((tentative_g.saturating_add(graph.heuristic(edge.to, goal)), edge.to.0)));`
  - ヒープが空になったら `None`。

---

### 2.4 `crates/gsg-core/src/console_parser.rs` の拡張

`ConsoleAction` に以下を追加し、`COMMAND_NAMES`（ソート済み13コマンド）を更新する:
- `pause` → `ConsoleAction::Command(Command::TogglePause)`
- `speed <1..5>` → `ConsoleAction::Command(Command::SetSpeed(u8))`（補完: `["1", "2", "3", "4", "5"]`）
- `tick <N>` → `ConsoleAction::Command(Command::AdvanceTicks(u32))`
- `adj [province_id]` → `ConsoleAction::Adj(Option<ProvinceId>)`（補完: `1..=M` のプロヴィンスID、`info` と同仕様）
- `path <from_id> <to_id> [same_owner]` → `ConsoleAction::Path { from: ProvinceId, to: ProvinceId, same_owner: bool }`
- `path clear` → `ConsoleAction::PathClear`
  - `path` の Tab 補完: 第1引数では `"clear"` + プロヴィンスID `1..=M`、第1引数が `"clear"` 以外のとき第2引数でプロヴィンスID `1..=M`、第3引数で `["same_owner"]` を候補提示する。

---

## 3. `gsg-app` 側詳細設計

### 3.1 `dt` アキュムレータと 1 フレーム最大ティック上限（`crates/gsg-app/src/main.rs`）

- **`GsgApp` 追加フィールド**:
  ```rust
  last_tick_instant: Option<std::time::Instant>,
  tick_accumulator: f64, // 蓄積された未消化ティック数 (小数含む)
  pathfinder: gsg_core::Pathfinder,
  show_adjacency_overlay: bool,
  active_path: Option<ActivePathOverlay>,
  ```
  ここで `ActivePathOverlay { pub from: ProvinceId, pub to: ProvinceId, pub same_owner: bool, pub result: PathResult }`。
- **速度テーブルと上限設定**:
  - `TickUnit::Hour` 時（1日=24ティック）の目標レート `ticks_per_sec`:
    - `1速`: `4.0`（6秒/日）、`2速`: `12.0`（2秒/日）、`3速`: `24.0`（1秒/日）、`4速`: `72.0`（3日/秒）、`5速`: `240.0`（10日/秒）
  - `TickUnit::Day` 時の目標レート:
    - `1速`: `1.0`、`2速`: `3.0`、`3速`: `6.0`、`4速`: `15.0`、`5速`: `30.0`
  - フレーム経過時間のクランプ: `const MAX_FRAME_DT_SECS: f64 = 0.25;`（ウィンドウ移動やスリープ復帰時のスパイク防止）
  - 1フレーム最大ティック上限: `const MAX_TICKS_PER_FRAME: u32 = 16;`
- **更新手順（`GsgApp::step_clock(&mut self, now: Instant)`）**:
  1. `self.world.clock.paused` が `true` の間は `self.last_tick_instant = None; self.tick_accumulator = 0.0;` に保ち即リターン。
  2. `!paused` への遷移初回フレーム（`last_tick_instant == None`）は `self.last_tick_instant = Some(now)` のみ記録して `dt = 0.0` とする（一時停止中の待機時間が一気に加算されるのを防ぐ）。
  3. 2フレーム目以降は `dt = now.duration_since(prev).as_secs_f64().min(MAX_FRAME_DT_SECS)` を求め、`self.tick_accumulator += dt * rate;`。
  4. `let raw_ticks = self.tick_accumulator.floor() as u64;`
     - `raw_ticks == 0` なら何もしない。
     - `raw_ticks <= u64::from(MAX_TICKS_PER_FRAME)` なら `self.tick_accumulator -= raw_ticks as f64;`（端数ティックを維持して滑らかに進行）。
     - `raw_ticks > u64::from(MAX_TICKS_PER_FRAME)` なら **`self.tick_accumulator = 0.0;` にリセット** する（処理落ち時に未消化負債が無限蓄積して減速・停止後も勝手に進み続ける Spiral of Death を防止）。
  5. `self.world.apply_command(Command::AdvanceTicks(ticks), None)` を適用する（自動フレーム進行ではコンソールログ出力を行わない）。

### 3.2 `request_repaint` 方針

- `GsgApp::ui` の末尾（`render::sync_world` 直後）で以下を実行する:
  ```rust
  if !self.world.clock.paused {
      ctx.request_repaint();
  }
  ```
- 一時停止中（`paused == true`）は `request_repaint()` を呼ばないため、マウス移動やキー入力がないアイドル時の CPU / GPU 消費がゼロに抑えられる。
- 再生中（`!paused`）はネイティブ VSync 周期で再描画されるが、`AdvanceTicks` は `id_texture_dirty` / `lookup_dirty` を立てないため GPU へのテクスチャ再アップロードは発生せず、64 bytes の uniform 更新のみで軽量に動作する。

### 3.3 ショートカットとコンソールフォーカスの競合回避

1. **コンソール入力中の完全遮断**:
   - `main.rs:201` の `if ctx.egui_wants_keyboard_input() || ctx.memory(|m| m.has_focus(Console::input_id())) { return; }` により、コンソール `TextEdit` フォーカス中は `Space`, `+`, `-`, `1..3`, `R`, `Home` を一切発火させない。
2. **HUD ボタンクリック直後の `Space` 二重発火防止**:
   - `hud::top_bar` 内の `▶/⏸` ボタンや速度ボタンがクリックされた際、egui がそのボタンウィジェットにキーボードフォーカスを残すと、直後の `Space` キー押下で「egui 標準のボタン押下」と「`handle_shortcuts` の `Key::Space`」が同一フレームで二重発火してトグルが打ち消し合う恐れがある。
   - 対策として、`top_bar` のボタンクリック時（`if resp.clicked()`）に `resp.surrender_focus()` を呼ぶとともに、`handle_shortcuts` 側では `ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space))` で消費する。
3. **キーボード配列非依存の `+` / `-` 検出**:
   - `Space` → `Command::TogglePause`
   - `+`（速度 +1、上限5でクランプ）: `i.key_pressed(Key::Plus)` または `i.key_pressed(Key::Equals)` または `i.events` 内の `egui::Event::Text(t) if t == "+"`（JIS 配列 `Shift + ;`・US 配列 `Shift + =`・テンキー `+` のすべてに対応）。
   - `-`（速度 -1、下限1でクランプ）: `i.key_pressed(Key::Minus)` または `egui::Event::Text(t) if t == "-"`。
   - 既に上限5 / 下限1に達している場合はコマンドを発行せず静かに無視する（不要なエラーログを出さない）。

### 3.4 HUD 拡張・`selection_panel` 移動・コンソール連携

- **`selection_panel` の移動（`crates/gsg-app/src/ui/hud.rs:139`）**:
  - `.anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(12.0, -12.0))` → **`.anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -12.0))`** へ変更（ドキュメントコメントも「右下の半透明オーバーレイ」に更新）。
- **上部バー拡張（`hud.rs`）**:
  - `TopBarState` に `datetime_text: String`, `paused: bool`, `speed: u8`, `show_adjacency: bool` を追加。
  - `HudAction` に `TogglePause`, `SetSpeed(u8)`, `ToggleAdjacencyOverlay` を追加。
  - 表示要素: 現在日時（等幅フォント `1936-01-01 00:00`）、`▶` / `⏸` トグルボタン（ホバーヒント `Space`）、`1`〜`5` の `selectable_label` 速度ボタン群（ホバーヒント `+ / -`）、`隣接線` トグルボタン（`selectable_label`）。
- **コンソール結果連携（`crates/gsg-app/src/ui/console.rs`）**:
  - `ConsoleAction::Adj(opt_id)`: `Console::submit` 内で `opt_id.unwrap_or(selected)` を解決（未選択0なら `info` と同様の案内エラー）し、`world.adjacency.neighbors(target)` を整形してログ出力。
  - `ConsoleAction::Path` / `PathClear`: `SubmitOutcome` に `pub path_cmd: Option<PathOverlayCmd>` を追加して `GsgApp` へ返し、`GsgApp::handle_submit_outcome` 内で `std::time::Instant::now()` 計測つきの `self.pathfinder.find_path(...)` を実行、通過県数・総コスト・計算時間 `µs` をコンソールへ出力しつつ `self.active_path` を更新する（既存の `Console::submit` / `Console::show` の引数シグネチャを壊さないため既存テストがそのまま通る）。

### 3.5 `Camera2D::uv_to_screen` とオーバーレイ線分描画（`wrap_x` 最短側投影・クリップ）

1. **`Camera2D` の投影・最短折り返し計算（`crates/gsg-app/src/camera.rs`）**:
   - `camera.rs:111` の `#[cfg(test)]` を外し `pub fn uv_to_screen(&self, uv: [f32; 2], viewport_rect: Rect, map_size: (u32, u32)) -> Pos2` を公開。
   - 2点 `a, b: [f32; 2]`（ともに `[0, 1)`）を結ぶ線分の UV 変位 `(du, dv)` を算出:
     - `wrap_x` 有効時: `du = b[0] - a[0]` に対し `du > 0.5` なら `du -= 1.0`、`du < -0.5` なら `du += 1.0`（これで常に `|du| <= 0.5` の最短側へ向かう）。`wrap_y` も同様。
   - **可視周期シフト列挙**:
     - `wrap_x` 有効時はカメラが `u = 0.0` 付近を見ていると `visible_uv_bounds` の `uv_min[0]` が負（例 `-0.2`）や `1.0` 超になるため、基準区間 `[min(a_u, a_u + du), max(a_u, a_u + du)]` を整数シフト `k: i32`（`[a_u + k, a_u + du + k]`）したもののうち `[uv_min[0], uv_max[0]]` と交差するすべての `k`（通常1個、全体縮小表示時でも最大2〜3個）について `uv_to_screen` でスクリーン座標 `(p0, p1)` に変換して描画する。これによりパン位置に依らず端を跨ぐ線分が途切れず最短側へ描画される。
2. **矩形クリッピングと描画レイヤー順**:
   - `main.rs` の `map_panel` 内、`render::paint_map(ui.painter(), rect, uniforms)` の **直後** に `let painter = ui.painter().with_clip_rect(rect);` を作成してオーバーレイを描画する。
   - この順序により、オーバーレイ線は **wgpu マップの上** に描かれ、かつ `Order::Middle` のコンソールウィンドウ・`selection_panel` や `Order::Tooltip` のホバーツールチップの **背面** に収まる（UI ウィンドウの上に線が突き抜けない）。
   - さらに高ズーム（最大32倍）時に `egui::Shape::dashed_line` が画面外まで数千個の破線頂点を生成しないよう、スクリーン空間で `rect.expand(16.0)` に対する Liang-Barsky 線分クリップ関数 `clip_segment_to_rect(p0, p1, clip_rect) -> Option<(Pos2, Pos2)>` を通してからシェイプを生成する。
3. **視覚スタイル**:
   - **隣接デバッグ線（`show_adjacency_overlay && selected.0 != 0`）**:
     - `EdgeKind::Land`: 緑実線（例 `Color32::from_rgb(34, 175, 75)`, 幅 `2.0`）
     - `EdgeKind::Strait`: シアン破線（例 `Color32::from_rgb(0, 188, 228)`, 幅 `2.2`, `dash_length = 7.0`, `gap_length = 5.0`）
     - `EdgeKind::Canal`: アンバー破線（例 `Color32::from_rgb(230, 155, 20)`, 幅 `2.2`, 破線）
   - **経路ライン（`active_path` 保持中）**:
     - 外枠ハロー線（濃紺/黒半透明 幅 `5.0`）＋ 内側メイン折れ線（鮮やかなゴールド/オレンジ `Color32::from_rgb(255, 196, 25)`, 幅 `3.0`）の2重ストロークで全マップモード上の視認性を確保。
     - 始点マーカー: 緑塗り円＋白縁取り（半径 `5.5`）、終点マーカー: 赤塗り円＋白縁取り（半径 `6.5`）、中間経由点: 小円ドット（半径 `2.8`）。

---

## 4. 指示書の曖昧点・リスクと推奨判断

| # | 論点・曖昧点 | リスク / 背景 | 推奨判断（本設計での採用方針） |
| :- | :--- | :--- | :--- |
| 1 | **`TickUnit::Day` 時の境界イベントと複数ティック一括進行** | デフォルトは `Hour` だが `Day` モード時に `DayChanged` / `MonthChanged` をどう出すか、また `AdvanceTicks(72)` のように複数日を一度に跨いだ場合にイベントが欠落しないか。 | `total_days()` の増分 `(old_days + 1)..=new_days` を走査して `DayChanged`（`day == 1` なら直後に `MonthChanged`）を時系列順にすべて発行し、最後に `TickAdvanced { tick }` を1件発行する。これにより `Hour` / `Day` 両モードおよび任意のステップ幅 `n` でイベント数と順序が決定論的に一致する。 |
| 2 | **カレンダーにおける「うるう年」の扱い** | デフォルト開始年 `1936` はグレゴリオ暦ではうるう年（366日）だが、HoI4 / EU4 等の GSG は年間ティック数を不変（`365日 = 8,760時間`）にするため固定365日暦（2月=28日固定）を採用している。 | **固定365日暦（うるう年なし、各月 `[31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]`）** を推奨する（`1936-01-01 00:00`・`Hour`・`1..=5` 速・`hoi4_mod` と整合し、年周期テストが開始年に依存しないため）。変換は `GameClock::days_to_ymd` 1関数に隔離し、グレゴリオ暦が望ましい場合も数行で切替可能とする。 |
| 3 | **`ProvinceId(0)`（海域）の扱い** | `World.provinces[0]` は海域予約エントリとして実在するため、境界チェックを `id < provinces.len()` だけにすると海域が有効プロヴィンス扱いされる危険がある。 | ① `id_grid` 走査ではピクセル値 `0` を完全スキップ。② `neighbors(ProvinceId(0))` はパニックせず `&[]` を返す。③ `adjacencies.json` の `from: 0` / `to: 0` は `LoadError::UnknownAdjacencyProvince` で拒否。④ `Pathfinder::find_path` は `start == 0` / `goal == 0` で `None`。⑤ コンソール `adj 0` / `path 0 1` は既存 `info 0` と同じく `ParseError::UnknownProvince(ProvinceId(0))` とする。 |
| 4 | **日本地図アセットと海峡サンプルの整合性（実データ検証結果）** | 指示書のサンプル ID が `assets/data/provinces.json` や `japan_provinces.png` の実ピクセル配置と食い違っていると `path 1 47` が到達しないリスク。 | **実データで完全検証済み**: `provinces.json` は JIS コード順（`1`=北海道, `2`=青森県, `28`=兵庫県, `33`=岡山県, `34`=広島県, `35`=山口県, `36`=徳島県, `37`=香川県, `38`=愛媛県, `40`=福岡県, `46`=鹿児島県, `47`=沖縄県）で指示書と100%一致。さらに `japan_provinces.png`（2048×2048）の4近傍ピクセル走査を実施し、陸路連結成分が **ちょうど5成分**（北海道 `{1}`、本州 `{2..=35}`、四国 `{36..=39}`、九州 `{40..=46}`、沖縄 `{47}`）に分かれ、6海峡ペアがいずれも既存陸路と重複せず（`already_land = false`）、追加後に **全47都道府県が単一連結成分** となることを確認した。`local_maps/hoi4_mod`（5632×2304, 10,197プロヴィンス, `wrap_x=true`）でも端跨ぎ隣接ペア `(9906, 9996)` の存在を確認済み。 |
| 5 | **`path ... [same_owner]` の判定対象（`owner` vs `controller`）と `setcontroller` 連動** | 引数名は `same_owner` だが、DoD #3 に「`setcontroller` 後の `path` 表示が画面上で正しく動作すること」とある。`State.owner` のみを見ると `setcontroller`（`Province.controller` のみ変更）が経路探索に一切影響しない矛盾が生じる。 | `same_owner` フィルタは **実効支配国（`Province.controller`）が始点と一致すること**（`world.province(p).is_some_and(| q | q.controller == start_controller)`）で判定する。未占領時は `controller == owner` のため所有国判定と同値であり、かつ `setcontroller` による占領・分断・回廊確保が即座に反映される。さらに `ActivePathOverlay` 保持中に領土変更コマンド（`SetController` / `SetOwner` / `Annex` / `ReloadData`）が実行された際は、同一条件で経路を自動再計算して画面表示も即時同期する。 |
| 6 | **`adjacencies.json` で `cost_multiplier < 1.0` が指定された場合の A* 許容性** | 将来 `canal` 等に `0.5` 倍コストを設定した場合、ヒューリスティックが `1.0` 倍距離のままだと過大評価になり最短経路保証が崩れる。 | `AdjacencyGraph` に `min_cost_multiplier = min(1.0, min_e multiplier)` を保持し、`heuristic` に乗じることで任意の正の係数 `> 0.0` に対して許容性・一貫性を維持する。 |

---

## 5. 実装フェーズ分割と並列実装担当分割案

### 5.1 依存順の実装フェーズ分割

#### Phase 1: `GameClock` と時間系コマンド基盤（`gsg-core`）
- **作業内容**: `clock.rs` 新規作成、`types.rs` / `world.rs` / `command.rs` / `loader.rs`（`reload` 時の `clock` 引き継ぎ）への組み込み。
- **完了条件**: `gsg-core` が `eframe`/`wgpu` 非依存のままビルド・既存テスト全通過し、決定論的時間進行が `Command` 経由で動作する。
- **追加テスト**:
  - `clock::tests::default_starts_at_1936_01_01_00_00_paused_speed3`
  - `clock::tests::advance_hours_emits_day_and_month_events_at_exact_boundaries`（23h→イベントなし、24h→`DayChanged`、744h→`DayChanged` + `MonthChanged(1936, 2)`、8760h→翌年 `1937-01-01`）
  - `clock::tests::tick_unit_day_emits_day_every_tick_and_month_on_first`
  - `clock::tests::set_speed_validates_1_to_5_and_pause_commands_emit_events`

#### Phase 2: CSR 隣接グラフ自動構築・`adjacencies.json`・Staging ロールバック（`gsg-core` + `assets/`）
- **作業内容**: `adjacency.rs` 新規作成、`assets/data/adjacencies.json`（日本6海峡）作成、`loader.rs` での任意読み込みと `AdjacencyGraph::build` 呼び出し。
- **完了条件**: 実アセット読み込み時に陸路＋6海峡の CSR と UV 重心が構築され、不正 `adjacencies.json` での `reload` が完全ロールバックする。
- **追加テスト**:
  - `adjacency::tests::builds_land_csr_from_grid_and_ignores_sea_zero`
  - `adjacency::tests::wrap_x_connects_seam_and_unwraps_dateline_centroid`（`x=0` と `x=W-1` に跨る単一プロヴィンスの重心が `u=0.5` に飛ばず端付近になること、および端跨ぎ隣接エッジが生成されること）
  - `adjacency::tests::missing_adjacencies_file_loads_land_only`
  - `adjacency::tests::rejects_zero_or_unknown_province_id_and_rolls_back_on_reload`

#### Phase 3: 世代カウンタ式ゼロアロケーション A* `Pathfinder`（`gsg-core`）
- **作業内容**: `pathfind.rs` 新規作成、`lib.rs` エクスポート整備。
- **完了条件**: 連続探索でワークスペースを再利用し、1万プロヴィンス合成グリッドおよび実日本マップで高速・正確に最短経路を返す。
- **追加テスト**:
  - `pathfind::tests::finds_shortest_path_and_reuses_workspace_across_generations`
  - `pathfind::tests::generation_counter_wraparound_at_u32_max_resets_safely`（`generation = u32::MAX - 1` からの探索テスト）
  - `pathfind::tests::can_enter_closure_filters_blocked_provinces_and_sea`
  - `pathfind::tests::synthetic_10000_provinces_csr_build_and_astar_completes_fast`（`100×100 = 10,000` プロヴィンス合成グリッドでの CSR 構築＋対角 A* 完走テスト）
  - `integration_tests::japan_straits_enable_hokkaido_to_okinawa_and_rollback_on_bad_adj`（海峡なし時は `1 -> 47` が `None`、海峡あり時は `1 -> 2 -> ... -> 35 -> 40 -> ... -> 46 -> 47` 等で到達、`same_owner` フィルタと `setcontroller` 連動検証）

#### Phase 4: コンソールコマンド拡張・Tab 補完（`gsg-core`）
- **作業内容**: `console_parser.rs` に `pause`, `speed`, `tick`, `adj`, `path`, `path clear` のパース・補完・ヘルプを追加。既存の補完完全一致テスト2箇所を更新。
- **完了条件**: 新旧全13コマンドのパース・エラー検証・Tab 補完テストがパスする。
- **追加テスト**:
  - `console_parser::tests::parses_clock_adj_and_path_commands`
  - `console_parser::tests::rejects_invalid_speed_tick_adj_and_path_args`
  - `integration_tests` のオートコンプリート検証拡張（`speed 1..5`, `adj 1..47`, `path clear` / `path <from> <to> same_owner`）

#### Phase 5: `gsg-app` 時間駆動・HUD・ショートカット・オーバーレイ描画
- **作業内容**: `camera.rs`（`uv_to_screen` 公開・`wrap_x` 線分投影＆矩形クリップ）、`ui/hud.rs`（`selection_panel` 右下移動、上部バー日時・速度・隣接線トグル、オーバーレイ描画）、`ui/mod.rs`（`adj` 行整形）、`ui/console.rs`（`Adj` / `Path` 実行連携）、`main.rs`（`dt` アキュムレータ、`request_repaint`、`Space`/`+`/`-` ショートカット）。
- **完了条件**: `cargo test --workspace` および `cargo clippy --workspace --all-targets` が警告ゼロでパスし、日本地図 GUI 上で全操作・描画が正しく機能する。
- **追加テスト**:
  - `camera::tests::wrap_x_shortest_segment_crosses_seam_instead_of_long_way`
  - `camera::tests::segment_clipping_stays_inside_viewport_rect`
  - `tests::shortcuts_space_plus_minus_respect_console_focus`（コンソール非フォーカス時は `Space`/`+`/`-` が動作し、コンソール入力フォーカス中は無視されることをヘッドレス `egui::Context` で検証）
  - `tests::dt_accumulator_caps_max_ticks_per_frame`

---

### 5.2 複数エージェントによる並列実装の担当分割案（ファイル衝突ゼロ構成）

同一ファイルを複数エージェントが同時に編集しないよう、**2ウェーブ構成（各ウェーブ内の担当ファイル集合が完全互いに素）** で分割する。

```text
[Wave 1: 独立基盤の3並列実装（ファイル重複 0）]
 ├── Agent A (Core アルゴリズム単体)
 │    担当: crates/gsg-core/src/clock.rs (新規)
 │          crates/gsg-core/src/adjacency.rs (新規)
 │          crates/gsg-core/src/pathfind.rs (新規)
 │          assets/data/adjacencies.json (新規)
 │    ※ 既存の ProvinceId のみを参照して単体実装（必要なエラー型は Wave 1 の Agent B と事前合意したバリアント名を使用）
 │
 ├── Agent B (Core 型定義拡張)
 │    担当: crates/gsg-core/src/types.rs
 │    ※ WorldEvent / LoadError / CommandError / ParseError の追加バリアントのみを実装
 │
 └── Agent C (App カメラ投影・線分クリップ幾何)
      担当: crates/gsg-app/src/camera.rs
      ※ uv_to_screen の公開化、wrap_x 最短側線分投影、Liang-Barsky 矩形クリップと単体テストを実装（新 gsg-core API に非依存）

[Wave 1.5: Core 結合配線（単一エージェント・短時間）]
 └── Agent A (または統合担当)
      担当: crates/gsg-core/src/lib.rs
            crates/gsg-core/src/world.rs
            crates/gsg-core/src/loader.rs
            crates/gsg-core/src/command.rs
            crates/gsg-core/src/console_parser.rs
      ※ Wave 1 の成果物を World / Command / Loader / Parser に配線し `cargo test -p gsg-core --lib` をグリーンにする

[Wave 2: 結合テストと App UI 統合の2並列実装（ファイル重複 0）]
 ├── Agent D (Core 外部結合テスト・1万プロヴィンス検証)
 │    担当: crates/gsg-core/tests/integration_tests.rs
 │          crates/gsg-core/src/test_support.rs
 │
 └── Agent E (App HUD・コンソール・時間駆動・オーバーレイ描画)
      担当: crates/gsg-app/src/main.rs
            crates/gsg-app/src/ui/mod.rs
            crates/gsg-app/src/ui/hud.rs
            crates/gsg-app/src/ui/console.rs
```

---

## 6. Definition of Done（完了条件）との対応表

| DoD 項目 | 対応する設計箇所 | 検証手段（自動テスト / 動作確認） |
| :--- | :--- | :--- |
| **0. 基本制約**: `gsg-core` の UI/GPU 非依存維持、`Command` → `WorldEvent` 経由の状態変更、`reload` Staging 方式、`selection_panel` の `RIGHT_BOTTOM` `[-12.0, -12.0]` 移動 | §1.1, §2.1, §2.2, §3.4（`crates/gsg-core/Cargo.toml` 変更なし、`hud.rs:139` アンカー変更） | `cargo tree -p gsg-core` で UI/GPU クレート非依存確認、UI 目視確認 |
| **1-a. `GameClock` の日時進行・日/月境界イベント発火テスト** | §2.1（`clock.rs`, `command.rs` の `AdvanceTicks` 日次走査） | Phase 1 単体テスト（`Hour` / `Day` 両対応、日跨ぎ・月跨ぎ・年跨ぎ検証） |
| **1-b. `id_grid` からの陸路隣接自動生成および `wrap_x` 境界を跨ぐ隣接テスト** | §2.2（`adjacency.rs` の1パス走査、`x=W-1`↔`x=0` 折り返し、アンラップ重心） | Phase 2 単体テスト（通常グリッド＋`wrap_x` 端跨ぎ隣接＆端跨ぎ重心テスト） |
| **1-c. `adjacencies.json` 海峡接続（未接続時到達不可、接続時 本州↔北海道・沖縄到達）および不正 ID 時の `reload` ロールバックテスト** | §2.2, §4-#4（`assets/data/adjacencies.json` 6海峡、`loader.rs` の `reload_from_dir` Staging 方式） | Phase 2 単体テスト ＋ Phase 3 `integration_tests.rs`（一時アセットから `adjacencies.json` 削除→到達不可、配置→`1↔47` 到達、不正 ID 追記後 `reload`→エラー＆旧 `World` 完全維持） |
| **1-d. `Pathfinder` の複数回連続探索（世代カウンタ再利用）、`same_owner` フィルタ、1万プロヴィンス合成グリッドでの CSR 構築＆A* 完走テスト** | §2.2, §2.3, §4-#5（2値世代カウンタ、`u32::MAX` 折り返し、`controller` 基準フィルタ） | Phase 3 単体テスト（連続探索・`u32::MAX` 境界・`100×100` 合成1万プロヴィンス CSR＋A* テスト）＋ `integration_tests.rs` |
| **2. `cargo clippy --workspace --all-targets` が警告ゼロ** | 全モジュール（未使用変数・型変換・ドキュメントリンクを含む） | `cargo clippy --workspace --all-targets -- -D warnings` |
| **3. 日本地図での `Space`・速度変更、`adj`、`path 1 47` と `setcontroller` 後の `path` 表示の画面動作** | §3.1〜§3.5, §4-#5（`dt` アキュムレータ、JIS/US 対応ショートカット、`wrap_x` 対応クリップ描画、領土変更時の保持経路自動再計算） | ヘッドレス UI テスト（ショートカット＆フォーカス競合）＋ `cargo run -p gsg-app` での実画面ウォークスルー |
