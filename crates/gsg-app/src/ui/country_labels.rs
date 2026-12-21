//! M5c: 地図上の国名ラベル (HoI4 の地図の研究に基づく 3 版)。
//!
//! 1 行ルール: 「国名は自国の陸の主な塊 (海峡でつながる島も含む) に沿って大きく置く。部隊は国名の上に重ねて描く」。
//!
//! - 基準は実効支配 (`top_realm(controller)`、無主なら所有国)。1 陣営 1 ラベル。陸の塊のうち、隣接 (陸・海峡・運河)
//!   でつながり、端と端でつなぐと主軸が 1.25 倍以上長くなるものは 1 つの塊にまとめる (北海道と本州。四国はまとめない)。
//!   大きい順に 3 つまでを候補にし、ふつうは最大の塊に置く (DANIA がグリーンランドに出るのと同じ)。
//! - **背骨**: 塊の主軸 (2 次モーメント) を横切る帯ごとに陸の幅と中点を測り、幅の 2 乗で重みを付けた 2 次曲線で
//!   なぞる。曲がりは弦の 12% (サジッタ) まで。海峡の短い切れ目は背骨の途中としてつなぐ。
//! - **向き**: 国名は必ず横書き。背骨の接線に沿って 1 字ずつ回す (±90° まで。HoI4 の日本語・中国語表示と同じく、
//!   縦長の国でも字を回して軸に沿わせる)。字を立てて縦に並べる縦書きはしない。
//! - **大きさと字間**: 文字の高さは陸の幅の 72% まで、長さは背骨の 95% まで。字間を広げて背骨の 8 割を埋める
//!   (HoI4 の広い字間)。背骨ごとに置ける最大の大きさを探し、その大きさと 2 段下までの全候補から「良さ」が最大のものを選ぶ。
//!   良さ = 大きさ × (1 − マーカーに隠れる割合)² × 海に出た字・陸の外の隅・中心からのずれ・傾きの減点。
//! - **置ける条件**: 字の中心は自国の陸 (半分以上の字) か、いちばん近い陸が自国の海。他国の陸には字も四隅
//!   (字の 42%) もかけない。先に置いた国名には重ならない (回した箱で判定)。部隊のカウンターと要所のマーカーは
//!   国名の上に描くので、字 1 つの 45% までは重なってよい。小さな国から先に置く。
//! - **入りきらないとき**: 最小の大きさ (12 px) でも背骨より長い国名だけ、両端が自国の海へはみ出してよい。
//!   それでも置けない国名は出さない (海の上には置かない)。近づくと陸に出る。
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
use super::theme;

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
const MAX_HORIZONTAL_DEG: f64 = 90.0;
/// 背骨の曲がりの上限 (サジッタ / 弦)。
const MAX_SAGITTA: f64 = 0.12;
/// 横書きの傾き 90° あたりの減点 (水平に近いほど良い)。
const TILT_HANDICAP: f64 = 0.3;
/// 陸の中心線から直交方向にずれる減点 (ずれ = 陸の幅に対する割合)。
const PERP_HANDICAP: f64 = 0.6;
/// 背骨に沿って中心からずれる減点 (ずれ = 背骨の長さに対する割合)。
const SHIFT_HANDICAP: f64 = 0.2;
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
/// 字の箱の周りに空けるすき間 (px。ハローの分)。
const GLYPH_PAD: f32 = 3.0;
/// 字間の最小 (文字の大きさに対する割合)。1 行描き ([`paint_label`]) もこの字間。
pub const TRACKING: f32 = 0.12;
/// 字間の最大 (文字の大きさに対する割合)。
const MAX_TRACKING: f64 = 1.0;
/// 基準配置 (`canonical_scale`) で許容する最小の文字の高さ。小国も 1 箇所に固定し、遠景ではフェードで隠す。
const MIN_LAYOUT_PX: f64 = 5.0;
/// 画面上で完全に不透明になる最小の文字の大きさ (px)。
pub const MIN_PX: f32 = 12.0;
/// 画面上でこれ以下になると完全に透明になる文字の大きさ (px)。`MIN_FADE_PX..=MIN_PX` で滑らかにフェードする。
pub const MIN_FADE_PX: f32 = 8.0;
/// 基準配置 (`1920×1200`) の最大の文字の大きさ (px)。
pub const MAX_PX: f32 = 72.0;
/// 拡大時に描画する文字の大きさの上限 (px)。位置は変えず大きさだけ抑える。
const MAX_RENDER_PX: f32 = 144.0;
/// この拡大率までは不透明。
pub const FADE_START_ZOOM: f32 = 2.2;
/// この拡大率で消える (以上は描かない)。
pub const FADE_END_ZOOM: f32 = 4.2;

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
            fnv(&mut h, super::loc::realm_name_of(realm).as_bytes());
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
    /// セルの中心にある県 (`id_grid` の値)。
    pids: Vec<u16>,
    /// セルごとの、いちばん近い陸の支配陣営 (陸のセルはその陣営。海を 4 近傍で広げる。陸からはみ出す字の「自国の海」)。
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
        let mut pids = vec![0u16; gw * gh];
        for cy in 0..gh {
            let py = (cy * step + step / 2).min(h - 1);
            for cx in 0..gw {
                let px = (cx * step + step / 2).min(w - 1);
                let pid = world.id_grid[py * w + px];
                cells[cy * gw + cx] = table.get(usize::from(pid)).map_or(0, |r| r.0);
                pids[cy * gw + cx] = pid;
            }
        }
        let mut grid = Self { gw, gh, step, near: Vec::new(), cells, pids, wrap_x: world.wrap_x, wrap_y: world.wrap_y };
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
    /// 曲がりの係数 (1, 0.5, 0) ごとの弧長表 `(u, s)`。
    arcs: [Vec<(f64, f64)>; 3],
    /// `u0` / `u1` における弧長 `s` (`build_arcs` で事前計算)。
    s_u0: [f64; 3],
    s_u1: [f64; 3],
}

const CURVE_FACTORS: [f64; 3] = [1.0, 0.5, 0.0];

impl Spine {
    /// 横書きの背骨の、水平からの傾き (度)。
    fn tilt_deg(&self) -> f64 {
        self.e.1.abs().atan2(self.e.0.abs()).to_degrees()
    }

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

    /// `u` の位置の陸の幅 (いちばん近い帯。`bins` は `u` 昇順である前提)。
    fn width_at(&self, u: f64) -> f64 {
        if self.bins.is_empty() {
            return 0.0;
        }
        if !u.is_finite() {
            return self.bins[0].1;
        }
        let i = self.bins.partition_point(|b| b.0 < u);
        if i == 0 {
            self.bins[0].1
        } else if i >= self.bins.len() {
            self.bins[self.bins.len() - 1].1
        } else {
            let dl = (self.bins[i - 1].0 - u).abs();
            let dr = (self.bins[i].0 - u).abs();
            if dl <= dr { self.bins[i - 1].1 } else { self.bins[i].1 }
        }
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
        for k in 0..3 {
            self.s_u0[k] = self.s_at(k, self.u0);
            self.s_u1[k] = self.s_at(k, self.u1);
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

    /// 弧長表で `s → u` (呼出し列 `s` が非減少で、`*idx` を初回 `1` で初期化する前提のもと、`idx` を前進させて二分探索を省く)。
    fn u_at_from(&self, k: usize, s: f64, idx: &mut usize) -> f64 {
        let t = &self.arcs[k];
        let last = t.len() - 1;
        while *idx < last && t[*idx].1 < s {
            *idx += 1;
        }
        let i = (*idx).clamp(1, last);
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

/// 字の横書きの送り (全角 1.0、ASCII 0.62、半角の空白 0.3)。
fn advance_of(c: char) -> f64 {
    if c == ' ' {
        0.3
    } else if c.is_ascii() {
        0.62
    } else {
        1.0
    }
}

/// 文字幅の合計 (全角 = 1.0、ASCII = 0.62、空白 = 0.3、最小の字間 `0.12` を含む。文字の高さに対する倍率)。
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
    }
    out
}

/// 塊の主軸方向の長さ (セル)。
/// セル座標の並び。
type Cells = Vec<(i32, i32)>;

fn axis_length(pixels: &[(i32, i32)]) -> f64 {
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
    let theta = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let e = (theta.cos(), theta.sin());
    let (lo, hi) = pixels.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &(x, y)| {
        let u = (f64::from(x) - mx) * e.0 + (f64::from(y) - my) * e.1;
        (lo.min(u), hi.max(u))
    });
    hi - lo + 1.0
}

/// 海峡などの接続でつながる同じ陣営の塊を、縦に連なるとき (つなぐと主軸方向に 25% 以上伸びるとき) だけ 1 つにまとめる。
/// HoI4 で NORWAY がユトランドとスカンジナビアを 1 本でまたぐのと同じ。並んで横にあるだけの島 (四国など) はまとめない。
/// 戻り値は大きい順に `MAX_PARTS` 個まで。
fn merge_linked(world: &World, grid: &Grid, parts: Vec<Vec<(i32, i32)>>) -> Vec<Vec<(i32, i32)>> {
    if parts.len() < 2 {
        return parts;
    }
    let largest = parts[0].len() as f64;
    let rel = |p: &[(i32, i32)]| -> std::collections::BTreeSet<u16> {
        p.iter()
            .map(|&(x, y)| {
                let (cx, cy) = (x.rem_euclid(grid.gw as i32) as usize, y.rem_euclid(grid.gh as i32) as usize);
                grid.pids[cy * grid.gw + cx]
            })
            .collect()
    };
    let provinces: Vec<std::collections::BTreeSet<u16>> = parts.iter().map(|p| rel(p)).collect();
    let linked = |a: usize, b: usize| {
        provinces[a].iter().any(|&pa| world.adjacency().neighbors(gsg_core::ProvinceId(pa)).iter().any(|e| provinces[b].contains(&e.to.0)))
    };
    // (まとめた塊の番号, まとめた画素)。
    let mut groups: Vec<(Vec<usize>, Cells)> = Vec::new();
    let mut used = vec![false; parts.len()];
    for i in 0..parts.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut members = vec![i];
        let mut pixels = parts[i].clone();
        // 大きい順に、いまのまとまりとつながり、縦に連なる塊を足す。
        let mut grew = true;
        while grew {
            grew = false;
            for j in 0..parts.len() {
                if used[j] || (parts[j].len() as f64) < 0.08 * largest || !members.iter().any(|&m| linked(m, j)) {
                    continue;
                }
                let mut merged = pixels.clone();
                // 周期のある地図では、近い側の写しでつなぐ。
                let (ax, ay) = pixels[0];
                let shift = |(x, y): (i32, i32)| -> (i32, i32) {
                    let w = grid.gw as i32;
                    let h = grid.gh as i32;
                    let dx = if grid.wrap_x { ((x - ax + w / 2).rem_euclid(w)) - w / 2 + ax - x } else { 0 };
                    let dy = if grid.wrap_y { ((y - ay + h / 2).rem_euclid(h)) - h / 2 + ay - y } else { 0 };
                    (x + dx, y + dy)
                };
                merged.extend(parts[j].iter().map(|&p| shift(p)));
                if axis_length(&merged) >= 1.25 * axis_length(&pixels) {
                    pixels = merged;
                    members.push(j);
                    used[j] = true;
                    grew = true;
                }
            }
        }
        groups.push((members, pixels));
    }
    let mut out: Vec<Vec<(i32, i32)>> = groups.into_iter().map(|g| g.1).collect();
    out.sort_by_key(|p| std::cmp::Reverse(p.len()));
    out.truncate(MAX_PARTS);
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
fn spine_along(pixels: &[(i32, i32)], (mx, my): (f64, f64), e: (f64, f64)) -> Option<Spine> {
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
    // 使える区間: 幅が最大の 30% 以上の帯がいちばん長く続くところ。海峡などで細い帯や陸の無い帯が少しだけ
    // はさまるところ (帯の数の 1/5 まで) はつないで数える (海峡をまたぐ国名)。
    let mut oks: Vec<bool> = bins.iter().map(|b| b.is_some_and(|b| b.2 >= 0.3 * max_width)).collect();
    let bridge = (nb / 5).max(2);
    let mut last_ok: Option<usize> = None;
    for i in 0..nb {
        if oks[i] {
            if let Some(l) = last_ok {
                if i - l > 1 && i - l - 1 <= bridge {
                    for slot in oks.iter_mut().take(i).skip(l + 1) {
                        *slot = true;
                    }
                }
            }
            last_ok = Some(i);
        }
    }
    let (mut best, mut cur): ((usize, usize), Option<usize>) = ((0, 0), None);
    let mut found = false;
    for (i, _) in bins.iter().enumerate() {
        let ok = oks[i];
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
        arcs: [Vec::new(), Vec::new(), Vec::new()],
        s_u0: [0.0; 3],
        s_u1: [0.0; 3],
    };
    spine.build_arcs();
    Some(spine)
}

/// 塊 1 つの背骨 (主軸に沿う横書きと、水平の横書き)。並びは試す順。
fn part_spines(pixels: &[(i32, i32)]) -> Vec<Spine> {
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
        if tilt <= MAX_HORIZONTAL_DEG {
            out.extend(spine_along(pixels, (mx, my), e));
        }
    }
    out.extend(spine_along(pixels, (mx, my), (1.0, 0.0)));
    out
}

fn build_territory(world: &World, table: &[RealmId]) -> Option<Territory> {
    let grid = Grid::build(world, table)?;
    let mut shapes = Vec::new();
    for (r, pixel_parts) in realm_parts(&grid) {
        let pixel_parts = merge_linked(world, &grid, pixel_parts);
        let realm = RealmId(r);
        let Some(name) = super::loc::realm_name(world, realm).filter(|n| !n.is_empty()) else {
            continue;
        };
        let chars: Vec<char> = name.chars().collect();
        let advances = chars.iter().map(|&c| advance_of(c)).collect();
        let parts = pixel_parts
            .iter()
            .map(|px| Part { area: px.len(), spines: part_spines(px) })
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

struct Env<'a> {
    grid: &'a Grid,
    /// 1 セルが何 px か。
    cell_px: f64,
    /// 地図の大きさ (px)。
    map_px: (f64, f64),
    placed: Vec<Obb>,
}

impl Env<'_> {
    fn holder(&self, x: f64, y: f64) -> u16 {
        self.grid.at_cell(x / self.cell_px - 0.5, y / self.cell_px - 0.5)
    }

    fn near(&self, x: f64, y: f64) -> u16 {
        self.grid.near_cell(x / self.cell_px - 0.5, y / self.cell_px - 0.5)
    }

    /// 先に置いた国名 (避ける) に、字の回した箱が重なるか。
    fn hits_placed(&self, g: &PlacedGlyph, h: f32) -> bool {
        if self.placed.is_empty() {
            return false;
        }
        let o = Obb::of(g, h);
        let r = o.aabb;
        let nr = self.normalize(r);
        let (mx, my) = self.map_px;
        let shifts_x: &[f64] = if self.grid.wrap_x { &[0.0, -1.0, 1.0] } else { &[0.0] };
        let shifts_y: &[f64] = if self.grid.wrap_y { &[0.0, -1.0, 1.0] } else { &[0.0] };
        for &kx in shifts_x {
            for &ky in shifts_y {
                let t = nr.translate(egui::vec2((kx * mx) as f32, (ky * my) as f32));
                let delta = t.center() - r.center();
                let moved = o.translated(delta);
                if self.placed.iter().any(|p| p.aabb.intersects(t) && p.overlaps(&moved)) {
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

/// 字の回した箱 (+ すき間)。国名どうしの重なりを調べる。
#[derive(Clone, Copy, Debug)]
struct Obb {
    c: Pos2,
    hx: f32,
    hy: f32,
    axes: [egui::Vec2; 2],
    aabb: Rect,
}

impl Obb {
    fn of(g: &PlacedGlyph, h: f32) -> Self {
        let c = Pos2::new(g.pos[0], g.pos[1]);
        let hx = 0.5 * g.w + GLYPH_PAD;
        let hy = 0.5 * h + GLYPH_PAD;
        let (s, cs) = g.angle.sin_cos();
        let axes = [egui::vec2(cs, s), egui::vec2(-s, cs)];
        let ex = hx * cs.abs() + hy * s.abs();
        let ey = hx * s.abs() + hy * cs.abs();
        let aabb = Rect::from_center_size(c, egui::vec2(2.0 * ex, 2.0 * ey));
        Obb { c, hx, hy, axes, aabb }
    }

    fn translated(&self, delta: egui::Vec2) -> Self {
        let c = self.c + delta;
        Obb { c, hx: self.hx, hy: self.hy, axes: self.axes, aabb: Rect::from_center_size(c, self.aabb.size()) }
    }

    /// 分離軸で調べる。
    fn overlaps(&self, o: &Obb) -> bool {
        let d = o.c - self.c;
        let (a, b) = (self.axes, o.axes);
        let radius = |ob: &Obb, ax: [egui::Vec2; 2], n: egui::Vec2| ob.hx * ax[0].dot(n).abs() + ob.hy * ax[1].dot(n).abs();
        a.iter().chain(b.iter()).all(|&n| d.dot(n).abs() < radius(self, a, n) + radius(o, b, n))
    }
}

/// 陸に置く字 1 つの見立て。
#[derive(Clone, Copy, Debug, Default)]
struct GlyphEval {
    /// 字の中心が自国の陸の上か (そうでなければ自国の海)。
    land: bool,
    /// 字の四隅のうち、自国の陸にないものの数。
    corners_out: u8,
}

/// 陸に置く字 1 つを調べる。他国の陸にかかる字、先に置いた国名に重なる字は `None`。
/// 部隊カウンターや要所マーカーは国名の上に描くため障害物にせず、ズームや部隊移動で国名を揺らさない。
fn glyph_eval(env: &Env<'_>, realm: u16, g: &PlacedGlyph, h: f32) -> Option<GlyphEval> {
    let (x, y) = (f64::from(g.pos[0]), f64::from(g.pos[1]));
    let center = env.holder(x, y);
    let foreign = |r: u16| r != 0 && r != realm;
    let land = center == realm;
    // 陸にない字は「自国の海」(いちばん近い陸が自国) に置く。
    if !land && (foreign(center) || !env.inside_map(x, y) || env.near(x, y) != realm) {
        return None;
    }
    // セルの粗さで国境をまたがないよう、中心の周り半セルにも他国の陸がないこと。
    let half = 0.5 * env.cell_px;
    if [(-half, 0.0), (half, 0.0), (0.0, -half), (0.0, half)].iter().any(|&(dx, dy)| foreign(env.holder(x + dx, y + dy))) {
        return None;
    }
    let (s, c) = (f64::from(g.angle).sin(), f64::from(g.angle).cos());
    let (hw, hh) = (CORNER * f64::from(g.w), CORNER * f64::from(h));
    let mut corners_out = 0u8;
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        let (dx, dy) = (sx * hw, sy * hh);
        let r = env.holder(x + dx * c - dy * s, y + dx * s + dy * c);
        if foreign(r) {
            return None;
        }
        corners_out += u8::from(r != realm);
    }
    if env.hits_placed(g, h) {
        return None;
    }
    Some(GlyphEval { land, corners_out })
}

/// 陸に置く国名の、陸の上にあるべき字の数 (2 字までは全部、それより長ければ半分以上)。
fn land_needed(n: usize) -> usize {
    if n <= 2 { n } else { n.div_ceil(2) }
}

/// 陸の上の候補の並び (曲がり・字間・中心のずれ・直交方向のずれの段)。罰点の小さい順。
fn candidate_order() -> &'static [(usize, usize, f64, f64)] {
    static ORDER: std::sync::OnceLock<Vec<(usize, usize, f64, f64)>> = std::sync::OnceLock::new();
    ORDER.get_or_init(|| {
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
        v.sort_by(|a, b| cand_factor(*b).total_cmp(&cand_factor(*a)));
        v
    })
}

/// 候補の書き方による良さの倍率: 曲げるほど・字間を広げるほど・中心からずれるほど下がる。
fn cand_factor((k, t, shift, perp): (usize, usize, f64, f64)) -> f64 {
    (1.0 - 0.04 * (0.35 * k as f64 + 0.5 * t as f64)) * (1.0 - PERP_HANDICAP * perp.abs()) * (1.0 - SHIFT_HANDICAP * shift.abs())
}

/// 背骨・大きさ・候補 1 つで、陸の上に字を並べる。置ける条件を満たさなければ `None`。
/// 成功時は `buf` に全字が入る (失敗時は途中の字が残る場合がある)。
fn try_place(
    env: &Env<'_>,
    shape: &RealmShape,
    spine: &Spine,
    h: f64,
    (k, t, shift, perp): (usize, usize, f64, f64),
    buf: &mut Vec<PlacedGlyph>,
) -> Option<PlaceStats> {
    buf.clear();
    let cell = env.cell_px;
    let n = shape.chars.len();
    let glyphs_len: f64 = shape.advances.iter().map(|&a| a * h).sum();
    let span_arc = (spine.s_u1[k] - spine.s_u0[k]) * cell;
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
    // 背骨より長い国名は置かない。ただし最小の大きさでも入りきらない小さな国だけは、両端が自国の海へはみ出してよい。
    if free < -0.05 * total && h > MIN_LAYOUT_PX + 1e-6 {
        return None;
    }
    let mid = 0.5 * (spine.s_u0[k] + spine.s_u1[k]) * cell + shift * free.max(0.0);
    let u_mid = spine.u_at(k, mid / cell);
    let width = spine.width_at(u_mid) * cell;
    let d = perp * width;
    let kf = CURVE_FACTORS[k];
    let mut s = mid - 0.5 * total;
    let h32 = h as f32;
    let (mut water, mut corners_out) = (0usize, 0usize);
    let mut arc_idx = 1usize;
    for (i, &ch) in shape.chars.iter().enumerate() {
        let adv_i = shape.advances[i] * h;
        let sc = s + 0.5 * adv_i;
        s += adv_i + gap;
        let u = spine.u_at_from(k, sc / cell, &mut arc_idx);
        let p = spine.point(u, kf, d / cell);
        let tangent = spine.tangent_angle(u, kf);
        let angle = tangent;
        let g = PlacedGlyph {
            ch,
            pos: [((p.0 + 0.5) * cell) as f32, ((p.1 + 0.5) * cell) as f32],
            angle: angle as f32,
            w: adv_i as f32,
        };
        let e = glyph_eval(env, shape.realm.0, &g, h32)?;
        if !e.land {
            water += 1;
            if water > n - land_needed(n) {
                return None;
            }
        }
        corners_out += usize::from(e.corners_out);
        buf.push(g);
    }
    let nf = n.max(1) as f64;
    let stats = PlaceStats { water: water as f64 / nf, outside: corners_out as f64 / (4.0 * nf) };
    Some(stats)
}

/// 候補 1 つの、海に出た字・陸の外の隅の割合。
#[derive(Clone, Copy, Debug)]
struct PlaceStats {
    water: f64,
    outside: f64,
}

/// 大きさの候補 (`start` から 0.9 倍ずつ、最後は必ず `MIN_LAYOUT_PX`)。
fn sizes_from(start: f64) -> Vec<f64> {
    let min = MIN_LAYOUT_PX;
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
    let mut best: Option<(PlacedLabel, f64)> = None;
    for pi in parts {
        let floor = best.as_ref().map_or(f64::NEG_INFINITY, |b| b.1 * 1.15);
        let Some(found) = search_part(env, shape, &shape.parts[pi], em_min, opts, order, floor) else {
            continue;
        };
        if best.as_ref().is_none_or(|b| found.1 > b.1 * 1.15) {
            best = Some(found);
        }
    }
    best.map(|b| b.0)
}

/// 周期境界を考慮して 2 つの矩形が交差するか (f64 で計算。非有限・NaN・`period <= 0.0` は保守的に `true`)。
fn rects_intersect_periodic(a: Rect, b: Rect, map_px: (f64, f64), wrap_x: bool, wrap_y: bool) -> bool {
    let (ax0, ay0, ax1, ay1) = (f64::from(a.min.x), f64::from(a.min.y), f64::from(a.max.x), f64::from(a.max.y));
    let (bx0, by0, bx1, by1) = (f64::from(b.min.x), f64::from(b.min.y), f64::from(b.max.x), f64::from(b.max.y));
    if !(ax0.is_finite() && ay0.is_finite() && ax1.is_finite() && ay1.is_finite()
        && bx0.is_finite() && by0.is_finite() && bx1.is_finite() && by1.is_finite())
        || (wrap_x && (!map_px.0.is_finite() || map_px.0 <= 0.0))
        || (wrap_y && (!map_px.1.is_finite() || map_px.1 <= 0.0))
    {
        return true;
    }
    let axis = |a_min: f64, a_max: f64, b_min: f64, b_max: f64, period: f64, wrap: bool| -> bool {
        if !wrap {
            return a_min <= b_max && b_min <= a_max;
        }
        let half_sum = 0.5 * (a_max - a_min) + 0.5 * (b_max - b_min);
        if half_sum >= 0.5 * period {
            true
        } else {
            let ca = 0.5 * (a_min + a_max);
            let cb = 0.5 * (b_min + b_max);
            let d = (ca - cb).rem_euclid(period);
            d.min(period - d) <= half_sum
        }
    };
    axis(ax0, ax1, bx0, bx1, map_px.0, wrap_x) && axis(ay0, ay1, by0, by1, map_px.1, wrap_y)
}

/// 陣営の国名が出うる範囲 (px): 全背骨の到達域 (`perp`・最小サイズ海はみ出し・曲線頂点を含む) を保守的に包含する。
fn shape_bounds(shape: &RealmShape, cell_px: f64, opts: Options) -> Rect {
    let h_eff = opts.max_px.max(MIN_LAYOUT_PX);
    let adv_sum: f64 = shape.advances.iter().copied().sum();
    let n = shape.chars.len();
    let total_min_max = MIN_LAYOUT_PX * (adv_sum + f64::from(TRACKING) * n.saturating_sub(1) as f64);
    let cell = cell_px.max(1e-9);
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for part in &shape.parts {
        for spine in &part.spines {
            let max_span = (0..3).map(|k| spine.s_u1[k] - spine.s_u0[k]).fold(0.0_f64, f64::max);
            let b_reach = (0.526 * max_span).max(0.5 * total_min_max / cell);
            let u_lo = spine.u0 - b_reach;
            let u_hi = spine.u1 + b_reach;
            let (mut v_min, mut v_max) = (f64::INFINITY, f64::NEG_INFINITY);
            for &kf in &CURVE_FACTORS {
                for u in [u_lo, u_hi] {
                    let v = spine.v(u, kf);
                    v_min = v_min.min(v);
                    v_max = v_max.max(v);
                }
                let q2 = kf * spine.c;
                if q2 != 0.0 {
                    let u_star = -spine.b / (2.0 * q2);
                    if u_lo <= u_star && u_star <= u_hi {
                        let v = spine.v(u_star, kf);
                        v_min = v_min.min(v);
                        v_max = v_max.max(v);
                    }
                }
            }
            let v_lo = v_min - 0.33 * spine.max_width;
            let v_hi = v_max + 0.33 * spine.max_width;
            for u in [u_lo, u_hi] {
                for v in [v_lo, v_hi] {
                    let gx = spine.origin.0 + u * spine.e.0 + v * spine.n.0;
                    let gy = spine.origin.1 + u * spine.e.1 + v * spine.n.1;
                    let px = (gx + 0.5) * cell_px;
                    let py = (gy + 0.5) * cell_px;
                    x0 = x0.min(px);
                    y0 = y0.min(py);
                    x1 = x1.max(px);
                    y1 = y1.max(py);
                }
            }
        }
    }
    let pad = 2.0 * h_eff + f64::from(GLYPH_PAD) + cell_px;
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite() && pad.is_finite()) {
        return Rect::EVERYTHING;
    }
    Rect::from_min_max(
        Pos2::new((x0 - pad) as f32, (y0 - pad) as f32),
        Pos2::new((x1 + pad) as f32, (y1 + pad) as f32),
    )
}

/// 候補の良さ: 大きいほど・中心に近いほど良く、海に出るほど・陸からはみ出るほど・傾きが大きいほど悪い。
fn quality(h: f64, st: PlaceStats, spine: &Spine, cand: (usize, usize, f64, f64)) -> f64 {
    upper_quality(h, spine, cand) * (1.0 - st.water) * (1.0 - 0.4 * st.outside)
}

/// 良さの上限 (海にも出ず、隅も陸に収まるとき)。これ以下の候補は試すまでもない。
fn upper_quality(h: f64, spine: &Spine, cand: (usize, usize, f64, f64)) -> f64 {
    h * cand_factor(cand) * spine_family(spine)
}

/// 書き方による良さの倍率: 傾くほど少し割り引く。
fn spine_family(spine: &Spine) -> f64 {
    1.0 - TILT_HANDICAP * (spine.tilt_deg() / 90.0)
}

/// 塊 1 つの陸の上で、いちばん良い配置と、その良さ。
/// 背骨ごとに置ける最大の大きさを二分探索で求め、その大きさと 2 段下までの全候補から良さが最大のものを選ぶ。
fn search_part(env: &Env<'_>, shape: &RealmShape, part: &Part, em_min: f64, opts: Options, order: &[(usize, usize, f64, f64)], floor: f64) -> Option<(PlacedLabel, f64)> {
    let cell = env.cell_px;
    // 背骨ごとの大きさの上限 (陸の幅の 72%、背骨の 95%、画面の上限)。
    let caps: Vec<f64> = part
        .spines
        .iter()
        .map(|s| {
            (HEIGHT_OF_WIDTH * s.max_width * cell).min(LENGTH_OF_SPAN * (s.u1 - s.u0) * cell / em_min).min(opts.max_px).max(MIN_LAYOUT_PX)
        })
        .collect();
    // 背骨ごとに、置ける最大の大きさを二分探索で探し (小さいほど置きやすい)、その大きさと 2 段下までの全候補から選ぶ。
    let mut best: Option<(PlacedLabel, f64)> = None;
    let mut buf: Vec<PlacedGlyph> = Vec::with_capacity(shape.chars.len());
    // `floor` 以下、またはいまの最良以下にしかならない背骨・大きさ・候補は試さない (結果は変わらない)。
    let beaten = |bound: f64, best: &Option<(PlacedLabel, f64)>| bound <= floor || best.as_ref().is_some_and(|b| bound <= b.1 + 1e-9);
    for (spine, &cap) in part.spines.iter().zip(&caps) {
        let fam = spine_family(spine);
        if beaten(cap * fam, &best) {
            continue;
        }
        let sizes = sizes_from(cap);
        let (mut lo, mut hi) = (0usize, sizes.len());
        let mut first = None;
        let mut witness: Option<(usize, usize, Vec<PlacedGlyph>, PlaceStats)> = None;
        while lo < hi {
            let mid = (lo + hi) / 2;
            // この大きさで勝てないなら、より小さくても勝てない。置けるかを確かめずに小さい側を捨てる。
            if beaten(sizes[mid] * fam, &best) {
                first = Some(mid);
                witness = None;
                hi = mid;
                continue;
            }
            let mut found = None;
            for (ci, &cand) in order.iter().enumerate() {
                if let Some(st) = try_place(env, shape, spine, sizes[mid], cand, &mut buf) {
                    found = Some((ci, st));
                    break;
                }
            }
            if let Some((ci, st)) = found {
                first = Some(mid);
                witness = Some((mid, ci, buf.clone(), st));
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        let Some(first) = first else {
            continue;
        };
        for (offset, &h) in sizes.iter().skip(first).take(3).enumerate() {
            if beaten(h * fam, &best) {
                break;
            }
            let start_ci = if offset == 0 {
                if let Some((_, w_ci, w_glyphs, w_st)) = witness.take().filter(|w| w.0 == first) {
                    let cand = order[w_ci];
                    if !beaten(upper_quality(h, spine, cand), &best) {
                        let q = quality(h, w_st, spine, cand);
                        if best.as_ref().is_none_or(|b| q > b.1 + 1e-9) {
                            best = Some((finish(shape, h, w_glyphs), q));
                        }
                    }
                    w_ci + 1
                } else {
                    0
                }
            } else {
                0
            };
            for &cand in &order[start_ci..] {
                if beaten(upper_quality(h, spine, cand), &best) {
                    break;
                }
                if let Some(st) = try_place(env, shape, spine, h, cand, &mut buf) {
                    let q = quality(h, st, spine, cand);
                    if best.as_ref().is_none_or(|b| q > b.1 + 1e-9) {
                        best = Some((finish(shape, h, buf.clone()), q));
                    }
                }
            }
        }
    }
    best
}

fn finish(shape: &RealmShape, h: f64, glyphs: Vec<PlacedGlyph>) -> PlacedLabel {
    let (first, last) = (glyphs[0].pos, glyphs[glyphs.len() - 1].pos);
    PlacedLabel {
        realm: shape.realm,
        name: shape.name.clone(),
        px: h as f32,
        anchor: [0.5 * (first[0] + last[0]), 0.5 * (first[1] + last[1])],
        glyphs,
    }
}

/// 領土だけから決まる基準配置を求める (障害物・ズーム・画面サイズに依存させない)。
fn compute_layout(world: &World, territory: &Territory, scale: f64, opts: Options) -> Layout {
    let grid = &territory.grid;
    let cell_px = grid.step as f64 * scale;
    let mut env = Env {
        grid,
        cell_px,
        map_px: (f64::from(world.map_width) * scale, f64::from(world.map_height) * scale),
        placed: Vec::new(),
    };
    let order = candidate_order();
    let mut labels = Vec::new();
    // 小さな国から置く (置ける場所が少ないので)。大きな国は残りの場所でも大きく置ける。
    let mut shapes: Vec<&RealmShape> = territory.shapes.iter().collect();
    shapes.sort_by_key(|s| (s.parts.iter().map(|p| p.area).sum::<usize>(), s.realm));
    for shape in shapes {
        // この陣営の近くの既置国名だけを見る (周期のある地図も `rects_intersect_periodic` で判定)。
        let near = shape_bounds(shape, cell_px, opts);
        let keep = |r: &Rect| rects_intersect_periodic(near, *r, env.map_px, grid.wrap_x, grid.wrap_y);
        let local = Env {
            grid,
            cell_px,
            map_px: env.map_px,
            placed: env.placed.iter().filter(|o| keep(&o.aabb)).copied().collect(),
        };
        if let Some(label) = search_land(&local, shape, opts, order) {
            debug_assert!(
                label.glyphs.iter().all(|g| rects_intersect_periodic(near, Obb::of(g, label.px).aabb, env.map_px, grid.wrap_x, grid.wrap_y)),
                "shape_bounds が配置された字を包含していない: {}",
                label.name
            );
            env.placed.extend(label.glyphs.iter().map(|g| Obb::of(g, label.px)));
            labels.push(label);
        }
    }
    labels.sort_by_key(|l| l.realm);
    Layout { scale: scale as f32, labels }
}

// ---------------------------------------------------------------------------
// 基準配置のキャッシュ (領土が変わったときだけ作り直す)
// ---------------------------------------------------------------------------

/// 地図全体が `1920×1200` に収まる基準スケール。全ズーム・全解像度でこの配置をそのまま拡縮して描く。
fn canonical_scale(world: &World) -> f64 {
    (1920.0 / f64::from(world.map_width.max(1))).min(1200.0 / f64::from(world.map_height.max(1)))
}

/// 再生中のラベル再構築の最小間隔 (秒)。
const PLAYBACK_REBUILD_INTERVAL_SEC: f64 = 0.25;

type CacheIdentity = (u64, u32, u32, bool, bool, super::loc::Lang, usize);

fn cache_identity(world: &World) -> CacheIdentity {
    (
        world.asset_data_hash(),
        world.map_width,
        world.map_height,
        world.wrap_x,
        world.wrap_y,
        super::loc::active_lang(),
        super::loc::active_table_ptr(),
    )
}

#[derive(Default)]
struct Cache {
    territory: Option<(u64, Option<Arc<Territory>>)>,
    layout: Option<(u64, Arc<Layout>)>,
    identity: Option<CacheIdentity>,
    last_rebuild_time: Option<f64>,
}

thread_local! {
    /// GUI は 1 スレッドで描く。
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

#[cfg(test)]
fn reset_cache() {
    CACHE.with(|c| *c.borrow_mut() = Cache::default());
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
        c.layout = None;
        (key, t)
    })
}

/// 領土だけから決まる基準配置。`ui_time` が `Some(now)` のときは再生中間引きを行う
/// (同一 `identity` かつ間隔内なら `holder_table` / `territory_key` をスキップして既存キャッシュを即返す)。
pub fn canonical_layout_throttled(world: &World, ui_time: Option<f64>) -> Option<Arc<Layout>> {
    let ident = cache_identity(world);
    if let Some(now) = ui_time {
        let hit = CACHE.with(|c| {
            let c = c.borrow();
            if c.identity == Some(ident)
                && c.layout.is_some()
                && now.is_finite()
                && c.last_rebuild_time.is_some_and(|prev| now >= prev && now - prev < PLAYBACK_REBUILD_INTERVAL_SEC)
            {
                c.layout.as_ref().map(|(_, l)| l.clone())
            } else {
                None
            }
        });
        if let Some(layout) = hit {
            return Some(layout);
        }
        let (tkey, terr) = territory(world);
        let Some(terr) = terr else {
            CACHE.with(|c| {
                let mut c = c.borrow_mut();
                c.identity = Some(ident);
                c.last_rebuild_time = now.is_finite().then_some(now);
            });
            return None;
        };
        return CACHE.with(|c| {
            let existing = c.borrow().layout.as_ref().filter(|(k, _)| *k == tkey).map(|(_, l)| l.clone());
            if let Some(layout) = existing {
                let mut c = c.borrow_mut();
                c.identity = Some(ident);
                c.last_rebuild_time = now.is_finite().then_some(now);
                return Some(layout);
            }
            let scale = canonical_scale(world);
            let opts = Options { max_px: f64::from(MAX_PX) };
            let layout = Arc::new(compute_layout(world, &terr, scale, opts));
            let mut c = c.borrow_mut();
            c.layout = Some((tkey, layout.clone()));
            c.identity = Some(ident);
            c.last_rebuild_time = now.is_finite().then_some(now);
            Some(layout)
        });
    }
    let (tkey, terr) = territory(world);
    let terr = terr?;
    CACHE.with(|c| {
        if let Some((k, l)) = c.borrow().layout.as_ref() {
            if *k == tkey {
                return Some(l.clone());
            }
        }
        let scale = canonical_scale(world);
        let opts = Options { max_px: f64::from(MAX_PX) };
        let layout = Arc::new(compute_layout(world, &terr, scale, opts));
        let mut c = c.borrow_mut();
        c.layout = Some((tkey, layout.clone()));
        c.identity = Some(ident);
        c.last_rebuild_time = None;
        Some(layout)
    })
}

/// 領土だけから決まる基準配置。ズーム・パン・画面サイズ・部隊の移動では一切再計算せず、位置が動かない。
pub fn canonical_layout(world: &World) -> Option<Arc<Layout>> {
    canonical_layout_throttled(world, None)
}

// ---------------------------------------------------------------------------
// 共有カード (最終勢力図。基準配置をそのまま拡縮する)
// ---------------------------------------------------------------------------

/// 地図を 1 テクセル `scale` px で描く画像 (共有カードの最終勢力図) に置く国名。座標は `scale` 基準の px。
pub fn labels_at_scale(world: &World, scale: f32, max_px: f32) -> Vec<PlacedLabel> {
    let Some(layout) = canonical_layout(world) else {
        return Vec::new();
    };
    let k = scale / layout.scale;
    layout
        .labels
        .iter()
        .filter_map(|l| {
            let scaled_px = l.px * k;
            if scaled_px < MIN_PX - 1e-3 {
                return None;
            }
            Some(PlacedLabel {
                realm: l.realm,
                name: l.name.clone(),
                px: scaled_px.min(max_px),
                anchor: [l.anchor[0] * k, l.anchor[1] * k],
                glyphs: l
                    .glyphs
                    .iter()
                    .map(|g| PlacedGlyph {
                        ch: g.ch,
                        pos: [g.pos[0] * k, g.pos[1] * k],
                        angle: g.angle,
                        w: g.w * k,
                    })
                    .collect(),
            })
        })
        .collect()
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

/// 画面上の文字の大きさに対する不透明度 (`MIN_FADE_PX` 以下は 0、`MIN_PX` 以上は 1、その間は滑らかに補間)。
pub fn size_opacity(raw_px: f32) -> f32 {
    if raw_px <= MIN_FADE_PX {
        0.0
    } else if raw_px >= MIN_PX {
        1.0
    } else {
        (raw_px - MIN_FADE_PX) / (MIN_PX - MIN_FADE_PX)
    }
}

/// 生の文字の大きさ (px) を画面の上限で切る。最小 (`12 px`) 未満なら出さない (`None`)。
#[cfg(test)]
pub fn clamp_px(raw_px: f32, max_px: f32) -> Option<f32> {
    (raw_px >= MIN_PX - 1e-3).then(|| raw_px.min(max_px))
}

/// 字を太らせる幅 (`clamp(px * 0.02, 0.5, 1)`)。インクを周りにこの幅だけずらして重ねて描く
/// (地図の字は 1 種類の太さの書体なので、白い縁に負けないよう字そのものを太くする)。
pub fn ink_spread(px: f32) -> f32 {
    (px * 0.02).clamp(0.5, 1.0)
}

/// ハローの半径 = 太らせた字の外側に `clamp(px * 0.05 + 0.75, 1.5, 3)` px の白い縁 (cp11 で cp10 より太く)。
pub fn halo_radius(px: f32) -> f32 {
    ink_spread(px) + (px * 0.05 + 0.75).clamp(1.5, 3.0)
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
    /// その国の地図の色 (字と縁に少し混ぜて、地図が透けて見えるようにする)。
    pub land: Color32,
}

/// 画面の 1 ポイントに地図の何テクセルが映るかの逆数 (= 1 テクセルが何 px か)。
pub fn points_per_texel(view: &OverlayView<'_>) -> f32 {
    let uvpp = view.camera.uv_per_point(view.rect.size(), view.map_size)[0];
    1.0 / (uvpp * view.map_size.0.max(1) as f32).max(f32::EPSILON)
}

/// 画面に描く国名の一覧 (国家モードでのみ呼ぶ)。`ui_time` が `Some(now)` のときは再生中間引きを行う。
pub fn build_label_placements_throttled(view: &OverlayView<'_>, world: &World, ui_time: Option<f64>) -> Vec<LabelPlacement> {
    let zoom_op = zoom_opacity(view.camera.zoom);
    if zoom_op <= 0.0 {
        return Vec::new();
    }
    let Some(layout) = canonical_layout_throttled(world, ui_time) else {
        return Vec::new();
    };
    let s = points_per_texel(view);
    let f = s / layout.scale;
    let uvpp = view.camera.uv_per_point(view.rect.size(), view.map_size);
    let (mw, mh) = (world.map_width as f32 * layout.scale, world.map_height as f32 * layout.scale);
    let ks = |wrap: bool| if wrap { -2..=2 } else { 0..=0 };
    let mut out = Vec::new();
    for l in &layout.labels {
        let raw_px = l.px * f;
        let s_op = size_opacity(raw_px);
        if s_op <= 0.0 {
            continue;
        }
        let px = raw_px.min(MAX_RENDER_PX);
        let opacity = zoom_op * s_op;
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
                out.push(LabelPlacement { realm: l.realm, name: l.name.clone(), glyphs, px, opacity, land: super::realm_color(world, l.realm) });
            }
        }
    }
    out
}

/// 画面に描く国名の一覧 (国家モードでのみ呼ぶ)。拡大しすぎのときは空。
/// 基準配置の UV・角度を全ズーム・全画面で固定し、拡縮と滑らかなフェードだけで描画する。
#[cfg_attr(not(test), allow(dead_code))]
pub fn build_label_placements(view: &OverlayView<'_>, world: &World) -> Vec<LabelPlacement> {
    build_label_placements_throttled(view, world, None)
}

/// `color` に地図の色 `land` を `MAP_LABEL_SHOW_THROUGH` だけ混ぜる (α はそのまま)。`land` がなければそのまま。
pub fn show_through(color: Color32, land: Option<Color32>) -> Color32 {
    let Some(land) = land else {
        return color;
    };
    let t = theme::MAP_LABEL_SHOW_THROUGH;
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(mix(r, land.r()), mix(g, land.g()), mix(b, land.b()), a)
}

/// `galley` を中心 `center` で `angle` 回して、白いハロー → 太らせた暗いインクの順に描く。`size` は見た目の大きさ。
/// `tone` は (不透明度, 地図の色)。地図の色があれば字と縁にその色を少し混ぜる (地図の上の国名。共有カードは `None`)。
fn paint_with_halo(painter: &Painter, galley: Arc<egui::Galley>, size: egui::Vec2, center: Pos2, angle: f32, px: f32, (opacity, land): (f32, Option<Color32>)) {
    // 半径 r の円周上に n 個ずらす位置。縁が 2 px を超えると 8 方向では角が欠けて見えるので 16 方向にする。
    let ring = |r: f32| {
        let n = if r > 2.0 { 16 } else { 8 };
        (0..n).map(move |i| {
            let a = i as f32 * std::f32::consts::TAU / n as f32;
            (r * a.cos(), r * a.sin())
        })
    };
    let shape = |pos: Pos2, color: Color32| {
        egui::epaint::TextShape::new(pos, galley.clone(), color)
            .with_override_text_color(color)
            .with_opacity_factor(opacity)
            .with_angle(angle)
    };
    // 回転は左上を軸にするので、中心が `center` に来るよう左上を回して置く。
    let rot = egui::emath::Rot2::from_angle(angle);
    let top_left = center - rot * (size * 0.5);
    let (halo, ink) = (show_through(theme::MAP_LABEL_HALO, land), show_through(theme::MAP_LABEL_INK, land));
    for (dx, dy) in ring(halo_radius(px)) {
        painter.add(shape(top_left + egui::vec2(dx, dy), halo));
    }
    for (dx, dy) in ring(ink_spread(px)) {
        painter.add(shape(top_left + egui::vec2(dx, dy), ink));
    }
    painter.add(shape(top_left, ink));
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
    paint_with_halo(painter, galley, size, center, angle, px, (opacity, None));
}

/// 字を 1 つ描く (中心回転、白いハロー → 暗いインク)。
/// ピンチズーム時のフォントアトラス肥大化を防ぐため、フォントサイズだけ整数に丸める (中心座標は連続)。
pub fn paint_glyph(painter: &Painter, ch: char, center: Pos2, angle: f32, px: f32, opacity: f32, land: Option<Color32>) {
    let galley = painter.layout_no_wrap(ch.to_string(), theme::map_label_font(px.round().max(1.0)), theme::MAP_LABEL_INK);
    let size = galley.rect.size();
    paint_with_halo(painter, galley, size, center, angle, px, (opacity, land));
}

/// 国名ラベルを描く。描いた数を返す。
pub fn draw_country_labels(painter: &Painter, placements: &[LabelPlacement]) -> usize {
    for p in placements {
        for g in &p.glyphs {
            paint_glyph(painter, g.ch, g.center, g.angle, p.px, p.opacity, Some(p.land));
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

    /// 画面の大きさ (検査用)。
    const SCREENS: [(f32, f32); 3] = [(1920.0, 1200.0), (1280.0, 720.0), (844.0, 390.0)];

    /// 拡大率 1 で地図全体が収まるときの、1 テクセルの px。
    fn fit_scale(world: &World, (w, h): (f32, f32)) -> f32 {
        (w / world.map_width as f32).min(h / world.map_height as f32)
    }

    fn holder_px(world: &World, layout: &Layout, p: [f32; 2]) -> RealmId {
        let (w, h) = (world.map_width as f32 * layout.scale, world.map_height as f32 * layout.scale);
        let (u, v) = ((p[0] / w).rem_euclid(1.0), (p[1] / h).rem_euclid(1.0));
        let pid = world.pick_province_uv(u, v);
        holder_table(world).get(usize::from(pid.0)).copied().unwrap_or(RealmId(0))
    }

    /// 置いた国名の検査: 他の国名と重ならない、陸の上の字は自国の陸、海の字は他国の陸にない。
    fn check(world: &World, layout: &Layout, what: &str) {
        let mut placed: Vec<(RealmId, Obb)> = Vec::new();
        for l in &layout.labels {
            assert!(l.px >= MIN_LAYOUT_PX as f32 - 1e-3, "{what} {}: {} px", l.name, l.px);
            assert_eq!(l.glyphs.len(), l.name.chars().count(), "{what} {}: 1 字ずつ", l.name);
            let mut on_land = 0;
            for g in &l.glyphs {
                let o = Obb::of(g, l.px);
                for (r, other) in &placed {
                    assert!(*r == l.realm || !other.overlaps(&o), "{what} {}: 「{}」が他の国名と重なる", l.name, g.ch);
                }
                let holder = holder_px(world, layout, g.pos);
                assert!(holder.0 == 0 || holder == l.realm, "{what} {}: 「{}」が他国の陸の上", l.name, g.ch);
                on_land += usize::from(holder == l.realm);
                placed.push((l.realm, o));
            }
            assert!(on_land >= land_needed(l.glyphs.len()), "{what} {}: 陸の上の字が {on_land}", l.name);
        }
    }

    fn realms_with_land(world: &World) -> Vec<RealmId> {
        realms_in(&holder_table(world))
    }

    #[test]
    fn every_realm_gets_one_label_on_its_own_land_on_a_desktop_screen() {
        for dir in ["assets/prototype", "assets", "assets/examples/fictional_continent", "assets/japan_regions"] {
            let world = load(dir);
            let terr = build_territory(&world, &holder_table(&world)).expect("領土");
            let layout = compute_layout(&world, &terr, canonical_scale(&world), Options { max_px: f64::from(MAX_PX) });
            check(&world, &layout, dir);
            let mut realms: Vec<RealmId> = layout.labels.iter().map(|l| l.realm).collect();
            realms.dedup();
            assert_eq!(realms.len(), layout.labels.len(), "{dir}: 1 陣営 1 ラベル");
            assert!(!layout.labels.is_empty(), "{dir}: ラベルがある");
            if dir == "assets/prototype" {
                assert_eq!(layout.labels.len(), realms_with_land(&world).len(), "{dir}: 4 国とも陸の上に出る");
            }
            if dir == "assets/japan_regions" {
                assert_eq!(layout.labels.len(), 8, "{dir}: 8 陣営とも国名が出る");
            }
        }
    }

    /// i18n Step 3: 英語の国名 (`loc/en.json`。空白・ラテン文字を含む) でも、国名が他の国名や他国の陸と重ならない。
    /// JA ⇄ EN の切り替えでキャッシュが作り直され、名前が入れ替わる (領土は同じ)。
    #[test]
    fn english_realm_names_sit_on_own_land_apart_and_switching_language_rebuilds_the_cache() {
        use super::super::loc::{self, Lang};
        for dir in ["assets/prototype", "assets/examples/fictional_continent", "assets/japan_regions"] {
            let world = load(dir);
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(dir);
            let table = Arc::new(loc::load_scenario_loc(&root, Lang::En).expect("loc/en.json"));

            loc::set_active(Lang::Ja, &Arc::default());
            let ja_key = territory_key(&world, &holder_table(&world));
            let ja_names: Vec<String> = canonical_layout(&world).expect("日本語の配置").labels.iter().map(|l| l.name.clone()).collect();
            assert!(ja_names.iter().all(|n| !n.is_ascii()), "{dir}: 日本語の国名: {ja_names:?}");

            loc::set_active(Lang::En, &table);
            let en_key = territory_key(&world, &holder_table(&world));
            assert_ne!(ja_key, en_key, "{dir}: 言語が変われば領土のキーも変わる (キャッシュが無効になる)");
            let terr = build_territory(&world, &holder_table(&world)).expect("領土");
            let layout = compute_layout(&world, &terr, canonical_scale(&world), Options { max_px: f64::from(MAX_PX) });
            check(&world, &layout, dir);
            assert!(!layout.labels.is_empty(), "{dir}: 英語でもラベルが出る");
            if dir == "assets/prototype" {
                assert_eq!(layout.labels.len(), realms_with_land(&world).len(), "{dir}: 英語でも 4 国とも陸の上に出る");
            }
            if dir == "assets/japan_regions" {
                assert_eq!(layout.labels.len(), 8, "{dir}: 英語でも 8 陣営とも国名が出る");
            }
            for l in &layout.labels {
                assert!(l.name.is_ascii() && l.name.chars().all(|c| c.is_ascii_alphabetic() || c == ' '), "{dir}: {}", l.name);
                // 空白の字はあるが、字の送りは詰める (全角の空白にしない)。
                assert!(l.glyphs.iter().filter(|g| g.ch == ' ').all(|g| g.w < l.px * 0.5), "{dir}: {} の空白が広すぎる", l.name);
            }
            // 配置のキャッシュも英語に入れ替わる。
            let en_names: Vec<String> = canonical_layout(&world).expect("英語の配置").labels.iter().map(|l| l.name.clone()).collect();
            assert!(en_names.iter().all(|n| n.is_ascii()), "{dir}: {en_names:?}");
            assert_eq!(en_names.len(), layout.labels.len());

            loc::set_active(Lang::Ja, &Arc::default());
            let back: Vec<String> = canonical_layout(&world).expect("日本語の配置").labels.iter().map(|l| l.name.clone()).collect();
            assert_eq!(back, ja_names, "{dir}: 日本語へ戻せば元の配置");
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
    fn labels_sit_on_own_land_and_apart_on_every_screen_at_start_and_after_occupation() {
        for (state, world) in [("初期", load("assets/prototype")), ("占領後", occupied_prototype())] {
            let realms = realms_with_land(&world);
            let terr = build_territory(&world, &holder_table(&world)).expect("領土");
            let layout = compute_layout(&world, &terr, canonical_scale(&world), Options { max_px: f64::from(MAX_PX) });
            check(&world, &layout, state);
            for r in &realms {
                assert!(
                    layout.labels.iter().any(|l| l.realm == *r),
                    "{state}: {:?} の国名がある",
                    world.realm(*r).map(|x| &x.name)
                );
            }
            for screen in SCREENS {
                let s = fit_scale(&world, screen);
                let labels = labels_at_scale(&world, s * 2.0, MAX_PX);
                assert!(!labels.is_empty(), "{state} {}x{}: 2 倍では国名が出る", screen.0, screen.1);
            }
        }
    }

    #[test]
    fn label_uvs_and_angles_are_invariant_across_zoom_and_screens() {
        let world = load("assets/prototype");
        let map_size = (world.map_width, world.map_height);
        let baseline = |screen: (f32, f32), zoom: f32| -> BTreeMap<RealmId, Vec<([u32; 2], u32)>> {
            let mut cam = crate::camera::Camera2D { zoom, ..Default::default() };
            cam.center_on([0.5, 0.5]);
            let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(screen.0, screen.1));
            let view = OverlayView { camera: &cam, rect, map_size };
            let mut out = BTreeMap::new();
            for l in build_label_placements(&view, &world) {
                let pts = l
                    .glyphs
                    .iter()
                    .map(|g| {
                        let uv = cam.screen_to_uv(g.center, rect, map_size);
                        // 浮動小数の丸め誤差 (`1e-5`) を除いた UV と角度が完全に不変であること。
                        ([(uv[0] * 10_000.0).round() as u32, (uv[1] * 10_000.0).round() as u32], (g.angle * 10_000.0).round() as u32)
                    })
                    .collect();
                out.insert(l.realm, pts);
            }
            out
        };
        let ref_map = baseline((1920.0, 1200.0), 2.0);
        assert_eq!(ref_map.len(), realms_with_land(&world).len(), "基準で 4 国とも出る");
        for screen in SCREENS {
            for zoom in [1.0, 1.25, 1.5, 2.0, 3.0] {
                let cur = baseline(screen, zoom);
                for (realm, pts) in &cur {
                    assert_eq!(
                        Some(pts),
                        ref_map.get(realm),
                        "{screen:?} zoom={zoom} realm={realm:?}: ズームや画面サイズで字の位置・傾きが変わらない"
                    );
                }
            }
        }
    }

    #[test]
    fn a_label_prefers_the_middle_of_its_land_over_dodging_a_marker() {
        let order = candidate_order();
        assert_eq!(order[0], (0, 0, 0.0, 0.0), "まず中心にまっすぐ置く");
        // 中心の良さは縁 (幅の 25%・33% ずれ) より良い。
        for perp in [0.25, -0.25, 0.33, -0.33] {
            assert!(cand_factor((0, 0, 0.0, 0.0)) > cand_factor((0, 0, 0.0, perp)));
        }
        // 背骨に沿う小さなずれは、直交方向の同じずれより軽い。
        assert!(cand_factor((0, 0, 0.25, 0.0)) > cand_factor((0, 0, 0.0, 0.25)));
    }

    #[test]
    fn a_split_realm_is_labelled_once_and_a_realm_without_land_gets_none() {
        let mut world = occupied_prototype();
        let kyu = realm_by_tag(&world, "KYU");
        let terr = build_territory(&world, &holder_table(&world)).expect("領土");
        let layout = compute_layout(&world, &terr, canonical_scale(&world), Options { max_px: f64::from(MAX_PX) });
        assert_eq!(layout.labels.iter().filter(|l| l.realm == kyu).count(), 1, "九州の陣営は 1 ラベル");
        let ejp = realm_by_tag(&world, "EJP");
        for p in world.provinces.iter_mut() {
            if p.controller == Some(kyu) {
                p.controller = Some(ejp);
            }
        }
        let terr = build_territory(&world, &holder_table(&world)).expect("領土");
        let layout = compute_layout(&world, &terr, canonical_scale(&world), Options { max_px: f64::from(MAX_PX) });
        assert!(layout.labels.iter().all(|l| l.realm != kyu), "支配地の無い陣営は出ない");
    }

    #[test]
    fn layouts_are_deterministic_cached_and_ignore_unit_movement() {
        let mut world = load("assets/prototype");
        let a = canonical_layout(&world).expect("配置");
        let b = canonical_layout(&world).expect("配置");
        assert!(Arc::ptr_eq(&a, &b), "同じ領土なら計算し直さない");

        // 部隊が消えたり動いたりしても基準配置は一切変わらない (同じ Arc)。
        if let Some(unit) = world.units().first().map(|u| u.id) {
            world.apply_command(gsg_core::SimCommand::DisbandUnit { unit }).expect("disband");
            let moved = canonical_layout(&world).expect("配置");
            assert!(Arc::ptr_eq(&a, &moved), "部隊の増減・移動では国名を動かさない");
        }

        let kyu = realm_by_tag(&world, "KYU");
        let i = world
            .provinces
            .iter()
            .position(|p| p.kind == ProvinceKind::Land && p.id.0 != 0 && p.controller.is_some_and(|c| c != kyu))
            .expect("九州以外の県");
        world.provinces[i].controller = Some(kyu);
        let c = canonical_layout(&world).expect("配置");
        assert!(!Arc::ptr_eq(&a, &c), "支配が変わったら計算し直す");
    }

    fn rect_pixels(w: i32, h: i32) -> Vec<(i32, i32)> {
        (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).collect()
    }

    #[test]
    fn spine_rules_horizontal_tilted_and_round() {
        // 横長: 主軸に沿う横書き (水平) と水平の横書き。縦書きはない。
        let wide = part_spines(&rect_pixels(40, 8));
        assert!(wide.iter().all(|s| s.e.1.abs() < 1e-9));
        // 縦長: 主軸 (90°) に沿って横書きを回す (字を立てる縦書きはしない)。最後に水平の横書き。
        let tall = part_spines(&rect_pixels(8, 40));
        assert!(tall[0].e.1.abs() > 0.99 && tall[0].tilt_deg() > 89.0, "主軸に沿って 90° 回す");
        assert_eq!(tall.last().map(|s| s.e), Some((1.0, 0.0)));
        // 丸い塊は水平だけ。
        let round = part_spines(&rect_pixels(20, 20));
        assert_eq!(round.len(), 1);
        assert_eq!(round[0].e, (1.0, 0.0));
        // 斜め 45° の帯: 横書きは ±90° 以内なので主軸に沿う。
        let diag: Vec<(i32, i32)> = (0..40).flat_map(|t| (0..6).map(move |k| (t + k, t - k))).collect();
        let sp = part_spines(&diag);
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
        let layout = canonical_layout(&world).expect("配置");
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
            let t = std::time::Instant::now();
            let terr = build_territory(&world, &holder_table(&world)).expect("領土");
            let t_terr = t.elapsed().as_secs_f64() * 1e3;
            let t = std::time::Instant::now();
            let _ = compute_layout(&world, &terr, canonical_scale(&world), Options { max_px: f64::from(MAX_PX) });
            let ms = t.elapsed().as_secs_f64() * 1e3;
            eprintln!("{dir}: 領土 {t_terr:.1} ms, 基準配置 {ms:.1} ms");
            assert!(t_terr < 2000.0 && ms < 2000.0, "{dir}: {t_terr} ms / {ms} ms");
        }
    }

    #[test]
    fn size_fade_halo_and_canonical_scale_rules() {
        assert_eq!(zoom_opacity(1.0), 1.0);
        assert_eq!(zoom_opacity(2.2), 1.0);
        assert!((zoom_opacity(3.2) - 0.5).abs() < 1e-6);
        assert_eq!(zoom_opacity(4.2), 0.0);
        assert_eq!(zoom_opacity(9.0), 0.0);
        assert_eq!(size_opacity(0.0), 0.0);
        assert_eq!(size_opacity(MIN_FADE_PX), 0.0);
        assert!((size_opacity(10.0) - 0.5).abs() < 1e-6);
        assert_eq!(size_opacity(MIN_PX), 1.0);
        assert_eq!(size_opacity(48.0), 1.0);
        assert_eq!(clamp_px(11.9, MAX_PX), None, "12 px 未満は出さない");
        assert_eq!(clamp_px(12.0, MAX_PX), Some(12.0));
        assert_eq!(clamp_px(80.0, MAX_PX), Some(72.0));
        assert_eq!(ink_spread(12.0), 0.5);
        let blue = Color32::from_rgb(0x44, 0x77, 0xBB);
        assert_eq!(show_through(theme::MAP_LABEL_INK, None), theme::MAP_LABEL_INK, "共有カードは混ぜない");
        assert_eq!(show_through(Color32::WHITE, Some(blue)).to_srgba_unmultiplied(), [218, 228, 241, 255], "白い縁に国の色が 2 割透ける");
        assert_eq!(show_through(theme::MAP_LABEL_HALO, Some(blue)).a(), theme::MAP_LABEL_HALO.a(), "α は変えない");
        assert_eq!(ink_spread(48.0), 0.96);
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert!(near(halo_radius(12.0), 2.0), "白い縁は太らせた字の外に 1.5 px");
        assert!(near(halo_radius(28.0), 2.71));
        assert!(near(halo_radius(48.0), 3.96), "48 px では外に 3 px");
        assert!((em_width("東日本連邦") - 5.48).abs() < 1e-6);
        assert!((em_width("AB") - (1.24 + 0.12)).abs() < 1e-6);
        let sizes = sizes_from(48.0);
        assert_eq!(sizes[0], 48.0);
        let last = *sizes.last().expect("最小");
        assert!((MIN_LAYOUT_PX..MIN_LAYOUT_PX / SIZE_STEP).contains(&last), "最小 {last}");
        assert!(sizes.windows(2).all(|w| w[1] < w[0]));
        let world = load("assets/prototype");
        let s = canonical_scale(&world);
        assert!(s > 0.0 && s <= 1920.0 / f64::from(world.map_width));
    }

    fn layout_hash(layout: &Layout) -> u64 {
        let mut h = FNV_START;
        fnv(&mut h, &layout.scale.to_bits().to_le_bytes());
        for l in &layout.labels {
            fnv(&mut h, &l.realm.0.to_le_bytes());
            fnv(&mut h, &l.px.to_bits().to_le_bytes());
            fnv(&mut h, &l.anchor[0].to_bits().to_le_bytes());
            fnv(&mut h, &l.anchor[1].to_bits().to_le_bytes());
            for g in &l.glyphs {
                fnv(&mut h, &(g.ch as u32).to_le_bytes());
                fnv(&mut h, &g.pos[0].to_bits().to_le_bytes());
                fnv(&mut h, &g.pos[1].to_bits().to_le_bytes());
                fnv(&mut h, &g.angle.to_bits().to_le_bytes());
                fnv(&mut h, &g.w.to_bits().to_le_bytes());
            }
        }
        h
    }

    #[test]
    fn canonical_layout_matches_bit_golden() {
        use super::super::loc::{self, Lang};
        let cases: &[(&str, Lang, u64)] = &[
            ("assets/prototype", Lang::Ja, 0xadd2_64f4_8944_8ec1),
            ("assets/prototype", Lang::En, 0x5063_3270_8cc6_b2ca),
            ("assets", Lang::Ja, 0x7fe9_8505_f2e3_a7da),
            ("assets/examples/fictional_continent", Lang::Ja, 0xa80b_6867_6afd_0d01),
            ("assets/examples/fictional_continent", Lang::En, 0x10e7_92bd_e2b1_a476),
            ("assets/japan_regions", Lang::Ja, 0x9229_4a31_b863_d8be),
            ("assets/japan_regions", Lang::En, 0xb93d_b6d2_d3b3_d5eb),
        ];
        reset_cache();
        for &(dir, lang, expected) in cases {
            let world = load(dir);
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(dir);
            let table = if lang == Lang::En {
                Arc::new(loc::load_scenario_loc(&root, Lang::En).expect("loc/en.json"))
            } else {
                Arc::default()
            };
            loc::set_active(lang, &table);
            let layout = canonical_layout(&world).expect("canonical_layout");
            let got = layout_hash(&layout);
            assert_eq!(got, expected, "{dir} ({lang:?}): got 0x{got:016x}, expected 0x{expected:016x}");
        }
        loc::set_active(Lang::Ja, &Arc::default());
        reset_cache();
    }

    #[test]
    fn rects_intersect_periodic_matches_brute_force() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || -> f64 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed & 0xffff_ffff) as f64 / f64::from(u32::MAX)
        };
        let brute = |a: Rect, b: Rect, (px, py): (f64, f64), wx: bool, wy: bool| -> bool {
            let xs = if wx { -3..=3 } else { 0..=0 };
            let ys = if wy { -3..=3 } else { 0..=0 };
            for kx in xs {
                for ky in ys.clone() {
                    let b_shift = b.translate(egui::vec2((kx as f64 * px) as f32, (ky as f64 * py) as f32));
                    if a.min.x <= b_shift.max.x && b_shift.min.x <= a.max.x && a.min.y <= b_shift.max.y && b_shift.min.y <= a.max.y {
                        return true;
                    }
                }
            }
            false
        };
        // 決定論的ランダム矩形対 (周期跨ぎ・負座標・幅 >= 周期を含む)。
        for &(px, py) in &[(100.0, 80.0), (256.0, 128.0)] {
            for &(wx, wy) in &[(false, false), (true, false), (false, true), (true, true)] {
                for _ in 0..400 {
                    let x0 = (next() * 3.0 - 1.5) * px;
                    let y0 = (next() * 3.0 - 1.5) * py;
                    let w0 = next() * 1.2 * px;
                    let h0 = next() * 1.2 * py;
                    let x1 = (next() * 3.0 - 1.5) * px;
                    let y1 = (next() * 3.0 - 1.5) * py;
                    let w1 = next() * 1.2 * px;
                    let h1 = next() * 1.2 * py;
                    let a = Rect::from_min_max(Pos2::new(x0 as f32, y0 as f32), Pos2::new((x0 + w0) as f32, (y0 + h0) as f32));
                    let b = Rect::from_min_max(Pos2::new(x1 as f32, y1 as f32), Pos2::new((x1 + w1) as f32, (y1 + h1) as f32));
                    // f32 丸め後の 1 ULP 境界は除外して brute force と比較する。
                    let got = rects_intersect_periodic(a, b, (px, py), wx, wy);
                    let exp = brute(a, b, (px, py), wx, wy);
                    if got != exp {
                        let a_exp = a.expand(1e-3);
                        let b_exp = b.expand(1e-3);
                        assert!(
                            brute(a_exp, b_exp, (px, py), wx, wy) || !rects_intersect_periodic(a.shrink(1e-3), b.shrink(1e-3), (px, py), wx, wy),
                            "mismatch a={a:?} b={b:?} period=({px},{py}) wrap=({wx},{wy}) got={got} exp={exp}"
                        );
                    }
                }
            }
        }
        // 端点一致・周期跨ぎ・幅 >= 周期。
        let r = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1));
        assert!(rects_intersect_periodic(r(0.0, 0.0, 10.0, 10.0), r(10.0, 0.0, 20.0, 10.0), (100.0, 100.0), false, false));
        assert!(rects_intersect_periodic(r(-5.0, 0.0, 5.0, 10.0), r(95.0, 0.0, 105.0, 10.0), (100.0, 100.0), true, false));
        assert!(rects_intersect_periodic(r(0.0, 0.0, 120.0, 10.0), r(50.0, 0.0, 55.0, 10.0), (100.0, 100.0), true, false));
        // period <= 0.0・NaN・∞ は保守的に true。
        assert!(rects_intersect_periodic(r(0.0, 0.0, 1.0, 1.0), r(50.0, 50.0, 51.0, 51.0), (0.0, 100.0), true, false));
        assert!(rects_intersect_periodic(r(0.0, 0.0, 1.0, 1.0), r(50.0, 50.0, 51.0, 51.0), (-10.0, 100.0), true, false));
        assert!(rects_intersect_periodic(r(f32::NAN, 0.0, 1.0, 1.0), r(50.0, 50.0, 51.0, 51.0), (100.0, 100.0), true, false));
        assert!(rects_intersect_periodic(r(0.0, 0.0, f32::INFINITY, 1.0), r(50.0, 50.0, 51.0, 51.0), (100.0, 100.0), false, false));
        assert!(rects_intersect_periodic(r(0.0, 0.0, 1.0, 1.0), r(50.0, 50.0, 51.0, 51.0), (f64::NAN, 100.0), true, false));
        assert!(rects_intersect_periodic(r(0.0, 0.0, 1.0, 1.0), r(50.0, 50.0, 51.0, 51.0), (f64::INFINITY, 100.0), true, false));
    }

    #[test]
    fn shape_bounds_encloses_every_valid_placement() {
        let order = candidate_order();
        let opts = Options { max_px: f64::from(MAX_PX) };
        let mut checked = 0usize;
        for dir in ["assets/prototype", "assets/japan_regions", "assets/examples/fictional_continent"] {
            let world = load(dir);
            let terr = build_territory(&world, &holder_table(&world)).expect("領土");
            let grid = &terr.grid;
            let scale = canonical_scale(&world);
            let cell_px = grid.step as f64 * scale;
            let env = Env {
                grid,
                cell_px,
                map_px: (f64::from(world.map_width) * scale, f64::from(world.map_height) * scale),
                placed: Vec::new(),
            };
            let mut buf = Vec::new();
            for shape in &terr.shapes {
                let near = shape_bounds(shape, cell_px, opts);
                let em_min = em_width(&shape.name);
                for part in &shape.parts {
                    for spine in &part.spines {
                        let cap = (HEIGHT_OF_WIDTH * spine.max_width * cell_px)
                            .min(LENGTH_OF_SPAN * (spine.u1 - spine.u0) * cell_px / em_min)
                            .min(opts.max_px)
                            .max(MIN_LAYOUT_PX);
                        let mut sizes = sizes_from(cap);
                        if sizes.last().is_none_or(|&l| (l - MIN_LAYOUT_PX).abs() > 1e-9) {
                            sizes.push(MIN_LAYOUT_PX);
                        }
                        for h in sizes {
                            let h32 = h as f32;
                            for &cand in order {
                                if try_place(&env, shape, spine, h, cand, &mut buf).is_some() {
                                    for g in &buf {
                                        let aabb = Obb::of(g, h32).aabb;
                                        assert!(
                                            rects_intersect_periodic(near, aabb, env.map_px, grid.wrap_x, grid.wrap_y),
                                            "{dir} {}: 周期交差しない near={near:?} aabb={aabb:?}",
                                            shape.name
                                        );
                                        assert!(
                                            near.contains_rect(aabb),
                                            "{dir} {}: shape_bounds からはみ出し near={near:?} aabb={aabb:?} h={h} cand={cand:?}",
                                            shape.name
                                        );
                                        checked += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(checked > 100, "有効な配置を十分検査していること: {checked}");
    }

    #[test]
    fn throttled_layout_respects_interval_identity_pause_and_clock_glitches() {
        use super::super::loc::{self, Lang};
        let mut world = load("assets/prototype");
        let kyu = realm_by_tag(&world, "KYU");
        let flip_one = |w: &mut World, skip: usize| {
            let idx = w
                .provinces
                .iter()
                .enumerate()
                .filter(|(_, p)| p.kind == ProvinceKind::Land && p.id.0 != 0 && p.controller.is_some_and(|c| c != kyu))
                .nth(skip)
                .map(|(i, _)| i)
                .expect("九州以外の県");
            w.provinces[idx].controller = Some(kyu);
        };
        let empty = Arc::new(BTreeMap::new());
        loc::set_active(Lang::Ja, &empty);
        reset_cache();

        // Some(0.0) 構築
        let a = canonical_layout_throttled(&world, Some(0.0)).expect("a");
        // 領土変更 → Some(0.10) 同一 Arc
        flip_one(&mut world, 0);
        let a2 = canonical_layout_throttled(&world, Some(0.10)).expect("a2");
        assert!(Arc::ptr_eq(&a, &a2), "間隔内は再計算しない");
        // Some(0.26) 新 Arc
        let b = canonical_layout_throttled(&world, Some(0.26)).expect("b");
        assert!(!Arc::ptr_eq(&a, &b), "間隔超過で再計算する");
        // 領土変更 → None 即時新 Arc
        flip_one(&mut world, 0);
        let c = canonical_layout_throttled(&world, None).expect("c");
        assert!(!Arc::ptr_eq(&b, &c), "None (停止/キャプチャ) は即時再計算");
        // Some(0.30) 同一 Arc かつ基点更新
        let c2 = canonical_layout_throttled(&world, Some(0.30)).expect("c2");
        assert!(Arc::ptr_eq(&c, &c2), "領土同じなら再計算しない");
        // 領土変更 → Some(0.40) 同一 Arc
        flip_one(&mut world, 0);
        let c3 = canonical_layout_throttled(&world, Some(0.40)).expect("c3");
        assert!(Arc::ptr_eq(&c, &c3), "基点 0.30 から 0.10s なので間引く");
        // Some(0.56) 新 Arc
        let d = canonical_layout_throttled(&world, Some(0.56)).expect("d");
        assert!(!Arc::ptr_eq(&c, &d), "基点 0.30 から 0.26s で再計算");

        // identity 変更 (言語切替) は間隔内でも即時
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype");
        let en_table = Arc::new(loc::load_scenario_loc(&root, Lang::En).expect("loc/en.json"));
        loc::set_active(Lang::En, &en_table);
        let e = canonical_layout_throttled(&world, Some(0.60)).expect("e");
        assert!(!Arc::ptr_eq(&d, &e), "言語切替は間隔内でも即時");

        // identity 変更 (loc 表差し替え) は間隔内でも即時
        let mut custom = (*en_table).clone();
        custom.insert("realm.kyu".to_string(), "Kyushu Republic".to_string());
        loc::set_active(Lang::En, &Arc::new(custom));
        let f = canonical_layout_throttled(&world, Some(0.61)).expect("f");
        assert!(!Arc::ptr_eq(&e, &f), "loc 表差し替えは間隔内でも即時");

        // identity 変更 (wrap_x 反転) は間隔内でも即時
        world.wrap_x = !world.wrap_x;
        let g = canonical_layout_throttled(&world, Some(0.62)).expect("g");
        assert!(!Arc::ptr_eq(&f, &g), "wrap_x 反転は間隔内でも即時");

        // 時刻巻き戻し Some(10.0) → Some(1.0)
        let _ = canonical_layout_throttled(&world, Some(10.0)).expect("t10");
        flip_one(&mut world, 0);
        let h = canonical_layout_throttled(&world, Some(1.0)).expect("h");
        assert!(!Arc::ptr_eq(&g, &h), "時刻巻き戻しで固着せず再計算");

        // NaN・INFINITY で固着しない
        flip_one(&mut world, 0);
        let i = canonical_layout_throttled(&world, Some(f64::NAN)).expect("i");
        assert!(!Arc::ptr_eq(&h, &i), "NaN で固着せず再計算");
        flip_one(&mut world, 0);
        let j = canonical_layout_throttled(&world, Some(f64::INFINITY)).expect("j");
        assert!(!Arc::ptr_eq(&i, &j), "INFINITY で固着せず再計算");
        flip_one(&mut world, 0);
        let k = canonical_layout_throttled(&world, Some(2.0)).expect("k");
        assert!(!Arc::ptr_eq(&j, &k), "異常時刻の後も固着しない");

        loc::set_active(Lang::Ja, &empty);
        reset_cache();
    }

    #[test]
    fn width_at_binary_search_matches_linear_scan() {
        let linear = |bins: &[(f64, f64)], u: f64| -> f64 {
            bins.iter()
                .min_by(|a, b| (a.0 - u).abs().total_cmp(&(b.0 - u).abs()))
                .map_or(0.0, |b| b.1)
        };
        let make_spine = |bins: Vec<(f64, f64)>| Spine {
            origin: (0.0, 0.0),
            e: (1.0, 0.0),
            n: (0.0, 1.0),
            a: 0.0,
            b: 0.0,
            c: 0.0,
            u0: 0.0,
            u1: 1.0,
            bins,
            max_width: 1.0,
            arcs: [Vec::new(), Vec::new(), Vec::new()],
            s_u0: [0.0; 3],
            s_u1: [0.0; 3],
        };
        let test_sets = [
            vec![],
            vec![(2.0, 7.0)],
            vec![(0.0, 10.0), (2.0, 20.0), (5.0, 30.0), (9.0, 40.0)],
        ];
        let queries = [
            -100.0,
            -1.0,
            0.0,
            0.5,
            1.0, // 等距離 (0.0 と 2.0 の中点)
            2.0,
            3.5, // 等距離 (2.0 と 5.0 の中点)
            5.0,
            7.0, // 等距離 (5.0 と 9.0 の中点)
            9.0,
            100.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ];
        for bins in test_sets {
            let spine = make_spine(bins.clone());
            for u in queries {
                let got = spine.width_at(u);
                let exp = linear(&bins, u);
                assert_eq!(got.to_bits(), exp.to_bits(), "bins={bins:?} u={u}: got={got} exp={exp}");
            }
        }
    }
}
