//! M5c Step 1: 地図上の国名ラベル。
//!
//! 1 行ルール: 「各陣営の最大連結支配領域に、領土の大きさと向きに沿った国名を 1 つだけ地図層へ印字する」。
//!
//! - 基準は実効支配 (`top_realm(controller)`、無主なら所有国)。1 陣営 1 ラベルで、最大の 4 連結成分だけに置く
//!   (離島・小さな飛び地には出さない)。縮小格子で 4 セル未満の陣営には出さない。
//! - 位置は成分の距離変換の極大付近 (必ず領土の中)。傾きは主軸の向きと細長さから `±32°` まで、`8°` 未満は水平。
//! - 大きさは面積に比例させ、傾けた向きの弦の長さで緩く上限をかける (`docs/mockups/m5c/m5c_design_spec.md` 1.5 節)。
//! - 部隊のカウンターと ★ 首都・大都市のマーカーはいつも県の表示アンカーの上に出る。そこで中心の候補を数個試し、
//!   文字の箱に入るアンカー (要所のある県は重く数える) と、箱が領土からはみ出す割合が最も小さい候補を選ぶ。
//!   部隊が動くたびには動かさない (領土が変わったときだけ計算し直す)。
//!
//! すべて `gsg-app` の描画用で、`World` の状態・`state_hash`・セーブには触れない。浮動小数は表示位置にだけ使う。

use std::cell::RefCell;
use std::sync::Arc;

use eframe::egui::{self, Color32, Painter, Pos2};
use gsg_core::{ProvinceKind, RealmId, World};

use super::anchors::{self, DistanceField};
use super::hud::OverlayView;
use super::{landmarks, theme};

/// 縮小格子の長辺の上限 (セル)。
const GRID_MAX: usize = 256;
/// この数より小さい成分 (縮小セル) にはラベルを出さない。
const MIN_CELLS: usize = 4;
/// 傾きの上限 (度)。
const MAX_TILT_DEG: f64 = 32.0;
/// これ未満の傾きは水平にする (度)。
const SNAP_TILT_DEG: f64 = 8.0;
/// 字間 (文字の大きさに対する割合)。
pub const TRACKING: f32 = 0.12;
/// 画面上の最小の文字の大きさ (px)。これ未満なら出さない。
pub const MIN_PX: f32 = 12.0;
/// 通常レイアウトの最大の文字の大きさ (px)。
pub const MAX_PX: f32 = 48.0;
/// 圧縮レイアウト (`844×390` など) の最大の文字の大きさ (px)。
pub const MAX_PX_COMPACT: f32 = 28.0;
/// この拡大率までは不透明。
pub const FADE_START_ZOOM: f32 = 2.2;
/// この拡大率で消える (以上は描かない)。
pub const FADE_END_ZOOM: f32 = 4.2;

/// 地図に印字する国名 1 つ。
#[derive(Clone, Debug, PartialEq)]
pub struct CountryLabel {
    pub realm: RealmId,
    pub name: String,
    /// 文字列の中心 (正規化 UV)。
    pub center_uv: [f32; 2],
    /// 時計回りの回転 (ラジアン。画面の y は下向き)。
    pub angle_rad: f32,
    /// 文字の高さ (V 方向の UV)。
    pub uv_height: f32,
}

thread_local! {
    /// 直近の領土に対するラベル (GUI は 1 スレッドで描く)。キーは地図と陣営ごとの支配のハッシュ。
    static CACHE: RefCell<Option<(u64, Arc<Vec<CountryLabel>>)>> = const { RefCell::new(None) };
}

/// 県 (添字) ごとの、ラベルの基準にする最上位陣営 (陸の県だけ。海・無主は 0)。
fn holder_table(world: &World) -> Vec<RealmId> {
    let mut table = vec![RealmId(0); world.provinces.len()];
    for p in world.provinces.iter().filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land) {
        let holder = p.controller.unwrap_or_else(|| world.province_owner(p.id));
        if let Some(slot) = table.get_mut(usize::from(p.id.0)) {
            *slot = if holder.0 == 0 { RealmId(0) } else { world.top_realm(holder) };
        }
    }
    table
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *h ^= u64::from(b);
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

/// キャッシュのキー: 地図 (`asset_data_hash`)・県ごとの支配陣営・その陣営の名前。
fn cache_key(world: &World, table: &[RealmId]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    fnv(&mut h, &world.asset_data_hash().to_le_bytes());
    fnv(&mut h, &[u8::from(world.wrap_x), u8::from(world.wrap_y)]);
    for r in table {
        fnv(&mut h, &r.0.to_le_bytes());
    }
    let mut seen: Vec<RealmId> = table.iter().copied().filter(|r| r.0 != 0).collect();
    seen.sort_unstable();
    seen.dedup();
    for r in seen {
        if let Some(realm) = world.realm(r) {
            fnv(&mut h, realm.name.as_bytes());
            fnv(&mut h, &[0]);
        }
    }
    h
}

/// 現在の領土に対する国名ラベル。領土 (支配陣営) か名前が変わったときだけ計算し直す。
pub fn country_labels(world: &World) -> Arc<Vec<CountryLabel>> {
    let table = holder_table(world);
    let key = cache_key(world, &table);
    CACHE.with(|c| {
        if let Some((k, labels)) = c.borrow().as_ref() {
            if *k == key {
                return labels.clone();
            }
        }
        let labels = Arc::new(compute_with(world, &table));
        *c.borrow_mut() = Some((key, labels.clone()));
        labels
    })
}

/// 国名ラベルを求める (キャッシュしない)。並びは `RealmId` の昇順。
#[cfg(test)]
pub fn compute(world: &World) -> Vec<CountryLabel> {
    compute_with(world, &holder_table(world))
}

/// 文字幅の合計 (全角 = 1.0、ASCII = 0.62、字間 `0.12` を含む。文字の高さに対する倍率)。
pub fn em_width(name: &str) -> f64 {
    let n = name.chars().count();
    let glyphs: f64 = name.chars().map(|c| if c.is_ascii() { 0.62 } else { 1.0 }).sum();
    glyphs + f64::from(TRACKING) * n.saturating_sub(1) as f64
}

/// 主軸の角度 `theta` (ラジアン、`(-90°, 90°]`) と固有値比から傾き (ラジアン) を求める。
pub fn tilt_from_axis(theta: f64, eigen_ratio: f64) -> f64 {
    let elong = ((eigen_ratio - 1.35) / 1.5).clamp(0.0, 1.0);
    let raw = MAX_TILT_DEG * (2.0 * theta).sin() * elong;
    if raw.abs() < SNAP_TILT_DEG {
        0.0
    } else {
        raw.to_radians()
    }
}

/// 縮小格子 (`step` 画素ごと) の、セルごとの支配陣営。
struct Grid {
    gw: usize,
    gh: usize,
    step: usize,
    cells: Vec<u16>,
    wrap_x: bool,
    wrap_y: bool,
}

impl Grid {
    fn build(world: &World, table: &[RealmId]) -> Option<Self> {
        let (w, h) = (world.map_width as usize, world.map_height as usize);
        if w == 0 || h == 0 || world.id_grid.len() != w * h {
            return None;
        }
        let step = (w.max(h) / GRID_MAX).max(1);
        let (gw, gh) = (w.div_ceil(step), h.div_ceil(step));
        let mut cells = vec![0u16; gw * gh];
        for cy in 0..gh {
            let py = (cy * step + step / 2).min(h - 1);
            for cx in 0..gw {
                let px = (cx * step + step / 2).min(w - 1);
                let pid = world.id_grid[py * w + px];
                cells[cy * gw + cx] = table.get(usize::from(pid)).map_or(0, |r| r.0);
            }
        }
        Some(Self { gw, gh, step, cells, wrap_x: world.wrap_x, wrap_y: world.wrap_y })
    }

    fn neighbors(&self, i: usize) -> [Option<usize>; 4] {
        let (w, h) = (self.gw, self.gh);
        let (x, y) = (i % w, i / w);
        [
            if x > 0 { Some(i - 1) } else if self.wrap_x && w > 1 { Some(i + w - 1) } else { None },
            if x + 1 < w { Some(i + 1) } else if self.wrap_x && w > 1 { Some(i + 1 - w) } else { None },
            if y > 0 { Some(i - w) } else if self.wrap_y && h > 1 { Some(i + w * (h - 1)) } else { None },
            if y + 1 < h { Some(i + w) } else if self.wrap_y && h > 1 { Some(i - w * (h - 1)) } else { None },
        ]
    }

    /// 周期のある軸で `d` を `[-size/2, size/2)` へ畳む。
    fn wrap_delta(&self, d: f64, size: usize, wrap: bool) -> f64 {
        if wrap {
            let s = size as f64;
            (d + s * 0.5).rem_euclid(s) - s * 0.5
        } else {
            d
        }
    }
}

/// 1 陣営の最大成分 (相対座標) と、その周りの計算に要るもの。
struct Component {
    seed: (usize, usize),
    pixels: Vec<(i32, i32)>,
    field: DistanceField,
}

impl Component {
    fn inside(&self, x: f64, y: f64) -> bool {
        self.field.at(x.round() as i32, y.round() as i32) > 0
    }
}

/// 陣営ごとの最大の 4 連結成分を集める (画素数が最大。同数なら走査順で先のもの)。
fn largest_components(grid: &Grid) -> Vec<(u16, Component)> {
    let n_realms = grid.cells.iter().copied().max().map_or(0, usize::from) + 1;
    let mut seen = vec![false; grid.cells.len()];
    let mut best: Vec<(usize, usize)> = vec![(0, 0); n_realms];
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..grid.cells.len() {
        let r = grid.cells[start];
        if r == 0 || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut count = 0usize;
        while let Some(i) = stack.pop() {
            count += 1;
            for j in grid.neighbors(i).into_iter().flatten() {
                if !seen[j] && grid.cells[j] == r {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        let b = &mut best[usize::from(r)];
        if count > b.0 {
            *b = (count, start);
        }
    }

    seen.fill(false);
    let mut out = Vec::new();
    let mut stack: Vec<(usize, i32, i32)> = Vec::new();
    for (r, &(count, seed)) in best.iter().enumerate().skip(1) {
        if count < MIN_CELLS {
            continue;
        }
        let mut pixels = Vec::with_capacity(count);
        seen[seed] = true;
        stack.push((seed, 0, 0));
        while let Some((i, dx, dy)) = stack.pop() {
            pixels.push((dx, dy));
            for (j, (sx, sy)) in grid.neighbors(i).into_iter().zip([(-1, 0), (1, 0), (0, -1), (0, 1)]) {
                if let Some(j) = j {
                    if !seen[j] && usize::from(grid.cells[j]) == r {
                        seen[j] = true;
                        stack.push((j, dx + sx, dy + sy));
                    }
                }
            }
        }
        let field = DistanceField::new(&pixels);
        out.push((r as u16, Component { seed: (seed % grid.gw, seed / grid.gw), pixels, field }));
    }
    out
}

/// 全体表示 (拡大率 1) のときの地図の高さの目安 (論理 px)。部隊のカウンターの大きさを縮小セルに直すのに使う。
/// 拡大すると国名が大きくなってカウンターは大きくならないので、拡大率 1 がいちばん重なりやすい。
const REF_VIEW_PX: f64 = 1100.0;
/// カウンターの半幅・半高 (px。`COUNTER_W_MULTI` と `COUNTER_H` に影を足した大きさ)。
const COUNTER_HALF: (f64, f64) = (26.0, 14.0);
/// 要所のマーカーがカウンターの下に出る県で、下へ伸ばす分 (px)。
const LANDMARK_DROP: f64 = 28.0;

/// ラベルを避けさせたい矩形 (縮小セル座標の軸平行の箱): 陸の県の表示アンカーに出る部隊のカウンターと、
/// その下の要所 (★・大都市) のマーカー。部隊はどの県にも動けるので、いまの位置ではなく全県を見る。
struct Obstacle {
    x0: f64,
    x1: f64,
    y0: f64,
    y1: f64,
}

fn obstacles(world: &World, grid: &Grid) -> Vec<Obstacle> {
    let anchors = anchors::display_anchors(world);
    let (w, h) = (world.map_width as f64, world.map_height as f64);
    let s = grid.step as f64;
    let cells_per_px = grid.gh as f64 / REF_VIEW_PX;
    let (hw, hh) = (COUNTER_HALF.0 * cells_per_px, COUNTER_HALF.1 * cells_per_px);
    world
        .provinces
        .iter()
        .filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land)
        .filter_map(|p| {
            let uv = anchors.get(p.id)?;
            let (x, y) = (f64::from(uv[0]) * w / s - 0.5, f64::from(uv[1]) * h / s - 0.5);
            let drop = if landmarks::marker_icons(world, p.id).is_empty() { 0.0 } else { LANDMARK_DROP * cells_per_px };
            Some(Obstacle { x0: x - hw, x1: x + hw, y0: y - hh, y1: y + hh + drop })
        })
        .collect()
}

/// 国名ラベルを求める本体。
fn compute_with(world: &World, table: &[RealmId]) -> Vec<CountryLabel> {
    let Some(grid) = Grid::build(world, table) else {
        return Vec::new();
    };
    let obstacles = obstacles(world, &grid);
    let mut out = Vec::new();
    for (r, comp) in largest_components(&grid) {
        let realm = RealmId(r);
        let Some(name) = world.realm(realm).map(|x| x.name.clone()).filter(|n| !n.is_empty()) else {
            continue;
        };
        out.push(place(world, &grid, &comp, &obstacles, realm, name));
    }
    out
}

fn place(
    world: &World,
    grid: &Grid,
    comp: &Component,
    obstacles: &[Obstacle],
    realm: RealmId,
    name: String,
) -> CountryLabel {
    let pixels = &comp.pixels;
    let n = pixels.len() as f64;
    // 1. 内接中心 (距離が最大の 85% 以上で重心にいちばん近いセル)。
    let (px, py) = anchors::pick_core(pixels, &comp.field, 85);
    let d_max = comp.field.deepest();

    // 2. 主軸 (2 次の中心モーメント) と傾き。
    let (mx, my) = pixels.iter().fold((0.0, 0.0), |(sx, sy), &(x, y)| (sx + f64::from(x), sy + f64::from(y)));
    let (mx, my) = (mx / n, my / n);
    let (mut cxx, mut cyy, mut cxy) = (0.0, 0.0, 0.0);
    for &(x, y) in pixels {
        let (dx, dy) = (f64::from(x) - mx, f64::from(y) - my);
        cxx += dx * dx;
        cyy += dy * dy;
        cxy += dx * dy;
    }
    let (cxx, cyy, cxy) = (cxx / n, cyy / n, cxy / n);
    let theta = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let half_tr = 0.5 * (cxx + cyy);
    let disc = (0.25 * (cxx - cyy).powi(2) + cxy * cxy).sqrt();
    let (l1, l2) = (half_tr + disc, (half_tr - disc).max(1e-9));
    let angle = tilt_from_axis(theta, l1 / l2);
    let dir = (angle.cos(), angle.sin());
    let perp = (-dir.1, dir.0);

    // 3. 弦の長さ (傾けた向き。幅 1 セルの湾入だけは越える) と中心の寄せ。
    let reach = |cx: f64, cy: f64, sgn: f64| -> f64 {
        let limit = (comp.pixels.len() as f64).sqrt() * 4.0 + 8.0;
        let (mut t, mut last_in, mut gap) = (0.0, 0.0, 0.0);
        while t < limit {
            t += 0.5;
            if comp.inside(cx + sgn * t * dir.0, cy + sgn * t * dir.1) {
                last_in = t;
                gap = 0.0;
            } else {
                gap += 0.5;
                if gap > 1.0 {
                    break;
                }
            }
        }
        last_in
    };
    let (bx, by) = (f64::from(px), f64::from(py));
    let (t_pos, t_neg) = (reach(bx, by, 1.0), reach(bx, by, -1.0));
    let chord = t_pos + t_neg + 1.0;
    let shift = 0.25 * (t_pos - t_neg);
    let (sx, sy) = (bx + shift * dir.0, by + shift * dir.1);
    let (cx, cy) = if u64::from(comp.field.at(sx.round() as i32, sy.round() as i32)) * 100 >= u64::from(d_max) * 60 {
        (sx, sy)
    } else {
        (bx, by)
    };

    // 4. 大きさ (セル単位の文字の高さ)。
    let em_w = em_width(&name);
    let mut proj: Vec<f64> = pixels.iter().map(|&(x, y)| (f64::from(x) - mx) * dir.0 + (f64::from(y) - my) * dir.1).collect();
    proj.sort_by(f64::total_cmp);
    let k = proj.len();
    let span = proj[(k * 92 / 100).min(k - 1)] - proj[k * 8 / 100];
    let size_area = 0.36 * n.sqrt() / em_w.sqrt();
    let size_cap = (chord.max(span * 0.88) * 1.15) / em_w;
    let height = size_area.min(size_cap.max(size_area * 0.72));
    let width = height * em_w;

    // 5. 部隊・要所のマーカーと重なりにくい中心を候補から選ぶ (領土からはみ出す候補は捨てる)。
    let (seed_x, seed_y) = (comp.seed.0 as f64, comp.seed.1 as f64);
    let mut best = (f64::INFINITY, (cx, cy));
    for (k, j) in candidate_offsets() {
        let (ux, uy) = (cx + k * 0.12 * width * dir.0 + j * 0.6 * height * perp.0, cy + k * 0.12 * width * dir.1 + j * 0.6 * height * perp.1);
        let outside = outside_fraction(comp, (ux, uy), dir, perp, width, height);
        let is_base = k == 0.0 && j == 0.0;
        if !is_base && (outside > 0.34 || !comp.inside(ux, uy)) {
            continue;
        }
        // 障害物の箱を 3×3 点でなぞり、文字の箱 (少し広げる) に入る点の割合を足す。
        let mut covered = 0.0;
        for o in obstacles {
            let mut hits = 0;
            for a in 0..3 {
                let ox = o.x0 + (o.x1 - o.x0) * f64::from(a) / 2.0;
                for b in 0..3 {
                    let oy = o.y0 + (o.y1 - o.y0) * f64::from(b) / 2.0;
                    let dx = grid.wrap_delta(ox - (seed_x + ux), grid.gw, grid.wrap_x);
                    let dy = grid.wrap_delta(oy - (seed_y + uy), grid.gh, grid.wrap_y);
                    let u = dx * dir.0 + dy * dir.1;
                    let v = dx * perp.0 + dy * perp.1;
                    if u.abs() <= 0.5 * width + 0.15 * height && v.abs() <= 0.65 * height {
                        hits += 1;
                    }
                }
            }
            covered += f64::from(hits) / 9.0;
        }
        let score = covered + 6.0 * outside + 0.08 * (k.abs() + j.abs());
        if score < best.0 {
            best = (score, (ux, uy));
        }
    }
    let (ux, uy) = best.1;

    // 6. 縮小セル → UV。
    let (w, h) = (world.map_width as f64, world.map_height as f64);
    let s = grid.step as f64;
    let to_uv = |cell: f64, size: f64, wrap: bool| -> f32 {
        let v = (cell + 0.5) * s / size;
        let v = if wrap { v.rem_euclid(1.0) } else { v.clamp(0.0, 1.0) };
        v as f32
    };
    CountryLabel {
        realm,
        name,
        center_uv: [to_uv(seed_x + ux, w, grid.wrap_x), to_uv(seed_y + uy, h, grid.wrap_y)],
        angle_rad: angle as f32,
        uv_height: (height * s / h) as f32,
    }
}

/// 中心の候補 (主軸方向の段 `k` = -3..=3, 直交方向の段 `j` = -2..=2)。基準 (0, 0) から近い順 (同じ近さなら k, j の順)。
fn candidate_offsets() -> Vec<(f64, f64)> {
    let mut v: Vec<(i32, i32)> = (-3..=3).flat_map(|k| (-2..=2).map(move |j| (k, j))).collect();
    v.sort_by_key(|&(k, j)| (k.abs() + j.abs(), k, j));
    v.into_iter().map(|(k, j)| (f64::from(k), f64::from(j))).collect()
}

/// 文字の箱 (中心 `c`、主軸 `dir` 方向に `width`、直交方向に `height`) のうち、成分の外に出る割合 (9×3 点で見る)。
fn outside_fraction(comp: &Component, c: (f64, f64), dir: (f64, f64), perp: (f64, f64), width: f64, height: f64) -> f64 {
    let mut out = 0;
    for a in 0..9 {
        let u = (f64::from(a) / 8.0 - 0.5) * width;
        for b in 0..3 {
            let v = (f64::from(b) / 2.0 - 0.5) * height * 0.8;
            if !comp.inside(c.0 + u * dir.0 + v * perp.0, c.1 + u * dir.1 + v * perp.1) {
                out += 1;
            }
        }
    }
    f64::from(out) / 27.0
}

// ---------------------------------------------------------------------------
// 描画
// ---------------------------------------------------------------------------

/// 拡大率に対する不透明度 (`2.2` まで 1、`4.2` で 0)。
pub fn zoom_opacity(zoom: f32) -> f32 {
    if zoom <= FADE_START_ZOOM {
        1.0
    } else if zoom >= FADE_END_ZOOM {
        0.0
    } else {
        1.0 - (zoom - FADE_START_ZOOM) / (FADE_END_ZOOM - FADE_START_ZOOM)
    }
}

/// 生の文字の大きさ (px) を画面の上限で切る。最小 (`12 px`) 未満なら出さない (`None`)。
pub fn clamp_px(raw_px: f32, max_px: f32) -> Option<f32> {
    (raw_px >= MIN_PX).then(|| raw_px.min(max_px))
}

/// ハローの半径 (`clamp(round(px * 0.075), 1, 3)`)。
pub fn halo_radius(px: f32) -> f32 {
    (px * 0.075).round().clamp(1.0, 3.0)
}

/// 画面に描く国名 1 つ (1 周期コピー)。
#[derive(Clone, Debug, PartialEq)]
pub struct LabelPlacement {
    pub realm: RealmId,
    pub name: String,
    pub center: Pos2,
    pub angle: f32,
    pub px: f32,
    pub opacity: f32,
}

/// 画面に描く国名の一覧 (国家モードでのみ呼ぶ)。拡大しすぎ・小さすぎのものは含めない。
pub fn build_label_placements(view: &OverlayView<'_>, world: &World, compact: bool) -> Vec<LabelPlacement> {
    let opacity = zoom_opacity(view.camera.zoom);
    if opacity <= 0.0 {
        return Vec::new();
    }
    let max_px = if compact { MAX_PX_COMPACT } else { MAX_PX };
    let uvpp = view.camera.uv_per_point(view.rect.size(), view.map_size);
    let labels = country_labels(world);
    let mut out = Vec::new();
    for l in labels.iter() {
        let Some(px) = clamp_px(l.uv_height / uvpp[1].max(f32::EPSILON), max_px) else {
            continue;
        };
        for center in view.camera.project_uv_point(l.center_uv, view.rect, view.map_size) {
            out.push(LabelPlacement { realm: l.realm, name: l.name.clone(), center, angle: l.angle_rad, px, opacity });
        }
    }
    out
}

/// 字間つきの 1 行の国名の `Galley`。
pub fn label_galley(painter: &Painter, name: &str, px: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        name,
        0.0,
        egui::TextFormat {
            font_id: theme::map_label_font(px),
            extra_letter_spacing: px * TRACKING,
            color: theme::MAP_LABEL_INK,
            ..Default::default()
        },
    );
    painter.layout_job(job)
}

/// 国名を 1 つ描く (中心回転、白いハロー → 暗いインク)。
pub fn paint_label(painter: &Painter, name: &str, center: Pos2, angle: f32, px: f32, opacity: f32) {
    let galley = label_galley(painter, name, px);
    // 字間は最後の字の後ろにも付くので、その分だけ見た目の中心を補う。
    let size = galley.rect.size() - egui::vec2(px * TRACKING, 0.0);
    let r = halo_radius(px);
    let d = r * std::f32::consts::FRAC_1_SQRT_2;
    let offsets = [(r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r), (d, d), (d, -d), (-d, d), (-d, -d)];
    let shape = |pos: Pos2, color: Color32| {
        egui::epaint::TextShape::new(pos, galley.clone(), color)
            .with_override_text_color(color)
            .with_opacity_factor(opacity)
            .with_angle(angle)
    };
    // 回転は文字列の左上を軸にするので、中心が `center` に来るよう左上を回して置く。
    let rot = egui::emath::Rot2::from_angle(angle);
    let top_left = center - rot * (size * 0.5);
    for (dx, dy) in offsets {
        painter.add(shape(top_left + egui::vec2(dx, dy), theme::MAP_LABEL_HALO));
    }
    painter.add(shape(top_left, theme::MAP_LABEL_INK));
}

/// 国名ラベルを描く。描いた数を返す。
pub fn draw_country_labels(painter: &Painter, placements: &[LabelPlacement]) -> usize {
    for p in placements {
        paint_label(painter, &p.name, p.center, p.angle, p.px, p.opacity);
    }
    placements.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn load(dir: &str) -> World {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(dir);
        gsg_core::load_from_dir(&root).unwrap_or_else(|e| panic!("{dir} を読み込めること: {e}"))
    }

    fn realm_by_tag(world: &World, tag: &str) -> RealmId {
        world.realms.iter().find(|r| r.tag == tag).unwrap_or_else(|| panic!("{tag} があること")).id
    }

    fn holder_at(world: &World, uv: [f32; 2]) -> RealmId {
        let pid = world.pick_province_uv(uv[0], uv[1]);
        holder_table(world).get(usize::from(pid.0)).copied().unwrap_or(RealmId(0))
    }

    /// 文字の箱を 9×3 点でなぞり、陣営の支配する陸の上にある点の割合。
    fn box_on_own_land(world: &World, l: &CountryLabel) -> f64 {
        let (w, h) = (world.map_width as f32, world.map_height as f32);
        let hh = l.uv_height * h; // 画素
        let ww = hh * em_width(&l.name) as f32;
        let (c, s) = (l.angle_rad.cos(), l.angle_rad.sin());
        let mut ok = 0;
        for a in 0..9 {
            let u = (a as f32 / 8.0 - 0.5) * ww;
            for b in 0..3 {
                let v = (b as f32 / 2.0 - 0.5) * hh * 0.8;
                let x = l.center_uv[0] * w + u * c - v * s;
                let y = l.center_uv[1] * h + u * s + v * c;
                if holder_at(world, [x / w, y / h]) == l.realm {
                    ok += 1;
                }
            }
        }
        f64::from(ok) / 27.0
    }

    #[test]
    fn every_faction_gets_one_label_on_its_own_land_at_start() {
        for dir in ["assets/prototype", "assets", "assets/examples/fictional_continent"] {
            let world = load(dir);
            let labels = compute(&world);
            let mut realms: Vec<RealmId> = labels.iter().map(|l| l.realm).collect();
            realms.dedup();
            assert_eq!(realms.len(), labels.len(), "{dir}: 1 陣営 1 ラベル");
            assert!(!labels.is_empty(), "{dir}: ラベルがある");
            for l in labels.iter() {
                assert_eq!(holder_at(&world, l.center_uv), l.realm, "{dir} {}: 中心は自陣営の支配する陸の上", l.name);
                let on = box_on_own_land(&world, l);
                assert!(on >= 0.6, "{dir} {}: 文字の箱の {:.0}% が自領の上", l.name, on * 100.0);
                assert!(l.angle_rad.abs() <= 32.0_f32.to_radians() + 1e-4, "{}: 傾きは ±32° 以内", l.name);
                assert!(l.angle_rad == 0.0 || l.angle_rad.abs() >= 8.0_f32.to_radians() - 1e-4, "{}: 8° 未満は水平", l.name);
                assert!(l.uv_height > 0.0 && l.uv_height < 0.5, "{}: 大きさ {}", l.name, l.uv_height);
            }
        }
    }

    #[test]
    fn prototype_labels_follow_the_islands() {
        let world = load("assets/prototype");
        let labels = compute(&world);
        let by = |tag: &str| labels.iter().find(|l| l.realm == realm_by_tag(&world, tag)).unwrap_or_else(|| panic!("{tag}"));
        // 東日本 (本州北部の斜めの軸) は右上がりに傾く。九州は縦長でも水平に戻る。
        assert!(by("EJP").angle_rad < -8.0_f32.to_radians(), "EJP は右上がり ({}°)", by("EJP").angle_rad.to_degrees());
        assert_eq!(by("KYU").angle_rad, 0.0, "九州は水平");
        // 大きい陣営ほど文字が大きい (面積比例が基本)。
        assert!(by("EJP").uv_height > by("KYU").uv_height);
    }

    #[test]
    fn a_split_realm_is_labelled_once_on_its_largest_part_and_tiny_realms_get_none() {
        let mut world = load("assets/prototype");
        let ejp = realm_by_tag(&world, "EJP");
        let kyu = realm_by_tag(&world, "KYU");
        // 九州の陣営が北海道を占領した: 九州本土と北海道の 2 つの成分。大きい方 (北海道) にだけ出る。
        let hokkaido: Vec<usize> = world
            .provinces
            .iter()
            .enumerate()
            .filter(|(_, p)| p.name.contains("北海道") || p.name.contains("道北") || p.name.contains("道東") || p.name.contains("道南") || p.name.contains("道央"))
            .map(|(i, _)| i)
            .collect();
        assert!(!hokkaido.is_empty(), "北海道の県がある");
        for &i in &hokkaido {
            world.provinces[i].controller = Some(kyu);
        }
        let labels = compute(&world);
        let kyu_labels: Vec<_> = labels.iter().filter(|l| l.realm == kyu).collect();
        assert_eq!(kyu_labels.len(), 1, "九州の陣営は 1 ラベル");
        let pid = world.pick_province_uv(kyu_labels[0].center_uv[0], kyu_labels[0].center_uv[1]);
        assert!(hokkaido.contains(&usize::from(pid.0)), "大きい方の成分 (北海道) に出る");
        assert!(labels.iter().any(|l| l.realm == ejp), "東日本は本州に残る");

        // 1 県だけを持つ陣営は縮小格子で 4 セル以上あるので出るが、全土を失えば出ない。
        for p in world.provinces.iter_mut() {
            if p.controller == Some(kyu) {
                p.controller = Some(ejp);
            }
        }
        assert!(compute(&world).iter().all(|l| l.realm != kyu), "支配地の無い陣営は出ない");
    }

    #[test]
    fn labels_are_deterministic_and_cached_until_territory_changes() {
        let mut world = load("assets/prototype");
        assert_eq!(compute(&world), compute(&world));
        let a = country_labels(&world);
        let b = country_labels(&world);
        assert!(Arc::ptr_eq(&a, &b), "領土が同じなら計算し直さない");
        let kyu = realm_by_tag(&world, "KYU");
        let first_other = world
            .provinces
            .iter()
            .position(|p| p.kind == ProvinceKind::Land && p.id.0 != 0 && p.controller.is_some_and(|c| c != kyu))
            .unwrap();
        world.provinces[first_other].controller = Some(kyu);
        let c = country_labels(&world);
        assert!(!Arc::ptr_eq(&a, &c), "支配が変わったら計算し直す");
    }

    #[test]
    fn computation_is_fast_on_the_bundled_maps() {
        for dir in ["assets/prototype", "assets"] {
            let world = load(dir);
            let _ = anchors::display_anchors(&world);
            let t = std::time::Instant::now();
            let labels = compute(&world);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            eprintln!("{dir}: ラベル {} 個, 計算 {ms:.1} ms", labels.len());
            assert!(ms < 1000.0, "{dir}: {ms} ms");
        }
    }

    #[test]
    fn tilt_rule_snaps_round_and_vertical_shapes_to_horizontal() {
        // 丸い領土 (固有値比 1) は傾けない。
        assert_eq!(tilt_from_axis(0.7, 1.0), 0.0);
        // 縦長 (主軸 ≈ 90°) は sin(2θ) ≈ 0 で水平。
        assert_eq!(tilt_from_axis(87.0_f64.to_radians(), 6.0), 0.0);
        // 斜め 45° の細長い領土は最大の 32°。符号は主軸の向きのまま。
        assert!((tilt_from_axis(45.0_f64.to_radians(), 6.0).to_degrees() - 32.0).abs() < 1e-9);
        assert!((tilt_from_axis(-45.0_f64.to_radians(), 6.0).to_degrees() + 32.0).abs() < 1e-9);
        // 8° 未満は水平。
        assert_eq!(tilt_from_axis(5.0_f64.to_radians(), 6.0), 0.0);
    }

    #[test]
    fn size_fade_and_halo_rules() {
        assert_eq!(zoom_opacity(1.0), 1.0);
        assert_eq!(zoom_opacity(2.2), 1.0);
        assert!((zoom_opacity(3.2) - 0.5).abs() < 1e-6);
        assert_eq!(zoom_opacity(4.2), 0.0);
        assert_eq!(zoom_opacity(9.0), 0.0);
        assert_eq!(clamp_px(11.9, MAX_PX), None, "12 px 未満は出さない");
        assert_eq!(clamp_px(12.0, MAX_PX), Some(12.0));
        assert_eq!(clamp_px(80.0, MAX_PX), Some(48.0));
        assert_eq!(clamp_px(80.0, MAX_PX_COMPACT), Some(28.0));
        assert_eq!(halo_radius(12.0), 1.0);
        assert_eq!(halo_radius(28.0), 2.0);
        assert_eq!(halo_radius(48.0), 3.0);
        assert!((em_width("東日本連邦") - 5.48).abs() < 1e-6);
        assert!((em_width("AB") - (1.24 + 0.12)).abs() < 1e-6);
    }
}
