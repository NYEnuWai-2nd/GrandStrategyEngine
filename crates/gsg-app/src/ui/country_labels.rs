//! M5c: 地図上の国名ラベル (HoI4 の地図の研究に基づく 2 版)。
//!
//! 1 行ルール: 「国名は自国の陸地の背骨に沿って置く。入りきらないときだけ、すぐ外の海に置く」。
//!
//! - 基準は実効支配 (`top_realm(controller)`、無主なら所有国)。1 陣営 1 ラベル。大きい順に 3 つまでの陸の塊を候補にし、
//!   ふつうは最大の塊に置く (DANIA がグリーンランドに出るのと同じ)。
//! - **背骨**: 塊の主軸 (2 次モーメント) を横切る帯ごとに陸の幅と中点を測り、幅の 2 乗で重みを付けた 2 次曲線で
//!   なぞる。曲がりは弦の 12% (サジッタ) まで。細長くない塊 (主軸の長さ比 1.25 未満) は水平。
//! - **向き**: 横書きは背骨の接線に沿って 1 字ずつ回す (±60° まで)。軸が垂直から 35° 以内なら、
//!   漢字・かなの国名は縦書き (上から下) でも試す。
//! - **大きさと字間**: 文字の高さは陸の幅の 72% まで、長さは背骨の 95% まで。字間を広げて背骨の 8 割を埋める
//!   (HoI4 の広い字間)。上限 (通常 48 px、圧縮 28 px) から 0.9 倍ずつ下げ、最初に置けた大きさを使う。
//! - **置ける条件**: どの字も中心が自国の陸、四隅 (字の 42%) の 3 つ以上が自国の陸で、他国の陸にかからない。
//!   部隊のカウンターと要所のマーカー (いまある位置) と、先に置いた国名に重ならない。
//! - **海に出す**: どの大きさでも陸に置けなければ、最大の塊の重心と岸の点から近い順に、水平に 16〜12 px で
//!   「すぐ外の海」に置く。どの字も、いちばん近い陸が自国になる海 (か自国の陸) の上で、他国の陸にはかけない。
//!   障害物と他の国名は同じく避ける。自国の海に場所が無ければ、いちばん近い陸は問わずに置く。
//! - **安定**: 配置は地図上の座標で持ち、パンしても動かない。拡大率は 1.12 倍刻みの段で計算し直す。部隊が動いて
//!   障害物が変わっても、前の配置が置ける条件を満たし続けるかぎり動かさない。
//!
//! すべて `gsg-app` の描画用で、`World` の状態・`state_hash`・セーブには触れない。浮動小数は表示位置にだけ使う。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use eframe::egui::{self, Color32, Painter, Pos2, Rect};
use gsg_core::{ProvinceKind, RealmId, World};

use super::hud::OverlayView;
use super::{anchors, landmarks, theme, units};

/// 縮小格子の長辺の上限 (セル)。
const GRID_MAX: usize = 256;
/// この数より小さい塊 (縮小セル) にはラベルを出さない。
const MIN_CELLS: usize = 4;
/// 1 陣営で候補にする塊の数 (大きい順)。
const MAX_PARTS: usize = 3;
/// 最大でない塊を陸の上の候補にするのは、最大の塊のこの割合以上の面積のときだけ。
const SECOND_PART_RATIO: f64 = 0.25;
/// 主軸の長さ比 (固有値比の平方根) がこれ未満なら水平に書く。
const STRAIGHT_ELONGATION: f64 = 1.25;
/// 横書きで許す傾き (度)。
const MAX_HORIZONTAL_DEG: f64 = 60.0;
/// 縦書きを試すのは、主軸が垂直からこの角度以内のとき (度)。
const VERTICAL_WITHIN_DEG: f64 = 35.0;
/// 背骨の曲がりの上限 (サジッタ / 弦)。
const MAX_SAGITTA: f64 = 0.12;
/// 文字の高さの上限 (陸の幅に対する割合)。
const HEIGHT_OF_WIDTH: f64 = 0.72;
/// 文字列の長さの上限 (背骨の長さに対する割合)。
const LENGTH_OF_SPAN: f64 = 0.95;
/// 字間を広げて埋める背骨の割合。
const FILL_OF_SPAN: f64 = 0.8;
/// 字の四隅を見る位置 (字の大きさに対する割合)。
const CORNER: f64 = 0.42;
/// 大きさを下げる刻み。
const SIZE_STEP: f64 = 0.9;
/// 海に出すときの最大の文字の大きさ (px)。
const OFFSHORE_MAX_PX: f64 = 16.0;
/// 海に出すとき、岸から離す距離の段 (字の大きさ倍)。
const OFFSHORE_STEPS: [f64; 7] = [0.0, 0.5, 1.0, 1.6, 2.4, 3.4, 4.6];
/// 字の箱の周りに空けるすき間 (px。ハローの分)。
const GLYPH_PAD: f32 = 3.0;
/// 障害物の箱の周りに空けるすき間 (px)。
const OBSTACLE_PAD: f32 = 2.0;
/// カウンターのシャープ影の大きさ (px)。
const SHADOW: f32 = 2.0;
/// 拡大率の段の比。
const BUCKET_RATIO: f32 = 1.12;
/// 字間の最小 (文字の大きさに対する割合)。1 行描き ([`paint_label`]) もこの字間。
pub const TRACKING: f32 = 0.12;
/// 字間の最大 (文字の大きさに対する割合)。
const MAX_TRACKING: f64 = 1.0;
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
/// 縦書きで 90° 回す字 (長音など)。
const ROTATE_IN_VERTICAL: [char; 4] = ['ー', '〜', '…', '－'];

// ---------------------------------------------------------------------------
// 領土: 縮小格子と陣営ごとの塊・背骨 (領土が変わったときだけ作る)
// ---------------------------------------------------------------------------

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

const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;

/// 領土のキー: 地図 (`asset_data_hash`)・県ごとの支配陣営・その陣営の名前。
fn territory_key(world: &World, table: &[RealmId]) -> u64 {
    let mut h = FNV_START;
    fnv(&mut h, &world.asset_data_hash().to_le_bytes());
    fnv(&mut h, &[u8::from(world.wrap_x), u8::from(world.wrap_y)]);
    for r in table {
        fnv(&mut h, &r.0.to_le_bytes());
    }
    for r in realms_in(table) {
        if let Some(realm) = world.realm(r) {
            fnv(&mut h, realm.name.as_bytes());
            fnv(&mut h, &[0]);
        }
    }
    h
}

fn realms_in(table: &[RealmId]) -> Vec<RealmId> {
    let mut seen: Vec<RealmId> = table.iter().copied().filter(|r| r.0 != 0).collect();
    seen.sort_unstable();
    seen.dedup();
    seen
}

/// 縮小格子 (`step` 画素ごと) の、セルごとの支配陣営。
struct Grid {
    gw: usize,
    gh: usize,
    step: usize,
    cells: Vec<u16>,
    /// セルごとの、いちばん近い陸の支配陣営 (陸のセルはその陣営。海を 4 近傍で広げる。海に出す国名の「自国の海」)。
    near: Vec<u16>,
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
        let mut grid = Self { gw, gh, step, near: Vec::new(), cells, wrap_x: world.wrap_x, wrap_y: world.wrap_y };
        grid.near = grid.spread_near();
        Some(grid)
    }

    /// 陸から海へ幅優先で広げた、いちばん近い陸の陣営 (同じ距離なら走査順で先の陸)。
    fn spread_near(&self) -> Vec<u16> {
        let mut near = self.cells.clone();
        let mut queue: std::collections::VecDeque<usize> = (0..self.cells.len()).filter(|&i| self.cells[i] != 0).collect();
        while let Some(i) = queue.pop_front() {
            for j in self.neighbors(i).into_iter().flatten() {
                if near[j] == 0 {
                    near[j] = near[i];
                    queue.push_back(j);
                }
            }
        }
        near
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

    /// セル座標 (実数。セルの中心が整数) の支配陣営。地図の外は 0 (周期のある軸は折り返す)。
    fn at_cell(&self, x: f64, y: f64) -> u16 {
        self.index(x, y).map_or(0, |i| self.cells[i])
    }

    /// セル座標のいちばん近い陸の陣営。地図の外は 0。
    fn near_cell(&self, x: f64, y: f64) -> u16 {
        self.index(x, y).map_or(0, |i| self.near[i])
    }

    fn index(&self, x: f64, y: f64) -> Option<usize> {
        let fold = |v: f64, size: usize, wrap: bool| -> Option<usize> {
            let i = (v + 0.5).floor() as i64;
            let n = size as i64;
            if wrap {
                Some(i.rem_euclid(n) as usize)
            } else if (0..n).contains(&i) {
                Some(i as usize)
            } else {
                None
            }
        };
        match (fold(x, self.gw, self.wrap_x), fold(y, self.gh, self.wrap_y)) {
            (Some(cx), Some(cy)) => Some(cy * self.gw + cx),
            _ => None,
        }
    }
}

/// 背骨 1 本 (セル座標)。`p(u) = origin + u·e + v(u)·n`、`v(u) = a + b·u + c·u²`。
#[derive(Clone, Debug)]
struct Spine {
    origin: (f64, f64),
    e: (f64, f64),
    n: (f64, f64),
    a: f64,
    b: f64,
    c: f64,
    u0: f64,
    u1: f64,
    /// 帯ごとの `(u の中心, 陸の幅)` (セル)。
    bins: Vec<(f64, f64)>,
    max_width: f64,
    /// 縦書き (上から下へ流す)。
    vertical: bool,
    /// 曲がりの係数 (1, 0.5, 0) ごとの弧長表 `(u, s)`。
    arcs: [Vec<(f64, f64)>; 3],
}

const CURVE_FACTORS: [f64; 3] = [1.0, 0.5, 0.0];

impl Spine {
    fn v(&self, u: f64, kf: f64) -> f64 {
        self.a + self.b * u + kf * self.c * u * u
    }

    fn dv(&self, u: f64, kf: f64) -> f64 {
        self.b + 2.0 * kf * self.c * u
    }

    fn point(&self, u: f64, kf: f64, d: f64) -> (f64, f64) {
        let v = self.v(u, kf) + d;
        (self.origin.0 + u * self.e.0 + v * self.n.0, self.origin.1 + u * self.e.1 + v * self.n.1)
    }

    fn tangent_angle(&self, u: f64, kf: f64) -> f64 {
        let dv = self.dv(u, kf);
        let (tx, ty) = (self.e.0 + dv * self.n.0, self.e.1 + dv * self.n.1);
        ty.atan2(tx)
    }

    /// `u` の位置の陸の幅 (いちばん近い帯)。
    fn width_at(&self, u: f64) -> f64 {
        self.bins
            .iter()
            .min_by(|a, b| (a.0 - u).abs().total_cmp(&(b.0 - u).abs()))
            .map_or(0.0, |b| b.1)
    }

    fn build_arcs(&mut self) {
        let span = self.u1 - self.u0;
        let (lo, hi) = (self.u0 - 0.75 * span - 2.0, self.u1 + 0.75 * span + 2.0);
        const N: usize = 160;
        for (k, &kf) in CURVE_FACTORS.iter().enumerate() {
            let mut table = Vec::with_capacity(N + 1);
            let mut s = 0.0;
            let mut prev = self.point(lo, kf, 0.0);
            for i in 0..=N {
                let u = lo + (hi - lo) * i as f64 / N as f64;
                let p = self.point(u, kf, 0.0);
                s += ((p.0 - prev.0).powi(2) + (p.1 - prev.1).powi(2)).sqrt();
                prev = p;
                table.push((u, s));
            }
            self.arcs[k] = table;
        }
    }

    /// 弧長表で `u → s`。
    fn s_at(&self, k: usize, u: f64) -> f64 {
        let t = &self.arcs[k];
        let i = t.partition_point(|&(x, _)| x < u).clamp(1, t.len() - 1);
        let (u0, s0) = t[i - 1];
        let (u1, s1) = t[i];
        s0 + (s1 - s0) * (u - u0) / (u1 - u0).max(1e-9)
    }

    /// 弧長表で `s → u` (表の外は傾き 1 で延ばす)。
    fn u_at(&self, k: usize, s: f64) -> f64 {
        let t = &self.arcs[k];
        let i = t.partition_point(|&(_, x)| x < s).clamp(1, t.len() - 1);
        let (u0, s0) = t[i - 1];
        let (u1, s1) = t[i];
        u0 + (u1 - u0) * (s - s0) / (s1 - s0).max(1e-9)
    }
}

/// 陣営の陸の塊 1 つ。
#[derive(Clone, Debug)]
struct Part {
    area: usize,
    spines: Vec<Spine>,
    /// 海に出すときの起点 (セル座標): 重心と岸のセルの間引き。重心に近い順。
    samples: Vec<(f64, f64)>,
}

/// 1 陣営の、ラベルを置く候補。
#[derive(Clone, Debug)]
struct RealmShape {
    realm: RealmId,
    name: String,
    chars: Vec<char>,
    /// 字ごとの横書きの送り (文字の大きさに対する割合)。
    advances: Vec<f64>,
    parts: Vec<Part>,
}

/// 領土 1 つ分の、縮小格子と陣営ごとの候補 (最大の塊が大きい順)。
struct Territory {
    grid: Grid,
    shapes: Vec<RealmShape>,
}

/// 字の横書きの送り (全角 1.0、ASCII 0.62)。
fn advance_of(c: char) -> f64 {
    if c.is_ascii() {
        0.62
    } else {
        1.0
    }
}

/// 文字幅の合計 (全角 = 1.0、ASCII = 0.62、最小の字間 `0.12` を含む。文字の高さに対する倍率)。
pub fn em_width(name: &str) -> f64 {
    let n = name.chars().count();
    let glyphs: f64 = name.chars().map(advance_of).sum();
    glyphs + f64::from(TRACKING) * n.saturating_sub(1) as f64
}

/// 陣営ごとの 4 連結の塊を、大きい順に `MAX_PARTS` 個まで集める (相対座標)。
fn realm_parts(grid: &Grid) -> BTreeMap<u16, Vec<Vec<(i32, i32)>>> {
    let mut seen = vec![false; grid.cells.len()];
    let mut out: BTreeMap<u16, Vec<Vec<(i32, i32)>>> = BTreeMap::new();
    let mut stack: Vec<(usize, i32, i32)> = Vec::new();
    for start in 0..grid.cells.len() {
        let r = grid.cells[start];
        if r == 0 || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push((start, (start % grid.gw) as i32, (start / grid.gw) as i32));
        let mut pixels = Vec::new();
        while let Some((i, x, y)) = stack.pop() {
            pixels.push((x, y));
            for (j, (sx, sy)) in grid.neighbors(i).into_iter().zip([(-1, 0), (1, 0), (0, -1), (0, 1)]) {
                if let Some(j) = j {
                    if !seen[j] && grid.cells[j] == r {
                        seen[j] = true;
                        stack.push((j, x + sx, y + sy));
                    }
                }
            }
        }
        if pixels.len() >= MIN_CELLS {
            out.entry(r).or_default().push(pixels);
        }
    }
    for parts in out.values_mut() {
        // 大きい順 (同じ大きさなら走査順のまま)。
        parts.sort_by_key(|p| std::cmp::Reverse(p.len()));
        parts.truncate(MAX_PARTS);
    }
    out
}

/// 3×3 の連立一次方程式 (重み付き最小二乗の正規方程式)。解けなければ `None`。
fn solve3(m: [[f64; 3]; 3], r: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(&m);
    if d.abs() < 1e-9 {
        return None;
    }
    let mut out = [0.0; 3];
    for (k, slot) in out.iter_mut().enumerate() {
        let mut mk = m;
        for row in 0..3 {
            mk[row][k] = r[row];
        }
        *slot = det(&mk) / d;
    }
    Some(out)
}

/// 塊の画素 (`pixels`、重心 `(mx, my)`) から、向き `e` の背骨を作る。
fn spine_along(pixels: &[(i32, i32)], (mx, my): (f64, f64), e: (f64, f64), vertical: bool) -> Option<Spine> {
    let n = (-e.1, e.0);
    let uv: Vec<(f64, f64)> = pixels
        .iter()
        .map(|&(x, y)| {
            let (dx, dy) = (f64::from(x) - mx, f64::from(y) - my);
            (dx * e.0 + dy * e.1, dx * n.0 + dy * n.1)
        })
        .collect();
    let umin = uv.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let umax = uv.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    let length = umax - umin + 1.0;
    let nb = ((length / 1.5).round() as usize).clamp(3, 48);
    let bw = length / nb as f64;
    let mut buckets: Vec<Vec<f64>> = vec![Vec::new(); nb];
    for &(u, v) in &uv {
        let i = (((u - umin + 0.5) / bw).floor() as usize).min(nb - 1);
        buckets[i].push(v);
    }
    // 帯ごとに、いちばん長くつながった区間の中点と幅。
    let mut bins: Vec<Option<(f64, f64, f64)>> = Vec::with_capacity(nb);
    for (i, vs) in buckets.iter_mut().enumerate() {
        if vs.is_empty() {
            bins.push(None);
            continue;
        }
        vs.sort_by(f64::total_cmp);
        let (mut best, mut run_lo, mut prev) = ((vs[0], vs[0]), vs[0], vs[0]);
        for &v in vs.iter().skip(1) {
            if v - prev > 1.6 {
                run_lo = v;
            }
            prev = v;
            if v - run_lo > best.1 - best.0 {
                best = (run_lo, v);
            }
        }
        let uc = umin - 0.5 + (i as f64 + 0.5) * bw;
        bins.push(Some((uc, 0.5 * (best.0 + best.1), best.1 - best.0 + 1.0)));
    }
    let max_width = bins.iter().flatten().map(|b| b.2).fold(0.0, f64::max);
    if max_width <= 0.0 {
        return None;
    }
    // 使える区間: 幅が最大の 30% 以上の帯がいちばん長く続くところ。
    let (mut best, mut cur): ((usize, usize), Option<usize>) = ((0, 0), None);
    let mut found = false;
    for (i, b) in bins.iter().enumerate() {
        let ok = b.is_some_and(|b| b.2 >= 0.3 * max_width);
        match (ok, cur) {
            (true, None) => cur = Some(i),
            (false, Some(s)) => {
                if !found || i - s > best.1 - best.0 + 1 {
                    best = (s, i - 1);
                    found = true;
                }
                cur = None;
            }
            _ => {}
        }
    }
    if let Some(s) = cur {
        if !found || nb - s > best.1 - best.0 + 1 {
            best = (s, nb - 1);
            found = true;
        }
    }
    if !found {
        return None;
    }
    let used: Vec<(f64, f64, f64)> = bins[best.0..=best.1].iter().flatten().copied().collect();
    let u0 = umin - 0.5 + best.0 as f64 * bw;
    let u1 = umin - 0.5 + (best.1 + 1) as f64 * bw;
    // 幅の 2 乗で重みを付けた 2 次の当てはめ (帯が少なければ直線)。
    let (mut m, mut r) = ([[0.0; 3]; 3], [0.0; 3]);
    for &(u, v, w) in &used {
        let wt = w * w;
        let p = [1.0, u, u * u];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += wt * p[i] * p[j];
            }
            r[i] += wt * p[i] * v;
        }
    }
    let sum_w: f64 = used.iter().map(|b| b.2 * b.2).sum();
    let mean_v = used.iter().map(|b| b.2 * b.2 * b.1).sum::<f64>() / sum_w.max(1e-9);
    let (a, b, c) = if used.len() >= 3 {
        solve3(m, r).map_or((mean_v, 0.0, 0.0), |s| (s[0], s[1], s[2]))
    } else {
        (mean_v, 0.0, 0.0)
    };
    let span = (u1 - u0).max(1.0);
    let c = c.clamp(-4.0 * MAX_SAGITTA / span, 4.0 * MAX_SAGITTA / span);
    let b = b.clamp(-0.36, 0.36);
    let mut spine = Spine {
        origin: (mx, my),
        e,
        n,
        a,
        b,
        c,
        u0,
        u1,
        bins: bins.iter().flatten().map(|b| (b.0, b.2)).collect(),
        max_width,
        vertical,
        arcs: [Vec::new(), Vec::new(), Vec::new()],
    };
    spine.build_arcs();
    Some(spine)
}

/// 塊 1 つの背骨 (主軸に沿う横書き・縦書き、水平の横書き)。並びは試す順。
fn part_spines(pixels: &[(i32, i32)], vertical_ok: bool) -> Vec<Spine> {
    let n = pixels.len() as f64;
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
    let elongation = (l1 / l2).sqrt();
    let mut out = Vec::new();
    if elongation >= STRAIGHT_ELONGATION {
        // 横書き: 右へ流れる向き (e.x >= 0)。
        let mut e = (theta.cos(), theta.sin());
        if e.0 < 0.0 {
            e = (-e.0, -e.1);
        }
        let tilt = e.1.atan2(e.0).to_degrees().abs();
        // 縦書き: 下へ流れる向き (e.y > 0)。
        let mut ev = (theta.cos(), theta.sin());
        if ev.1 < 0.0 {
            ev = (-ev.0, -ev.1);
        }
        let from_vertical = 90.0 - ev.1.atan2(ev.0.abs()).to_degrees();
        if vertical_ok && from_vertical <= VERTICAL_WITHIN_DEG {
            out.extend(spine_along(pixels, (mx, my), ev, true));
        }
        if tilt <= MAX_HORIZONTAL_DEG {
            out.extend(spine_along(pixels, (mx, my), e, false));
        }
    }
    out.extend(spine_along(pixels, (mx, my), (1.0, 0.0), false));
    out
}

/// 塊の重心と、岸のセル (4 近傍のどれかが塊の外) を `SAMPLES` 個ほどに間引いたもの。重心に近い順。
fn part_samples(pixels: &[(i32, i32)]) -> Vec<(f64, f64)> {
    const SAMPLES: usize = 40;
    let mut sorted = pixels.to_vec();
    sorted.sort_unstable();
    let has = |p: (i32, i32)| sorted.binary_search(&p).is_ok();
    let n = pixels.len() as f64;
    let (mx, my) = pixels.iter().fold((0.0, 0.0), |(sx, sy), &(x, y)| (sx + f64::from(x), sy + f64::from(y)));
    let (mx, my) = (mx / n, my / n);
    let coast: Vec<(i32, i32)> =
        sorted.iter().copied().filter(|&(x, y)| [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)].iter().any(|&q| !has(q))).collect();
    let stride = coast.len().div_ceil(SAMPLES).max(1);
    let mut out: Vec<(f64, f64)> = vec![(mx, my)];
    out.extend(coast.iter().step_by(stride).map(|&(x, y)| (f64::from(x), f64::from(y))));
    let d = |p: &(f64, f64)| (p.0 - mx).powi(2) + (p.1 - my).powi(2);
    out.sort_by(|a, b| d(a).total_cmp(&d(b)).then(a.0.total_cmp(&b.0)).then(a.1.total_cmp(&b.1)));
    out
}

fn build_territory(world: &World, table: &[RealmId]) -> Option<Territory> {
    let grid = Grid::build(world, table)?;
    let mut shapes = Vec::new();
    for (r, pixel_parts) in realm_parts(&grid) {
        let realm = RealmId(r);
        let Some(name) = world.realm(realm).map(|x| x.name.clone()).filter(|n| !n.is_empty()) else {
            continue;
        };
        let chars: Vec<char> = name.chars().collect();
        let advances = chars.iter().map(|&c| advance_of(c)).collect();
        let vertical_ok = chars.iter().all(|c| !c.is_ascii());
        let parts = pixel_parts
            .iter()
            .map(|px| Part { area: px.len(), spines: part_spines(px, vertical_ok), samples: part_samples(px) })
            .filter(|p| !p.spines.is_empty())
            .collect::<Vec<_>>();
        if parts.is_empty() {
            continue;
        }
        shapes.push(RealmShape { realm, name, chars, advances, parts });
    }
    // 大きい陣営から置く (最大の塊の面積。同じなら陣営 ID 順)。
    shapes.sort_by_key(|s| (std::cmp::Reverse(s.parts[0].area), s.realm));
    Some(Territory { grid, shapes })
}

// ---------------------------------------------------------------------------
// 配置: ある拡大率の段 (地図の 1 テクセル = `scale` px) で、どの字をどこに置くか
// ---------------------------------------------------------------------------

/// 置いた字 1 つ (配置の段の px 座標。地図の左上が原点。周期のある軸では範囲の外にも出る)。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedGlyph {
    pub ch: char,
    pub pos: [f32; 2],
    /// 時計回りの回転 (ラジアン)。
    pub angle: f32,
    /// 字の幅 (px)。高さは国名の `px`。
    pub w: f32,
}

/// 置いた国名 1 つ。
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedLabel {
    pub realm: RealmId,
    pub name: String,
    /// 文字の大きさ (配置の段の px)。
    pub px: f32,
    pub vertical: bool,
    /// 陸に収まらず、すぐ外の海に置いた。
    pub offshore: bool,
    /// 文字列の中心 (配置の段の px)。
    pub anchor: [f32; 2],
    pub glyphs: Vec<PlacedGlyph>,
}

/// ある段の配置一式。
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// 地図の 1 テクセルが何 px か。
    pub scale: f32,
    pub labels: Vec<PlacedLabel>,
}

/// 配置の条件。
#[derive(Clone, Copy, Debug)]
struct Options {
    max_px: f64,
}

/// 置ける条件の段階。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tier {
    /// 陸の上。
    Land,
    /// すぐ外の海 (自国の海)。
    Offshore,
    /// 自国の海に場所が無いときの、すぐ外の海 (いちばん近い陸は問わない)。
    OffshoreLoose,
}

struct Env<'a> {
    grid: &'a Grid,
    /// 1 セルが何 px か。
    cell_px: f64,
    /// 地図の大きさ (px)。
    map_px: (f64, f64),
    obstacles: &'a [Rect],
    placed: Vec<Rect>,
}

impl Env<'_> {
    fn holder(&self, x: f64, y: f64) -> u16 {
        self.grid.at_cell(x / self.cell_px - 0.5, y / self.cell_px - 0.5)
    }

    fn near(&self, x: f64, y: f64) -> u16 {
        self.grid.near_cell(x / self.cell_px - 0.5, y / self.cell_px - 0.5)
    }

    /// 周期のある軸では、地図 1 周分ずらした箱も調べる。
    fn hits(&self, r: Rect) -> bool {
        let shifts_x: &[f64] = if self.grid.wrap_x { &[0.0, -1.0, 1.0] } else { &[0.0] };
        let shifts_y: &[f64] = if self.grid.wrap_y { &[0.0, -1.0, 1.0] } else { &[0.0] };
        let r = self.normalize(r);
        for &kx in shifts_x {
            for &ky in shifts_y {
                let t = r.translate(egui::vec2((kx * self.map_px.0) as f32, (ky * self.map_px.1) as f32));
                if self.obstacles.iter().chain(self.placed.iter()).any(|o| o.intersects(t)) {
                    return true;
                }
            }
        }
        false
    }

    /// 周期のある軸で、箱の中心を地図の範囲へ戻す。
    fn normalize(&self, r: Rect) -> Rect {
        let c = r.center();
        let fold = |v: f32, size: f64, wrap: bool| if wrap { f64::from(v).rem_euclid(size) as f32 - v } else { 0.0 };
        r.translate(egui::vec2(fold(c.x, self.map_px.0, self.grid.wrap_x), fold(c.y, self.map_px.1, self.grid.wrap_y)))
    }

    fn inside_map(&self, x: f64, y: f64) -> bool {
        (self.grid.wrap_x || (0.0..=self.map_px.0).contains(&x)) && (self.grid.wrap_y || (0.0..=self.map_px.1).contains(&y))
    }
}

/// 字の箱 (回した字の軸平行の外接箱 + すき間)。
fn glyph_box(g: &PlacedGlyph, h: f32) -> Rect {
    let (s, c) = g.angle.sin_cos();
    let hx = 0.5 * (g.w * c.abs() + h * s.abs()) + GLYPH_PAD;
    let hy = 0.5 * (g.w * s.abs() + h * c.abs()) + GLYPH_PAD;
    Rect::from_center_size(Pos2::new(g.pos[0], g.pos[1]), egui::vec2(2.0 * hx, 2.0 * hy))
}

/// 字 1 つが置ける条件を満たすか。
fn glyph_fits(env: &Env<'_>, realm: u16, g: &PlacedGlyph, h: f32, tier: Tier) -> bool {
    let (x, y) = (f64::from(g.pos[0]), f64::from(g.pos[1]));
    let center = env.holder(x, y);
    let foreign = |r: u16| r != 0 && r != realm;
    match tier {
        Tier::Land if center != realm => return false,
        // 海に出す字は「自国の海」(いちばん近い陸が自国) に置く。
        Tier::Offshore if foreign(center) || !env.inside_map(x, y) || env.near(x, y) != realm => return false,
        Tier::OffshoreLoose if foreign(center) || !env.inside_map(x, y) => return false,
        _ => {}
    }
    let (s, c) = (f64::from(g.angle).sin(), f64::from(g.angle).cos());
    let (hw, hh) = (CORNER * f64::from(g.w), CORNER * f64::from(h));
    let mut own = 0;
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let (dx, dy) = (sx * hw, sy * hh);
        let r = env.holder(x + dx * c - dy * s, y + dx * s + dy * c);
        if foreign(r) {
            return false;
        }
        own += usize::from(r == realm);
    }
    if tier == Tier::Land && own < 3 {
        return false;
    }
    !env.hits(glyph_box(g, h))
}

/// 陸の上の候補の並び (曲がり・字間・中心のずれ・直交方向のずれの段)。罰点の小さい順。
fn candidate_order() -> Vec<(usize, usize, f64, f64)> {
    let shifts: Vec<f64> = (0..13).map(|i| f64::from((i + 1) / 2) * if i % 2 == 0 { 1.0 } else { -1.0 } / 12.0).collect();
    let perps = [0.0, -0.08, 0.08, -0.16, 0.16, -0.25, 0.25, -0.33, 0.33];
    let mut v = Vec::new();
    for k in 0..CURVE_FACTORS.len() {
        for t in 0..3 {
            for &s in &shifts {
                for &d in &perps {
                    v.push((k, t, s, d));
                }
            }
        }
    }
    let penalty = |&(k, t, s, d): &(usize, usize, f64, f64)| 0.35 * k as f64 + 0.5 * t as f64 + 1.2 * s.abs() + 1.5 * d.abs();
    v.sort_by(|a, b| penalty(a).total_cmp(&penalty(b)));
    v
}

/// 背骨・大きさ・候補 1 つで、陸の上に字を並べる。置ける条件を満たさなければ `None`。
fn try_place(env: &Env<'_>, shape: &RealmShape, spine: &Spine, h: f64, (k, t, shift, perp): (usize, usize, f64, f64)) -> Option<Vec<PlacedGlyph>> {
    let cell = env.cell_px;
    let n = shape.chars.len();
    let adv: Vec<f64> = if spine.vertical { vec![h; n] } else { shape.advances.iter().map(|a| a * h).collect() };
    let glyphs_len: f64 = adv.iter().sum();
    let span_arc = (spine.s_at(k, spine.u1) - spine.s_at(k, spine.u0)) * cell;
    let tmin = f64::from(TRACKING);
    let track = if n < 2 {
        tmin
    } else {
        let fill = ((FILL_OF_SPAN * span_arc - glyphs_len) / (h * (n - 1) as f64)).clamp(tmin, MAX_TRACKING);
        [fill, 0.5 * (fill + tmin), tmin][t]
    };
    let gap = track * h;
    let total = glyphs_len + gap * n.saturating_sub(1) as f64;
    let free = span_arc - total;
    if free < -0.05 * total {
        return None;
    }
    let mid = 0.5 * (spine.s_at(k, spine.u0) + spine.s_at(k, spine.u1)) * cell + shift * free.max(0.0);
    let u_mid = spine.u_at(k, mid / cell);
    let width = spine.width_at(u_mid) * cell;
    let d = perp * width;
    let kf = CURVE_FACTORS[k];
    let mut s = mid - 0.5 * total;
    let mut glyphs = Vec::with_capacity(n);
    let h32 = h as f32;
    for (i, &ch) in shape.chars.iter().enumerate() {
        let sc = s + 0.5 * adv[i];
        s += adv[i] + gap;
        let u = spine.u_at(k, sc / cell);
        let p = spine.point(u, kf, d / cell);
        let tangent = spine.tangent_angle(u, kf);
        let mut angle = if spine.vertical { tangent - std::f64::consts::FRAC_PI_2 } else { tangent };
        if spine.vertical && ROTATE_IN_VERTICAL.contains(&ch) {
            angle += std::f64::consts::FRAC_PI_2;
        }
        let g = PlacedGlyph {
            ch,
            pos: [((p.0 + 0.5) * cell) as f32, ((p.1 + 0.5) * cell) as f32],
            angle: angle as f32,
            w: adv[i] as f32,
        };
        if !glyph_fits(env, shape.realm.0, &g, h32, Tier::Land) {
            return None;
        }
        glyphs.push(g);
    }
    Some(glyphs)
}

/// 大きさの候補 (`start` から 0.9 倍ずつ、最後は必ず最小の大きさ)。
fn sizes_from(start: f64) -> Vec<f64> {
    let min = f64::from(MIN_PX);
    let mut v = Vec::new();
    let mut h = start;
    while h >= min {
        v.push(h);
        h *= SIZE_STEP;
    }
    if v.last().is_some_and(|&l| l > min + 0.25) {
        v.push(min);
    }
    v
}

/// 陣営 1 つの国名を陸の上に置く。どこにも置けなければ `None`。
fn search_land(env: &Env<'_>, shape: &RealmShape, opts: Options, order: &[(usize, usize, f64, f64)]) -> Option<PlacedLabel> {
    let main_area = shape.parts[0].area as f64;
    let parts = (0..shape.parts.len()).filter(|&i| i == 0 || shape.parts[i].area as f64 >= SECOND_PART_RATIO * main_area);
    let em_min = em_width(&shape.name);
    // 塊ごとにいちばん大きく置ける配置を求め、最大の塊のものを基本に、他の塊が 1.15 倍より大きく置けるときだけそちら。
    let mut best: Option<PlacedLabel> = None;
    for pi in parts {
        let Some(found) = search_part(env, shape, &shape.parts[pi], em_min, opts, order) else {
            continue;
        };
        if best.as_ref().is_none_or(|b| found.px > b.px * 1.15) {
            best = Some(found);
        }
    }
    best
}

/// 陣営の国名が出うる範囲 (px): 塊の岸の点の外接箱を、陸の上の最大の文字と、海に出すときの距離と長さだけ広げる。
fn shape_bounds(shape: &RealmShape, cell_px: f64, opts: Options) -> Rect {
    let pts = shape.parts.iter().flat_map(|p| p.samples.iter());
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &(x, y) in pts {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
    }
    let reach = OFFSHORE_STEPS[OFFSHORE_STEPS.len() - 1] * OFFSHORE_MAX_PX;
    let length = shape.chars.len() as f64 * OFFSHORE_MAX_PX * (1.0 + f64::from(TRACKING));
    let m = 2.0 * opts.max_px + reach + length;
    Rect::from_min_max(
        Pos2::new(((x0 + 0.5) * cell_px - m) as f32, ((y0 + 0.5) * cell_px - m) as f32),
        Pos2::new(((x1 + 0.5) * cell_px + m) as f32, ((y1 + 0.5) * cell_px + m) as f32),
    )
}

/// 塊 1 つの陸の上で、いちばん大きく置ける配置。
fn search_part(env: &Env<'_>, shape: &RealmShape, part: &Part, em_min: f64, opts: Options, order: &[(usize, usize, f64, f64)]) -> Option<PlacedLabel> {
    let cell = env.cell_px;
    // 背骨ごとの大きさの上限 (陸の幅の 72%、背骨の 95%、画面の上限)。
    let caps: Vec<f64> = part
        .spines
        .iter()
        .map(|s| {
            let len_em = if s.vertical { shape.chars.len() as f64 * (1.0 + f64::from(TRACKING)) - f64::from(TRACKING) } else { em_min };
            (HEIGHT_OF_WIDTH * s.max_width * cell).min(LENGTH_OF_SPAN * (s.u1 - s.u0) * cell / len_em).min(opts.max_px)
        })
        .collect();
    let start = caps.iter().copied().fold(0.0, f64::max);
    let place_at = |h: f64| -> Option<PlacedLabel> {
        for (spine, &cap) in part.spines.iter().zip(&caps) {
            if h > cap + 1e-6 {
                continue;
            }
            for &cand in order {
                if let Some(glyphs) = try_place(env, shape, spine, h, cand) {
                    return Some(finish(shape, spine, h, Tier::Land, glyphs));
                }
            }
        }
        None
    };
    // 小さいほど置きやすいので、置ける最大の大きさを二分探索で探す (大きさの候補は大きい順)。
    let sizes = sizes_from(start);
    let (mut lo, mut hi) = (0usize, sizes.len());
    let mut found = None;
    while lo < hi {
        let mid = (lo + hi) / 2;
        match place_at(sizes[mid]) {
            Some(label) => {
                found = Some(label);
                hi = mid;
            }
            None => lo = mid + 1,
        }
    }
    found
}

/// 陸に収まらない国名を、最大の塊のすぐ外 (海か自国の陸。他国の陸にはかけない) に水平に置く。
/// 塊の重心と岸の点から近い順に、8 方向へ少しずつ離して試す。
fn search_offshore(env: &Env<'_>, shape: &RealmShape, opts: Options) -> Option<PlacedLabel> {
    let cell = env.cell_px;
    let part = &shape.parts[0];
    let n = shape.chars.len();
    let q = std::f64::consts::FRAC_1_SQRT_2;
    let dirs = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (q, q), (-q, q), (q, -q), (-q, -q)];
    for tier in [Tier::Offshore, Tier::OffshoreLoose] {
        for h in sizes_from(OFFSHORE_MAX_PX.min(opts.max_px)) {
            let adv: Vec<f64> = shape.advances.iter().map(|a| a * h).collect();
            let gap = f64::from(TRACKING) * h;
            let total = adv.iter().sum::<f64>() + gap * n.saturating_sub(1) as f64;
            for r in OFFSHORE_STEPS {
                for &(ax, ay) in &part.samples {
                    let (ax, ay) = ((ax + 0.5) * cell, (ay + 0.5) * cell);
                    for &(dx, dy) in &dirs {
                        let reach = if r == 0.0 { 0.0 } else { r * h + 0.5 * (f64::abs(dx) * total + f64::abs(dy) * h) };
                        let (cx, cy) = (ax + dx * reach, ay + dy * reach);
                        let mut x = cx - 0.5 * total;
                        let mut glyphs = Vec::with_capacity(n);
                        for (i, &ch) in shape.chars.iter().enumerate() {
                            let g = PlacedGlyph { ch, pos: [(x + 0.5 * adv[i]) as f32, cy as f32], angle: 0.0, w: adv[i] as f32 };
                            x += adv[i] + gap;
                            if !glyph_fits(env, shape.realm.0, &g, h as f32, tier) {
                                break;
                            }
                            glyphs.push(g);
                        }
                        if glyphs.len() == n {
                            let label = PlacedLabel {
                                realm: shape.realm,
                                name: shape.name.clone(),
                                px: h as f32,
                                vertical: false,
                                offshore: true,
                                anchor: [cx as f32, cy as f32],
                                glyphs,
                            };
                            return Some(label);
                        }
                        if r == 0.0 {
                            break;
                        }
                    }
                }
            }
        }
    }
    None
}

fn finish(shape: &RealmShape, spine: &Spine, h: f64, tier: Tier, glyphs: Vec<PlacedGlyph>) -> PlacedLabel {
    let (first, last) = (glyphs[0].pos, glyphs[glyphs.len() - 1].pos);
    PlacedLabel {
        realm: shape.realm,
        name: shape.name.clone(),
        px: h as f32,
        vertical: spine.vertical,
        offshore: tier == Tier::Offshore,
        anchor: [0.5 * (first[0] + last[0]), 0.5 * (first[1] + last[1])],
        glyphs,
    }
}

/// 前の配置が、いまの障害物と先に置いた国名に対しても置ける条件を満たすか。
fn still_fits(env: &Env<'_>, l: &PlacedLabel) -> bool {
    let tier = if l.offshore { Tier::OffshoreLoose } else { Tier::Land };
    l.glyphs.iter().all(|g| glyph_fits(env, l.realm.0, g, l.px, tier))
}

/// ある段の配置を求める。`prev` は同じ領土・同じ段の前の配置 (障害物だけ変わったときに動かさないため)。
fn compute_layout(world: &World, territory: &Territory, scale: f64, obstacles: &[Rect], prev: Option<&Layout>, opts: Options) -> Layout {
    let grid = &territory.grid;
    let cell_px = grid.step as f64 * scale;
    let mut env = Env {
        grid,
        cell_px,
        map_px: (f64::from(world.map_width) * scale, f64::from(world.map_height) * scale),
        obstacles,
        placed: Vec::new(),
    };
    let order = candidate_order();
    let mut labels = Vec::new();
    for shape in &territory.shapes {
        // この陣営の近くの障害物と国名だけを見る (周期のある地図では全部)。
        let near = shape_bounds(shape, cell_px, opts);
        let keep = |r: &&Rect| grid.wrap_x || grid.wrap_y || near.intersects(**r);
        let local_obstacles: Vec<Rect> = obstacles.iter().filter(keep).copied().collect();
        let local = Env {
            grid,
            cell_px,
            map_px: env.map_px,
            obstacles: &local_obstacles,
            placed: env.placed.iter().filter(keep).copied().collect(),
        };
        let prev_label = prev.and_then(|p| p.labels.iter().find(|l| l.realm == shape.realm && l.name == shape.name)).filter(|l| still_fits(&local, l));
        // 前の配置が置ける条件を満たすなら動かさない。海に出していたものだけ、陸に置けるようになったら陸へ戻す。
        let chosen = match prev_label {
            Some(l) if !l.offshore => Some(l.clone()),
            Some(l) => search_land(&local, shape, opts, &order).or_else(|| Some(l.clone())),
            None => search_land(&local, shape, opts, &order).or_else(|| search_offshore(&local, shape, opts)),
        };
        if let Some(label) = chosen {
            env.placed.extend(label.glyphs.iter().map(|g| glyph_box(g, label.px)));
            labels.push(label);
        }
    }
    labels.sort_by_key(|l| l.realm);
    Layout { scale: scale as f32, labels }
}

// ---------------------------------------------------------------------------
// 障害物とキャッシュ
// ---------------------------------------------------------------------------

/// 拡大率 (地図の 1 テクセルが何 px か) の段と、その段の下端の値。
pub fn scale_bucket(points_per_texel: f32) -> (i32, f32) {
    let s = points_per_texel.max(1e-4);
    let b = (s.ln() / BUCKET_RATIO.ln()).floor() as i32;
    (b, BUCKET_RATIO.powi(b))
}

/// 段 `scale` で国名に避けさせる箱 (px): いま部隊がいる県のカウンターと、要所 (★・大都市) のマーカー。
/// 画面の外も含めた地図全体で、パンしても変わらない。段の中でいちばん大きく描かれる大きさで見積もる。
pub fn obstacles_at(world: &World, scale: f32) -> Vec<Rect> {
    let radius = units::radius_for_scale(scale * BUCKET_RATIO);
    let (w, h) = (world.map_width as f32 * scale, world.map_height as f32 * scale);
    let project = |uv: [f32; 2]| Pos2::new(uv[0] * w, uv[1] * h);
    let with_shadow = |r: Rect| Rect::from_min_max(r.min, r.max + egui::vec2(SHADOW, SHADOW)).expand(OBSTACLE_PAD);
    let mut counts: BTreeMap<gsg_core::ProvinceId, usize> = BTreeMap::new();
    for u in world.units() {
        *counts.entry(u.location).or_default() += 1;
    }
    let mut out = Vec::new();
    for (province, n) in counts {
        if let Some(uv) = anchors::anchor_uv(world, province) {
            let (cw, ch) = units::symbol_size(radius, n > 1);
            out.push(with_shadow(Rect::from_center_size(project(uv), egui::vec2(cw, ch))));
        }
    }
    // 画面に描くときは、見えているマーカーだけを左右へずらす。どちらに転んでも避けられるよう、段の両端の大きさで
    // ずらした位置とずらす前の位置をすべて避ける。
    let mut seen: Vec<Rect> = Vec::new();
    for r in [units::radius_for_scale(scale), radius] {
        for separate in [true, false] {
            for m in landmarks::landmark_markers_with(world, r, |uv| vec![project(uv)], None, separate) {
                let b = with_shadow(landmarks::group_rect(&m));
                if !seen.iter().any(|o| o.contains_rect(b)) {
                    seen.push(b);
                }
            }
        }
    }
    out.extend(seen);
    out
}

fn obstacles_key(obstacles: &[Rect]) -> u64 {
    let mut h = FNV_START;
    for r in obstacles {
        for v in [r.min.x, r.min.y, r.max.x, r.max.y] {
            fnv(&mut h, &((v * 2.0).round() as i32).to_le_bytes());
        }
    }
    h
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LayoutKey {
    territory: u64,
    bucket: i32,
    compact: bool,
    obstacles: u64,
}

/// 覚えておく配置の数 (拡大・縮小を行き来しても計算し直さないため)。
const LAYOUT_CACHE: usize = 8;

#[derive(Default)]
struct Cache {
    territory: Option<(u64, Option<Arc<Territory>>)>,
    layouts: Vec<(LayoutKey, Arc<Layout>)>,
}

thread_local! {
    /// GUI は 1 スレッドで描く。
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// いまの領土 (キーと、ラベルの候補)。領土か名前が変わったときだけ作り直す。
fn territory(world: &World) -> (u64, Option<Arc<Territory>>) {
    let table = holder_table(world);
    let key = territory_key(world, &table);
    CACHE.with(|c| {
        if let Some((k, t)) = c.borrow().territory.as_ref() {
            if *k == key {
                return (key, t.clone());
            }
        }
        let t = build_territory(world, &table).map(Arc::new);
        let mut c = c.borrow_mut();
        c.territory = Some((key, t.clone()));
        c.layouts.clear();
        (key, t)
    })
}

/// 画面の拡大率 (`points_per_texel`) での配置。領土・拡大率の段・画面の種類・障害物が同じなら計算し直さない。
pub fn layout_for(world: &World, points_per_texel: f32, compact: bool) -> Option<Arc<Layout>> {
    let (tkey, terr) = territory(world);
    let terr = terr?;
    let (bucket, scale) = scale_bucket(points_per_texel);
    let obstacles = obstacles_at(world, scale);
    let key = LayoutKey { territory: tkey, bucket, compact, obstacles: obstacles_key(&obstacles) };
    CACHE.with(|c| {
        if let Some((_, l)) = c.borrow().layouts.iter().find(|(k, _)| *k == key) {
            return Some(l.clone());
        }
        let prev = c
            .borrow()
            .layouts
            .iter()
            .rev()
            .find(|(k, _)| k.territory == tkey && k.bucket == bucket && k.compact == compact)
            .map(|(_, l)| l.clone());
        let opts = Options { max_px: f64::from(if compact { MAX_PX_COMPACT } else { MAX_PX }) };
        let layout = Arc::new(compute_layout(world, &terr, f64::from(scale), &obstacles, prev.as_deref(), opts));
        let mut c = c.borrow_mut();
        c.layouts.push((key, layout.clone()));
        if c.layouts.len() > LAYOUT_CACHE {
            c.layouts.remove(0);
        }
        Some(layout)
    })
}

// ---------------------------------------------------------------------------
// 共有カード (最終勢力図。部隊は描かないので障害物なし)
// ---------------------------------------------------------------------------

/// 地図を 1 テクセル `scale` px で描く画像 (共有カードの最終勢力図) に置く国名。座標は配置の段の px。
pub fn labels_at_scale(world: &World, scale: f32, max_px: f32) -> Vec<PlacedLabel> {
    let (_, terr) = territory(world);
    let opts = Options { max_px: f64::from(max_px) };
    terr.map(|t| compute_layout(world, &t, f64::from(scale), &[], None, opts).labels).unwrap_or_default()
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
    (raw_px >= MIN_PX - 1e-3).then(|| raw_px.min(max_px))
}

/// ハローの半径 (`clamp(round(px * 0.075), 1, 3)`)。
pub fn halo_radius(px: f32) -> f32 {
    (px * 0.075).round().clamp(1.0, 3.0)
}

/// 画面に描く字 1 つ。
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphPlacement {
    pub ch: char,
    pub center: Pos2,
    pub angle: f32,
}

/// 画面に描く国名 1 つ (1 周期コピー)。
#[derive(Clone, Debug, PartialEq)]
pub struct LabelPlacement {
    pub realm: RealmId,
    pub name: String,
    pub glyphs: Vec<GlyphPlacement>,
    pub px: f32,
    pub opacity: f32,
    pub offshore: bool,
}

/// 画面の 1 ポイントに地図の何テクセルが映るかの逆数 (= 1 テクセルが何 px か)。
pub fn points_per_texel(view: &OverlayView<'_>) -> f32 {
    let uvpp = view.camera.uv_per_point(view.rect.size(), view.map_size)[0];
    1.0 / (uvpp * view.map_size.0.max(1) as f32).max(f32::EPSILON)
}

/// 画面に描く国名の一覧 (国家モードでのみ呼ぶ)。拡大しすぎのときは空。
pub fn build_label_placements(view: &OverlayView<'_>, world: &World, compact: bool) -> Vec<LabelPlacement> {
    let opacity = zoom_opacity(view.camera.zoom);
    if opacity <= 0.0 {
        return Vec::new();
    }
    let s = points_per_texel(view);
    let Some(layout) = layout_for(world, s, compact) else {
        return Vec::new();
    };
    let f = s / layout.scale;
    let max_px = if compact { MAX_PX_COMPACT } else { MAX_PX };
    let uvpp = view.camera.uv_per_point(view.rect.size(), view.map_size);
    let (mw, mh) = (world.map_width as f32 * layout.scale, world.map_height as f32 * layout.scale);
    let ks = |wrap: bool| if wrap { -2..=2 } else { 0..=0 };
    let mut out = Vec::new();
    for l in &layout.labels {
        let Some(px) = clamp_px(l.px * f, max_px) else {
            continue;
        };
        let fold = |v: f32, size: f32, wrap: bool| if wrap { (v / size).rem_euclid(1.0) } else { v / size };
        let uv = [fold(l.anchor[0], mw, view.camera.wrap_x), fold(l.anchor[1], mh, view.camera.wrap_y)];
        let base = view.camera.uv_to_screen(uv, view.rect, view.map_size);
        let extent = l
            .glyphs
            .iter()
            .map(|g| egui::vec2(g.pos[0] - l.anchor[0], g.pos[1] - l.anchor[1]).length())
            .fold(0.0, f32::max)
            * f
            + px;
        for kx in ks(view.camera.wrap_x) {
            for ky in ks(view.camera.wrap_y) {
                let b = base + egui::vec2(kx as f32 / uvpp[0], ky as f32 / uvpp[1]);
                if !Rect::from_center_size(b, egui::Vec2::splat(2.0 * extent)).intersects(view.rect) {
                    continue;
                }
                let glyphs = l
                    .glyphs
                    .iter()
                    .map(|g| GlyphPlacement {
                        ch: g.ch,
                        center: b + egui::vec2(g.pos[0] - l.anchor[0], g.pos[1] - l.anchor[1]) * f,
                        angle: g.angle,
                    })
                    .collect();
                out.push(LabelPlacement { realm: l.realm, name: l.name.clone(), glyphs, px, opacity, offshore: l.offshore });
            }
        }
    }
    out
}

/// `galley` を中心 `center` で `angle` 回して、白いハロー → 暗いインクの順に描く。`size` は見た目の大きさ。
fn paint_with_halo(painter: &Painter, galley: Arc<egui::Galley>, size: egui::Vec2, center: Pos2, angle: f32, px: f32, opacity: f32) {
    let r = halo_radius(px);
    let d = r * std::f32::consts::FRAC_1_SQRT_2;
    let offsets = [(r, 0.0), (-r, 0.0), (0.0, r), (0.0, -r), (d, d), (d, -d), (-d, d), (-d, -d)];
    let shape = |pos: Pos2, color: Color32| {
        egui::epaint::TextShape::new(pos, galley.clone(), color)
            .with_override_text_color(color)
            .with_opacity_factor(opacity)
            .with_angle(angle)
    };
    // 回転は左上を軸にするので、中心が `center` に来るよう左上を回して置く。
    let rot = egui::emath::Rot2::from_angle(angle);
    let top_left = center - rot * (size * 0.5);
    for (dx, dy) in offsets {
        painter.add(shape(top_left + egui::vec2(dx, dy), theme::MAP_LABEL_HALO));
    }
    painter.add(shape(top_left, theme::MAP_LABEL_INK));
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

/// 国名を 1 行で描く (共有カード)。中心回転、白いハロー → 暗いインク。
pub fn paint_label(painter: &Painter, name: &str, center: Pos2, angle: f32, px: f32, opacity: f32) {
    let galley = label_galley(painter, name, px);
    // 字間は最後の字の後ろにも付くので、その分だけ見た目の中心を補う。
    let size = galley.rect.size() - egui::vec2(px * TRACKING, 0.0);
    paint_with_halo(painter, galley, size, center, angle, px, opacity);
}

/// 字を 1 つ描く (中心回転、白いハロー → 暗いインク)。
pub fn paint_glyph(painter: &Painter, ch: char, center: Pos2, angle: f32, px: f32, opacity: f32) {
    let galley = painter.layout_no_wrap(ch.to_string(), theme::map_label_font(px), theme::MAP_LABEL_INK);
    let size = galley.rect.size();
    paint_with_halo(painter, galley, size, center, angle, px, opacity);
}

/// 国名ラベルを描く。描いた数を返す。
pub fn draw_country_labels(painter: &Painter, placements: &[LabelPlacement]) -> usize {
    for p in placements {
        for g in &p.glyphs {
            paint_glyph(painter, g.ch, g.center, g.angle, p.px, p.opacity);
        }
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

    /// 画面の大きさと、そこで使う最大の文字 (通常・圧縮)。
    const SCREENS: [((f32, f32), bool); 3] = [((1920.0, 1200.0), false), ((1280.0, 720.0), false), ((844.0, 390.0), true)];

    /// 拡大率 1 で地図全体が収まるときの、1 テクセルの px。
    fn fit_scale(world: &World, (w, h): (f32, f32)) -> f32 {
        (w / world.map_width as f32).min(h / world.map_height as f32)
    }

    fn opts(compact: bool) -> Options {
        Options { max_px: f64::from(if compact { MAX_PX_COMPACT } else { MAX_PX }) }
    }

    fn layout_at(world: &World, screen: (f32, f32), compact: bool, zoom: f32) -> (Layout, Vec<Rect>) {
        let terr = build_territory(world, &holder_table(world)).expect("領土");
        let (_, scale) = scale_bucket(fit_scale(world, screen) * zoom);
        let obstacles = obstacles_at(world, scale);
        (compute_layout(world, &terr, f64::from(scale), &obstacles, None, opts(compact)), obstacles)
    }

    fn holder_px(world: &World, layout: &Layout, p: [f32; 2]) -> RealmId {
        let (w, h) = (world.map_width as f32 * layout.scale, world.map_height as f32 * layout.scale);
        let (u, v) = ((p[0] / w).rem_euclid(1.0), (p[1] / h).rem_euclid(1.0));
        let pid = world.pick_province_uv(u, v);
        holder_table(world).get(usize::from(pid.0)).copied().unwrap_or(RealmId(0))
    }

    /// 置いた国名の検査: 部隊・要所・他の国名と重ならない、陸の上の字は自国の陸、海の字は他国の陸にない。
    fn check(world: &World, layout: &Layout, obstacles: &[Rect], what: &str) {
        let mut boxes: Vec<(RealmId, Rect)> = Vec::new();
        for l in &layout.labels {
            assert!(l.px >= MIN_PX - 1e-3, "{what} {}: {} px", l.name, l.px);
            assert_eq!(l.glyphs.len(), l.name.chars().count(), "{what} {}: 1 字ずつ", l.name);
            for g in &l.glyphs {
                // すき間を除いた字の箱。
                let b = glyph_box(g, l.px).shrink(GLYPH_PAD);
                for o in obstacles {
                    assert!(!o.shrink(OBSTACLE_PAD).intersects(b), "{what} {}: 「{}」が部隊・要所 {o:?} と重なる", l.name, g.ch);
                }
                for (r, other) in &boxes {
                    assert!(*r == l.realm || !other.intersects(b), "{what} {}: 他の国名と重なる", l.name);
                }
                let holder = holder_px(world, layout, g.pos);
                if l.offshore {
                    assert!(holder.0 == 0 || holder == l.realm, "{what} {}: 海の国名が他国の陸に", l.name);
                } else {
                    assert_eq!(holder, l.realm, "{what} {}: 「{}」が自国の陸の上", l.name, g.ch);
                }
                boxes.push((l.realm, b));
            }
        }
    }

    fn realms_with_land(world: &World) -> Vec<RealmId> {
        realms_in(&holder_table(world))
    }

    #[test]
    fn every_realm_gets_one_label_on_its_own_land_on_a_desktop_screen() {
        for dir in ["assets/prototype", "assets", "assets/examples/fictional_continent"] {
            let world = load(dir);
            let (layout, obstacles) = layout_at(&world, (1920.0, 1200.0), false, 1.0);
            check(&world, &layout, &obstacles, dir);
            let mut realms: Vec<RealmId> = layout.labels.iter().map(|l| l.realm).collect();
            realms.dedup();
            assert_eq!(realms.len(), layout.labels.len(), "{dir}: 1 陣営 1 ラベル");
            assert!(!layout.labels.is_empty(), "{dir}: ラベルがある");
            if dir == "assets/prototype" {
                for l in &layout.labels {
                    assert!(!l.offshore, "{dir} {}: 大きい画面では陸の上", l.name);
                }
            }
        }
    }

    /// 九州の陣営が北海道を、東日本が中日本の一部を占領した局面。
    fn occupied_prototype() -> World {
        let mut world = load("assets/prototype");
        let (ejp, kyu, cjp) = (realm_by_tag(&world, "EJP"), realm_by_tag(&world, "KYU"), realm_by_tag(&world, "CJP"));
        let n = world.provinces.len();
        let mut flipped = 0;
        for i in 0..n {
            let p = &world.provinces[i];
            if p.kind != ProvinceKind::Land || p.id.0 == 0 {
                continue;
            }
            let holder = world.top_realm(p.controller.unwrap_or_else(|| world.province_owner(p.id)));
            if p.name.contains("道") && holder == ejp {
                world.provinces[i].controller = Some(kyu);
            } else if holder == cjp && flipped < 3 {
                world.provinces[i].controller = Some(ejp);
                flipped += 1;
            }
        }
        world
    }

    #[test]
    fn labels_avoid_units_landmarks_and_each_other_on_every_screen_at_start_and_after_occupation() {
        for (state, world) in [("初期", load("assets/prototype")), ("占領後", occupied_prototype())] {
            let realms = realms_with_land(&world);
            for (screen, compact) in SCREENS {
                for zoom in [1.0, 2.0] {
                    let what = format!("{state} {}x{} 拡大 {zoom}", screen.0, screen.1);
                    let (layout, obstacles) = layout_at(&world, screen, compact, zoom);
                    assert!(!obstacles.is_empty(), "{what}: 部隊と要所がある");
                    check(&world, &layout, &obstacles, &what);
                    let placed: Vec<RealmId> = layout.labels.iter().map(|l| l.realm).collect();
                    for r in &realms {
                        assert!(placed.contains(r), "{what}: {:?} の国名がある ({:?})", world.realm(*r).map(|x| &x.name), layout.labels.iter().map(|l| &l.name).collect::<Vec<_>>());
                    }
                    eprintln!(
                        "{what}: {}",
                        layout.labels.iter().map(|l| format!("{} {:.0}px{}{}", l.name, l.px, if l.vertical { " 縦" } else { "" }, if l.offshore { " 海" } else { "" })).collect::<Vec<_>>().join(", ")
                    );
                }
            }
        }
    }

    #[test]
    fn a_split_realm_is_labelled_once_and_a_realm_without_land_gets_none() {
        let mut world = occupied_prototype();
        let kyu = realm_by_tag(&world, "KYU");
        let (layout, _) = layout_at(&world, (1920.0, 1200.0), false, 1.0);
        assert_eq!(layout.labels.iter().filter(|l| l.realm == kyu).count(), 1, "九州の陣営は 1 ラベル");
        let ejp = realm_by_tag(&world, "EJP");
        for p in world.provinces.iter_mut() {
            if p.controller == Some(kyu) {
                p.controller = Some(ejp);
            }
        }
        let (layout, _) = layout_at(&world, (1920.0, 1200.0), false, 1.0);
        assert!(layout.labels.iter().all(|l| l.realm != kyu), "支配地の無い陣営は出ない");
    }

    #[test]
    fn layouts_are_deterministic_cached_and_stay_put_when_far_away_units_move() {
        let mut world = load("assets/prototype");
        assert_eq!(layout_at(&world, (1280.0, 720.0), false, 1.0).0, layout_at(&world, (1280.0, 720.0), false, 1.0).0);
        let s = fit_scale(&world, (1280.0, 720.0));
        let a = layout_for(&world, s, false).expect("配置");
        let b = layout_for(&world, s * 1.01, false).expect("配置");
        assert!(Arc::ptr_eq(&a, &b), "同じ段・同じ領土なら計算し直さない");

        // 前の配置があれば、関係のない障害物が増えても動かない。障害物が字にかかった国名だけ動く。
        let terr = build_territory(&world, &holder_table(&world)).expect("領土");
        let (_, scale) = scale_bucket(s);
        let mut obstacles = obstacles_at(&world, scale);
        let first = compute_layout(&world, &terr, f64::from(scale), &obstacles, None, opts(false));
        obstacles.push(Rect::from_min_size(Pos2::new(1.0, 1.0), egui::vec2(4.0, 4.0)));
        let second = compute_layout(&world, &terr, f64::from(scale), &obstacles, Some(&first), opts(false));
        assert_eq!(first, second);
        let g = first.labels[0].glyphs[0];
        obstacles.push(Rect::from_center_size(Pos2::new(g.pos[0], g.pos[1]), egui::vec2(6.0, 6.0)));
        let third = compute_layout(&world, &terr, f64::from(scale), &obstacles, Some(&first), opts(false));
        assert_ne!(first.labels[0], third.labels[0], "字に障害物がかかった国名は動く");
        check(&world, &third, &obstacles, "障害物を足した後");

        let kyu = realm_by_tag(&world, "KYU");
        let i = world
            .provinces
            .iter()
            .position(|p| p.kind == ProvinceKind::Land && p.id.0 != 0 && p.controller.is_some_and(|c| c != kyu))
            .expect("九州以外の県");
        world.provinces[i].controller = Some(kyu);
        let c = layout_for(&world, s, false).expect("配置");
        assert!(!Arc::ptr_eq(&a, &c), "支配が変わったら計算し直す");
    }

    fn rect_pixels(w: i32, h: i32) -> Vec<(i32, i32)> {
        (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).collect()
    }

    #[test]
    fn spine_rules_horizontal_tilted_vertical_and_round() {
        // 横長: 主軸に沿う横書き (水平) と水平の横書き。縦書きはない。
        let wide = part_spines(&rect_pixels(40, 8), true);
        assert!(wide.iter().all(|s| !s.vertical));
        assert!(wide.iter().all(|s| s.e.1.abs() < 1e-9));
        // 縦長: 全角なら縦書きを最初に試す。ASCII の名前は縦書きなし。
        let tall = part_spines(&rect_pixels(8, 40), true);
        assert!(tall[0].vertical && tall[0].e.1 > 0.99, "上から下へ");
        assert!(part_spines(&rect_pixels(8, 40), false).iter().all(|s| !s.vertical));
        // 丸い塊は水平だけ。
        let round = part_spines(&rect_pixels(20, 20), true);
        assert_eq!(round.len(), 1);
        assert!(!round[0].vertical && round[0].e == (1.0, 0.0));
        // 斜め 45° の帯: 横書きは ±60° 以内なので主軸に沿う。縦書きは垂直から 45° 離れるので試さない。
        let diag: Vec<(i32, i32)> = (0..40).flat_map(|t| (0..6).map(move |k| (t + k, t - k))).collect();
        let sp = part_spines(&diag, true);
        assert!(sp.iter().all(|s| !s.vertical));
        let a = sp[0].e.1.atan2(sp[0].e.0).to_degrees();
        assert!((a - 45.0).abs() < 5.0, "主軸 {a}°");
        // 曲がりはサジッタ 12% まで。
        for s in sp.iter().chain(&wide).chain(&tall) {
            let l = s.u1 - s.u0;
            assert!(s.c.abs() * (l * 0.5).powi(2) <= MAX_SAGITTA * l + 1e-9);
        }
    }

    #[test]
    fn a_label_fills_its_spine_with_wide_letter_spacing() {
        let world = load("assets/prototype");
        let (layout, _) = layout_at(&world, (1920.0, 1200.0), false, 1.0);
        let big = layout.labels.iter().max_by(|a, b| a.px.total_cmp(&b.px)).expect("ラベル");
        let gaps: Vec<f32> = big
            .glyphs
            .windows(2)
            .map(|w| egui::vec2(w[1].pos[0] - w[0].pos[0], w[1].pos[1] - w[0].pos[1]).length())
            .collect();
        assert!(gaps.iter().all(|&g| g >= big.px * (1.0 + TRACKING) - 0.5), "{}: 字の送り {gaps:?}", big.name);
    }

    #[test]
    fn computation_is_fast_on_the_bundled_maps() {
        for dir in ["assets/prototype", "assets"] {
            let world = load(dir);
            let _ = anchors::display_anchors(&world);
            let t = std::time::Instant::now();
            let terr = build_territory(&world, &holder_table(&world)).expect("領土");
            let t_terr = t.elapsed().as_secs_f64() * 1e3;
            let mut worst: f64 = 0.0;
            for (screen, compact) in SCREENS {
                let (_, scale) = scale_bucket(fit_scale(&world, screen));
                let obstacles = obstacles_at(&world, scale);
                let t = std::time::Instant::now();
                let _ = compute_layout(&world, &terr, f64::from(scale), &obstacles, None, opts(compact));
                let ms = t.elapsed().as_secs_f64() * 1e3;
                eprintln!("{dir} {screen:?}: 配置 {ms:.1} ms");
                worst = worst.max(ms);
            }
            eprintln!("{dir}: 領土 {t_terr:.1} ms, 配置 最悪 {worst:.1} ms");
            assert!(t_terr < 2000.0 && worst < 2000.0, "{dir}: {t_terr} ms / {worst} ms");
        }
    }

    #[test]
    fn size_fade_halo_and_bucket_rules() {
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
        let sizes = sizes_from(48.0);
        assert_eq!(sizes[0], 48.0);
        let last = *sizes.last().expect("最小");
        assert!((12.0..12.0 / SIZE_STEP).contains(&last), "最小 {last}");
        assert!(sizes.windows(2).all(|w| w[1] < w[0]));
        let (b, s) = scale_bucket(0.586);
        assert!(s <= 0.586 && 0.586 < s * BUCKET_RATIO, "段 {b}: {s}");
        assert_eq!(scale_bucket(0.586).0, scale_bucket(0.586 * 1.0001).0);
    }
}
