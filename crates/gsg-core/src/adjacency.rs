//! CSR 形式の無向隣接グラフ (陸路 + `adjacencies.json` の海峡/運河) と UV 重心。
//!
//! `id_grid` を 1 パス走査して陸路ペアと重心を同時に求める。
//! 重心は先頭ピクセル基準のアンラップ (整数演算のみ) で、`wrap_x` / `wrap_y` を跨ぐ
//! プロヴィンスでも破綻しない。
//!
//! コストは `ceil(S * m * d)` (最小 1) をロード時に f64 で計算して `u32` で保持する。
//! A* ヒューリスティックはシミュレーション中に浮動小数を使わない整数演算で、ロード時に求めた
//! 整数座標・整数の傾きから計算する (詳細は [`AdjacencyGraph::heuristic`])。

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::fixed::Fixed;

use crate::types::{LoadError, ProvinceId, ProvinceKind};

/// UV 距離 `1.0` あたりの整数コストスケール。
pub const DIST_SCALE: f64 = 10_000.0;

/// ヒューリスティック用の整数座標の尺度 (UV `1.0` = `COORD_SCALE`)。
///
/// `DIST_SCALE` (コスト 1 単位 = UV 1e-4) の約 105 倍細かくして、重心を整数へ丸めたときの
/// 誤差がコスト 1 単位に対して十分小さくなるようにしている。`wrap` の周期もこの値。
const COORD_SCALE: i64 = 1 << 20;

/// 距離を `2^-SQRT_FRAC_BITS` 座標単位まで求める (整数平方根の前に `d2 << 2*SQRT_FRAC_BITS`)。
/// `d2 <= 2 * COORD_SCALE^2 = 2^41` なので、シフト後も `2^57` 以下で `u64` に収まる。
const SQRT_FRAC_BITS: u32 = 8;

/// ヒューリスティックの傾き (コスト / 座標単位) の固定小数点の小数部ビット数。
const SLOPE_FRAC_BITS: u32 = 32;

/// 隣接エッジの種別。
#[repr(u8)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Land = 0,
    Strait = 1,
    Canal = 2,
    Blocked = 3,
}

impl EdgeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EdgeKind::Land => "land",
            EdgeKind::Strait => "strait",
            EdgeKind::Canal => "canal",
            EdgeKind::Blocked => "blocked",
        }
    }

    /// JSON で `cost_multiplier` 省略時の既定係数 (`Land` = 1.0, `Strait` = 1.5, `Canal` = 1.0)。
    pub fn default_multiplier(self) -> f64 {
        match self {
            EdgeKind::Land | EdgeKind::Canal | EdgeKind::Blocked => 1.0,
            EdgeKind::Strait => 1.5,
        }
    }
}

/// CSR の 1 有向エッジ。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct AdjacencyEdge {
    pub to: ProvinceId,
    pub kind: EdgeKind,
    pub cost: u32,
}

/// `adjacencies.json` の 1 エントリ。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjacencyEntry {
    pub from: u16,
    pub to: u16,
    pub kind: EdgeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_multiplier: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<u16>,
}

/// CSR (Compressed Sparse Row) 形式の無向隣接グラフ。
#[derive(Clone, Debug, PartialEq)]
pub struct AdjacencyGraph {
    /// 長さ `num_provinces + 1` (`ProvinceId(0)` を含む)。
    pub offsets: Vec<u32>,
    /// 双方向展開済みの有向エッジ列。各頂点のスライス内は `to` 昇順。
    pub edges: Vec<AdjacencyEdge>,
    /// 長さ `num_provinces`。正規化 UV 重心 `[u, v]`。
    pub centroids: Vec<[f32; 2]>,
    pub wrap_x: bool,
    pub wrap_y: bool,
    /// ロード時に `centroids` を `COORD_SCALE` 倍して丸めた整数座標 (ヒューリスティック専用)。
    /// 長さは `centroids` と同じで、`wrap` 軸は `[0, COORD_SCALE]` に収まる。
    int_coords: Vec<[i64; 2]>,
    /// ヒューリスティックの傾き (コスト / 座標単位、小数部 `SLOPE_FRAC_BITS` ビット)。
    /// 全エッジについて一貫性の条件を満たす最大値としてロード時に決める (`heuristic` 参照)。
    heuristic_slope: u64,
    /// `through` が指定された無向ペア `(min, max, through)` の昇順リスト (M3b では保持のみ)。
    through_provinces: Vec<(ProvinceId, ProvinceId, ProvinceId)>,
    /// `Blocked` が指定された無向ペア `(min, max)` の昇順リスト (グラフ辺には含めない)。
    blocked_pairs: Vec<(ProvinceId, ProvinceId)>,
}

/// 作業用: 重心アキュムレータ。
struct CentroidAcc {
    count: Vec<u32>,
    first_x: Vec<u32>,
    first_y: Vec<u32>,
    sum_dx: Vec<i64>,
    sum_dy: Vec<i64>,
}

/// `d` を周期 `size` の最短側 (`|d| <= size / 2`) へ折り返す。
#[inline]
fn unwrap_delta(mut d: i64, size: i64) -> i64 {
    let half = size / 2;
    if d > half {
        d -= size;
    } else if d < -half {
        d += size;
    }
    d
}

impl AdjacencyGraph {
    /// `World::empty` 用の空グラフ (`ProvinceId(0)` の 1 頂点のみ、エッジ 0 本)。
    pub fn empty() -> Self {
        Self {
            offsets: vec![0, 0],
            edges: Vec::new(),
            centroids: vec![[0.0, 0.0]],
            wrap_x: false,
            wrap_y: false,
            int_coords: vec![[0, 0]],
            heuristic_slope: 0,
            through_provinces: Vec::new(),
            blocked_pairs: Vec::new(),
        }
    }

    /// 指定ペアの `through` 海・湖プロヴィンス (指定されていれば)。
    pub fn through(&self, a: ProvinceId, b: ProvinceId) -> Option<ProvinceId> {
        let key = (a.min(b), a.max(b));
        self.through_provinces
            .binary_search_by_key(&key, |&(p, q, _)| (p, q))
            .ok()
            .map(|idx| self.through_provinces[idx].2)
    }

    /// `through` 付きペア `(min, max, through)` の昇順スライス。
    pub fn through_entries(&self) -> &[(ProvinceId, ProvinceId, ProvinceId)] {
        &self.through_provinces
    }

    /// `Blocked` 指定ペア `(min, max)` の昇順スライス。
    pub fn blocked_entries(&self) -> &[(ProvinceId, ProvinceId)] {
        &self.blocked_pairs
    }

    /// 頂点数 (`ProvinceId(0)` を含む)。
    pub fn num_provinces(&self) -> usize {
        self.centroids.len()
    }

    /// M4d: 行き先の地形の `move_cost` を辺コストに掛ける (`mult[to]`、`None` は 1 倍)。
    /// コストは 1 以上に丸め (`Fixed` の乗算の 0 方向切り捨て)、ヒューリスティックの傾きを計算し直す。
    pub fn apply_target_cost_multipliers(&mut self, mult: &[Option<Fixed>]) {
        let mut changed = false;
        for e in &mut self.edges {
            if let Some(Some(m)) = mult.get(usize::from(e.to.0)) {
                if *m == Fixed::ONE {
                    continue;
                }
                let scaled = (Fixed::from_int(i64::from(e.cost)) * *m).floor_int().max(1);
                e.cost = u32::try_from(scaled).unwrap_or(u32::MAX);
                changed = true;
            }
        }
        if changed {
            self.heuristic_slope = compute_heuristic_slope(
                &self.offsets,
                &self.edges,
                &self.int_coords,
                self.wrap_x,
                self.wrap_y,
            );
        }
    }

    /// 指定プロヴィンスの隣接エッジスライス。`ProvinceId(0)` や範囲外 ID は `&[]`。
    #[inline]
    pub fn neighbors(&self, id: ProvinceId) -> &[AdjacencyEdge] {
        let i = usize::from(id.0);
        match (self.offsets.get(i), self.offsets.get(i + 1)) {
            (Some(&a), Some(&b)) => self.edges.get(a as usize..b as usize).unwrap_or(&[]),
            _ => &[],
        }
    }

    /// `id_grid` と追加接続定義 (`extra`) から CSR グラフと UV 重心を一括構築する。
    pub fn build(
        num_provinces: usize,
        width: u32,
        height: u32,
        wrap_x: bool,
        wrap_y: bool,
        id_grid: &[u16],
        extra: &[AdjacencyEntry],
    ) -> Result<Self, LoadError> {
        let mut warnings = Vec::new();
        Self::build_inner(
            num_provinces,
            None,
            width,
            height,
            wrap_x,
            wrap_y,
            id_grid,
            extra,
            &mut warnings,
        )
    }

    /// `ProvinceKind` 検証とロード警告収集付きで CSR グラフと UV 重心を構築する。
    #[allow(clippy::too_many_arguments)]
    pub fn build_with_kinds(
        kinds: &[ProvinceKind],
        width: u32,
        height: u32,
        wrap_x: bool,
        wrap_y: bool,
        id_grid: &[u16],
        extra: &[AdjacencyEntry],
        warnings: &mut Vec<String>,
    ) -> Result<Self, LoadError> {
        Self::build_inner(
            kinds.len(),
            Some(kinds),
            width,
            height,
            wrap_x,
            wrap_y,
            id_grid,
            extra,
            warnings,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build_inner(
        num_provinces: usize,
        kinds: Option<&[ProvinceKind]>,
        width: u32,
        height: u32,
        wrap_x: bool,
        wrap_y: bool,
        id_grid: &[u16],
        extra: &[AdjacencyEntry],
        warnings: &mut Vec<String>,
    ) -> Result<Self, LoadError> {
        let n = num_provinces.max(1);

        // --- extra の検証 ---
        let mut extra_map: HashMap<(u16, u16), (EdgeKind, f64)> =
            HashMap::with_capacity(extra.len());
        let mut through_provinces: Vec<(ProvinceId, ProvinceId, ProvinceId)> = Vec::new();
        let mut blocked_pairs: Vec<(ProvinceId, ProvinceId)> = Vec::new();
        for e in extra {
            if e.from == 0 || e.to == 0 || usize::from(e.from) >= n || usize::from(e.to) >= n {
                return Err(LoadError::UnknownAdjacencyProvince {
                    from: e.from,
                    to: e.to,
                });
            }
            if e.from == e.to {
                return Err(LoadError::SelfAdjacency { province: e.from });
            }
            if let Some(t) = e.through {
                let valid_through = t != 0
                    && match kinds {
                        Some(ks) => ks.get(usize::from(t)).is_some_and(|k| k.is_water()),
                        None => usize::from(t) < n,
                    };
                if !valid_through {
                    return Err(LoadError::InvalidAdjacencyThrough {
                        from: e.from,
                        to: e.to,
                        through: t,
                    });
                }
            }
            let mult = if e.kind == EdgeKind::Blocked {
                if e.cost_multiplier.is_some() {
                    warnings.push(format!(
                        "adjacencies.json: {} - {} は blocked のため cost_multiplier は無視されます / cost_multiplier ignored for blocked adjacency",
                        e.from, e.to
                    ));
                }
                1.0
            } else {
                let mult = e
                    .cost_multiplier
                    .unwrap_or_else(|| e.kind.default_multiplier());
                if !mult.is_finite() || mult <= 0.0 {
                    return Err(LoadError::InvalidAdjacencyMultiplier {
                        from: e.from,
                        to: e.to,
                        multiplier: mult,
                    });
                }
                mult
            };
            let key = (e.from.min(e.to), e.from.max(e.to));
            if extra_map.insert(key, (e.kind, mult)).is_some() {
                return Err(LoadError::DuplicateAdjacency {
                    from: e.from,
                    to: e.to,
                });
            }
            if let Some(t) = e.through {
                through_provinces.push((ProvinceId(key.0), ProvinceId(key.1), ProvinceId(t)));
            }
            if e.kind == EdgeKind::Blocked {
                blocked_pairs.push((ProvinceId(key.0), ProvinceId(key.1)));
            }
        }
        through_provinces.sort_unstable_by_key(|&(a, b, _)| (a.0, b.0));
        blocked_pairs.sort_unstable_by_key(|&(a, b)| (a.0, b.0));

        // --- id_grid 1 パス走査 ---
        let (w, h) = (width as usize, height as usize);
        let mut acc = CentroidAcc {
            count: vec![0; n],
            first_x: vec![0; n],
            first_y: vec![0; n],
            sum_dx: vec![0; n],
            sum_dy: vec![0; n],
        };
        let mut land_pairs: Vec<(u16, u16)> = Vec::new();
        if w > 0 && h > 0 && id_grid.len() == w * h {
            Self::scan_grid(w, h, wrap_x, wrap_y, id_grid, n, &mut acc, &mut land_pairs);
        }
        land_pairs.sort_unstable();
        land_pairs.dedup();

        // 画素上で隣接していない Blocked エントリはエラーにせず警告 (入力順で決定論的)。
        for e in extra {
            if e.kind == EdgeKind::Blocked {
                let key = (e.from.min(e.to), e.from.max(e.to));
                if land_pairs.binary_search(&key).is_err() {
                    warnings.push(format!(
                        "adjacencies.json: blocked 指定 {} - {} は画素上で隣接していません / blocked pair is not pixel-adjacent",
                        e.from, e.to
                    ));
                }
            }
        }

        let centroids = Self::finalize_centroids(n, w, h, wrap_x, wrap_y, &acc);

        // --- 無向ペアのマージ (extra が land を上書き、Blocked は辺を作らない) ---
        let mut undirected: Vec<(u16, u16, EdgeKind, f64)> =
            Vec::with_capacity(land_pairs.len() + extra_map.len());
        let mut used: HashSet<(u16, u16)> = HashSet::with_capacity(extra_map.len());
        for &(a, b) in &land_pairs {
            match extra_map.get(&(a, b)) {
                Some(&(EdgeKind::Blocked, _)) => {
                    used.insert((a, b));
                }
                Some(&(kind, mult)) => {
                    used.insert((a, b));
                    undirected.push((a, b, kind, mult));
                }
                None => undirected.push((a, b, EdgeKind::Land, 1.0)),
            }
        }
        for (&(a, b), &(kind, mult)) in &extra_map {
            if !used.contains(&(a, b)) && kind != EdgeKind::Blocked {
                undirected.push((a, b, kind, mult));
            }
        }

        let int_coords: Vec<[i64; 2]> = centroids
            .iter()
            .map(|c| [to_coord(c[0]), to_coord(c[1])])
            .collect();
        let mut directed: Vec<(u16, AdjacencyEdge)> = Vec::with_capacity(undirected.len() * 2);
        for &(a, b, kind, mult) in &undirected {
            let d = uv_distance(
                centroids[usize::from(a)],
                centroids[usize::from(b)],
                wrap_x,
                wrap_y,
            );
            let cost = edge_cost(mult, d);
            directed.push((
                a,
                AdjacencyEdge {
                    to: ProvinceId(b),
                    kind,
                    cost,
                },
            ));
            directed.push((
                b,
                AdjacencyEdge {
                    to: ProvinceId(a),
                    kind,
                    cost,
                },
            ));
        }
        directed.sort_unstable_by_key(|(from, e)| (*from, e.to.0));

        let mut offsets = vec![0u32; n + 1];
        for (from, _) in &directed {
            offsets[usize::from(*from) + 1] += 1;
        }
        for i in 0..n {
            offsets[i + 1] += offsets[i];
        }
        let edges: Vec<AdjacencyEdge> = directed.into_iter().map(|(_, e)| e).collect();
        let heuristic_slope = compute_heuristic_slope(&offsets, &edges, &int_coords, wrap_x, wrap_y);

        Ok(Self {
            offsets,
            edges,
            centroids,
            wrap_x,
            wrap_y,
            int_coords,
            heuristic_slope,
            through_provinces,
            blocked_pairs,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_grid(
        w: usize,
        h: usize,
        wrap_x: bool,
        wrap_y: bool,
        id_grid: &[u16],
        n: usize,
        acc: &mut CentroidAcc,
        land_pairs: &mut Vec<(u16, u16)>,
    ) {
        let (wi, hi) = (w as i64, h as i64);
        let mut last_pair: Option<(u16, u16)> = None;
        let mut push = |a: u16, b: u16, pairs: &mut Vec<(u16, u16)>| {
            if b != 0 && b != a && usize::from(b) < n {
                let p = (a.min(b), a.max(b));
                if last_pair != Some(p) {
                    last_pair = Some(p);
                    pairs.push(p);
                }
            }
        };
        for y in 0..h {
            let row = y * w;
            for x in 0..w {
                let a = id_grid[row + x];
                let ai = usize::from(a);
                if a == 0 || ai >= n {
                    continue;
                }
                // 重心累積
                if acc.count[ai] == 0 {
                    acc.first_x[ai] = x as u32;
                    acc.first_y[ai] = y as u32;
                } else {
                    let mut dx = x as i64 - i64::from(acc.first_x[ai]);
                    let mut dy = y as i64 - i64::from(acc.first_y[ai]);
                    if wrap_x {
                        dx = unwrap_delta(dx, wi);
                    }
                    if wrap_y {
                        dy = unwrap_delta(dy, hi);
                    }
                    acc.sum_dx[ai] += dx;
                    acc.sum_dy[ai] += dy;
                }
                acc.count[ai] += 1;

                // 右隣
                if x + 1 < w {
                    push(a, id_grid[row + x + 1], land_pairs);
                } else if wrap_x && w > 1 {
                    push(a, id_grid[row], land_pairs);
                }
                // 下隣
                if y + 1 < h {
                    push(a, id_grid[row + w + x], land_pairs);
                } else if wrap_y && h > 1 {
                    push(a, id_grid[x], land_pairs);
                }
            }
        }
    }

    fn finalize_centroids(
        n: usize,
        w: usize,
        h: usize,
        wrap_x: bool,
        wrap_y: bool,
        acc: &CentroidAcc,
    ) -> Vec<[f32; 2]> {
        let mut centroids = vec![[0.0f32, 0.0f32]; n];
        for (p, c) in centroids.iter_mut().enumerate() {
            let cnt = acc.count[p];
            if cnt == 0 || w == 0 || h == 0 {
                continue;
            }
            let cnt = f64::from(cnt);
            let mean_x = f64::from(acc.first_x[p]) + acc.sum_dx[p] as f64 / cnt + 0.5;
            let mean_y = f64::from(acc.first_y[p]) + acc.sum_dy[p] as f64 / cnt + 0.5;
            let mut u = mean_x / w as f64;
            let mut v = mean_y / h as f64;
            if wrap_x {
                u = u.rem_euclid(1.0);
            }
            if wrap_y {
                v = v.rem_euclid(1.0);
            }
            *c = [u as f32, v as f32];
        }
        centroids
    }

    /// 2 プロヴィンス重心間の最短正規化 UV 距離 (`wrap_x` / `wrap_y` 考慮)。範囲外 ID は `0.0`。
    pub fn centroid_uv_distance(&self, a: ProvinceId, b: ProvinceId) -> f64 {
        match (
            self.centroids.get(usize::from(a.0)),
            self.centroids.get(usize::from(b.0)),
        ) {
            (Some(&ca), Some(&cb)) => uv_distance(ca, cb, self.wrap_x, self.wrap_y),
            _ => 0.0,
        }
    }

    /// A* 用の許容的・一貫的ヒューリスティック値 (整数演算のみ)。
    ///
    /// `floor(slope * D(from, goal))`。`D` はロード時に整数へ丸めた重心座標 (`COORD_SCALE`) 間の
    /// ユークリッド距離 (`wrap` 軸は周期上の最短差分) を `2^-SQRT_FRAC_BITS` 単位で切り捨てたもの、
    /// `slope` は [`edge_slope_bound`] を全エッジで最小化した傾き。
    ///
    /// ## 許容性・一貫性の根拠 (丸め誤差を「引く」のではなく傾きで吸収する)
    ///
    /// エッジコストは f32 重心から f64 で計算した `ceil(S * m * d)` で、整数座標の距離とは最大で
    /// 約 `sqrt(2)` 座標単位 (両端点の丸め ±0.5 × 2 軸) ずれる。ヒューリスティックから定数
    /// (丸め誤差の上限) を引いて 0 で下止めする方式は許容性は保てるが、閉集合を再展開しない
    /// A* が最適性を保つのに必要な**一貫性** (`h(u) <= cost(u,v) + h(v)`) を最大 1〜2 単位破りうる。
    /// そこで傾きを、全エッジについて `ceil(slope * (Dk_e + 1)) <= cost_e` (`Dk_e` は同じ単位の
    /// エッジ端点間距離) を満たす最大値にロード時に下げている。三角不等式
    /// (`Dk(u,g) <= Dk(u,v) + Dk(v,g) + 1`、切り捨て 1 回ぶん) と
    /// `floor(a + b) <= ceil(a) + floor(b)` から、全エッジで `h(u) <= cost + h(v)` が導かれる。
    /// 一貫的で `h(goal) = 0` なら、任意の経路の実コスト以下 (許容的) でもある。
    /// 差し引き量は結局エッジごとの丸め誤差ぶん (長さ数百座標のエッジで 1% 未満の傾きの低下) で、
    /// 全部ロード時に整数で検証済みの値なので、実行時に差し引く定数は無い。
    #[inline]
    pub fn heuristic(&self, from: ProvinceId, goal: ProvinceId) -> u32 {
        match (
            self.int_coords.get(usize::from(from.0)),
            self.int_coords.get(usize::from(goal.0)),
        ) {
            (Some(&a), Some(&b)) => {
                let dk = scaled_distance(a, b, self.wrap_x, self.wrap_y);
                // slope <= 2^26、dk <= 2^29 なので積は u64 に収まる。
                let h = (self.heuristic_slope * dk) >> (SLOPE_FRAC_BITS + SQRT_FRAC_BITS);
                u32::try_from(h).unwrap_or(u32::MAX)
            }
            _ => 0,
        }
    }
}

/// `f32` の正規化 UV 座標を `COORD_SCALE` 倍した整数座標へ丸める (ロード時のみ)。
fn to_coord(v: f32) -> i64 {
    (f64::from(v) * COORD_SCALE as f64).round() as i64
}

/// 1 軸の整数差分の絶対値。`wrap` なら周期 `COORD_SCALE` 上の最短側。
#[inline]
fn axis_delta(a: i64, b: i64, wrap: bool) -> i64 {
    let d = (a - b).abs();
    if wrap {
        d.min(COORD_SCALE - d).max(0)
    } else {
        d
    }
}

/// 整数座標間のユークリッド距離を `2^-SQRT_FRAC_BITS` 座標単位で切り捨てた値 (整数のみ)。
#[inline]
fn scaled_distance(a: [i64; 2], b: [i64; 2], wrap_x: bool, wrap_y: bool) -> u64 {
    let dx = axis_delta(a[0], b[0], wrap_x).unsigned_abs();
    let dy = axis_delta(a[1], b[1], wrap_y).unsigned_abs();
    ((dx * dx + dy * dy) << (2 * SQRT_FRAC_BITS)).isqrt()
}

/// 傾きの上限 (乗数 `1.0` 相当、`DIST_SCALE / COORD_SCALE` コスト / 座標単位)。
/// 全エッジの乗数が 1.0 以上でも、ヒューリスティックは従来 (`min(1.0, m_min)`) より大きくしない。
fn max_heuristic_slope() -> u64 {
    (((DIST_SCALE as u128) << SLOPE_FRAC_BITS) / COORD_SCALE as u128) as u64
}

/// 全エッジについて一貫性の条件を満たすヒューリスティックの傾きの最大値 (エッジが無ければ 0)。
fn compute_heuristic_slope(
    offsets: &[u32],
    edges: &[AdjacencyEdge],
    int_coords: &[[i64; 2]],
    wrap_x: bool,
    wrap_y: bool,
) -> u64 {
    if edges.is_empty() {
        return 0;
    }
    let mut slope = max_heuristic_slope();
    for from in 0..offsets.len().saturating_sub(1) {
        for e in &edges[offsets[from] as usize..offsets[from + 1] as usize] {
            let dk = scaled_distance(
                int_coords[from],
                int_coords[usize::from(e.to.0)],
                wrap_x,
                wrap_y,
            );
            slope = slope.min(edge_slope_bound(e.cost, dk));
        }
    }
    slope
}

/// コスト `cost`、端点間距離 `dk` (`scaled_distance` の単位) のエッジが許す傾きの最大値:
/// `slope * (dk + 1) <= cost * 2^(SLOPE_FRAC_BITS + SQRT_FRAC_BITS)` を満たす最大の `slope`。
fn edge_slope_bound(cost: u32, dk: u64) -> u64 {
    let num = u128::from(cost) << (SLOPE_FRAC_BITS + SQRT_FRAC_BITS);
    u64::try_from(num / (u128::from(dk) + 1)).unwrap_or(u64::MAX)
}

/// 正規化 UV 重心間の最短距離。
fn uv_distance(a: [f32; 2], b: [f32; 2], wrap_x: bool, wrap_y: bool) -> f64 {
    let axis = |p: f32, q: f32, wrap: bool| {
        let d = (f64::from(p) - f64::from(q)).abs();
        if wrap {
            d.min(1.0 - d).max(0.0)
        } else {
            d
        }
    };
    let dx = axis(a[0], b[0], wrap_x);
    let dy = axis(a[1], b[1], wrap_y);
    (dx * dx + dy * dy).sqrt()
}

/// `max(1, ceil(S * mult * d))`。
fn edge_cost(mult: f64, d: f64) -> u32 {
    let c = (DIST_SCALE * mult * d).ceil();
    if c < 1.0 {
        1
    } else if c >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        c as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(from: u16, to: u16, kind: EdgeKind) -> AdjacencyEntry {
        AdjacencyEntry {
            from,
            to,
            kind,
            cost_multiplier: None,
            through: None,
        }
    }

    fn nb(g: &AdjacencyGraph, id: u16) -> Vec<u16> {
        g.neighbors(ProvinceId(id)).iter().map(|e| e.to.0).collect()
    }

    #[test]
    fn edge_is_eight_bytes() {
        assert_eq!(std::mem::size_of::<AdjacencyEdge>(), 8);
    }

    #[test]
    fn builds_land_csr_from_grid_and_ignores_sea_zero() {
        // 4x2: [0 1 1 0 / 2 2 3 3]
        let grid = [0, 1, 1, 0, 2, 2, 3, 3];
        let g = AdjacencyGraph::build(4, 4, 2, false, false, &grid, &[]).unwrap();
        assert_eq!(g.offsets.len(), 5);
        assert_eq!(nb(&g, 0), Vec::<u16>::new()); // 海はエッジを持たない
        assert_eq!(nb(&g, 1), vec![2, 3]);
        assert_eq!(nb(&g, 2), vec![1, 3]);
        assert_eq!(nb(&g, 3), vec![1, 2]);
        assert!(g
            .neighbors(ProvinceId(1))
            .iter()
            .all(|e| e.kind == EdgeKind::Land && e.cost >= 1));
        // 範囲外はパニックしない。
        assert!(g.neighbors(ProvinceId(99)).is_empty());
        // 無向: コストは両方向で一致。
        assert_eq!(
            g.neighbors(ProvinceId(1))[0].cost,
            g.neighbors(ProvinceId(2))[0].cost
        );
        // 重心 (通常プロヴィンスは算術平均)。P1 = x∈{1,2}, y=0 → u = 2/4, v = 0.5/2。
        let c1 = g.centroids[1];
        assert!(
            (c1[0] - 0.5).abs() < 1e-6 && (c1[1] - 0.25).abs() < 1e-6,
            "{c1:?}"
        );
        let c3 = g.centroids[3];
        assert!(
            (c3[0] - 0.75).abs() < 1e-6 && (c3[1] - 0.75).abs() < 1e-6,
            "{c3:?}"
        );
    }

    #[test]
    fn wrap_x_connects_seam_and_unwraps_dateline_centroid() {
        // 10x1: P1 = x=9 と x=0 (継ぎ目を跨ぐ)、P2 = x=5。
        let mut grid = vec![0u16; 10];
        grid[9] = 1;
        grid[0] = 1;
        grid[1] = 3;
        grid[5] = 2;
        // wrap なし: P1 の重心は算術平均 (0.5+9.5)/2/10 = 0.5 に飛ぶ。
        let flat = AdjacencyGraph::build(4, 10, 1, false, false, &grid, &[]).unwrap();
        assert!((flat.centroids[1][0] - 0.5).abs() < 1e-6);
        assert!(nb(&flat, 1) == vec![3]);

        let g = AdjacencyGraph::build(4, 10, 1, true, false, &grid, &[]).unwrap();
        // P1 の重心は継ぎ目 (u≈0.0 / 1.0) 付近。0.5 には飛ばない。
        let u = g.centroids[1][0];
        assert!(!(0.05..=0.95).contains(&u), "u = {u}");
        assert!((0.0..1.0).contains(&u));
        // 継ぎ目を跨いだ隣接: x=9 と x=0 は同一 P1 なので、P1-P3 (x=0/x=1) のみ。
        assert_eq!(nb(&g, 1), vec![3]);

        // x=9 (P1) と x=0 (P2) が継ぎ目で隣り合うケース。
        let mut grid2 = vec![0u16; 10];
        grid2[9] = 1;
        grid2[0] = 2;
        let flat = AdjacencyGraph::build(3, 10, 1, false, false, &grid2, &[]).unwrap();
        assert!(nb(&flat, 1).is_empty());
        let g2 = AdjacencyGraph::build(3, 10, 1, true, false, &grid2, &[]).unwrap();
        assert_eq!(nb(&g2, 1), vec![2]);
        assert_eq!(nb(&g2, 2), vec![1]);
        // 距離も継ぎ目を跨いだ最短側 (0.1)。
        let d = g2.centroid_uv_distance(ProvinceId(1), ProvinceId(2));
        assert!((d - 0.1).abs() < 1e-6, "d = {d}");
        // f32 重心の丸めにより ceil が 1 だけ上振れしうる。
        assert!(matches!(g2.neighbors(ProvinceId(1))[0].cost, 1000 | 1001));
    }

    #[test]
    fn wrap_y_connects_vertical_seam() {
        let mut grid = vec![0u16; 4]; // 1x4
        grid[0] = 1;
        grid[3] = 2;
        let flat = AdjacencyGraph::build(3, 1, 4, false, false, &grid, &[]).unwrap();
        assert!(nb(&flat, 1).is_empty());
        let g = AdjacencyGraph::build(3, 1, 4, false, true, &grid, &[]).unwrap();
        assert_eq!(nb(&g, 1), vec![2]);
    }

    #[test]
    fn extra_entries_add_and_override_edges() {
        // 3x1: [1 2 0]、P3 は離れた島。
        let grid = [1, 2, 0];
        let extra = [
            entry(1, 3, EdgeKind::Strait),
            AdjacencyEntry {
                from: 2,
                to: 1,
                kind: EdgeKind::Canal,
                cost_multiplier: Some(0.5),
                through: None,
            },
        ];
        let g = AdjacencyGraph::build(4, 3, 1, false, false, &grid, &extra).unwrap();
        let e12 = g
            .neighbors(ProvinceId(1))
            .iter()
            .find(|e| e.to.0 == 2)
            .unwrap();
        assert_eq!(e12.kind, EdgeKind::Canal); // extra が陸路を上書き
        let e13 = g
            .neighbors(ProvinceId(1))
            .iter()
            .find(|e| e.to.0 == 3)
            .unwrap();
        assert_eq!(e13.kind, EdgeKind::Strait);
        // 逆方向にも登録されている。
        assert_eq!(nb(&g, 3), vec![1]);
        // 乗数 0.5 のエッジがあるので、ヒューリスティックの傾きは 0.5 倍相当まで下がる。
        // 許容的 (実コスト以下) で、乗数 1.0 のときの値 (DIST_SCALE * d) の半分程度である。
        let d = g.centroid_uv_distance(ProvinceId(1), ProvinceId(3));
        let h = g.heuristic(ProvinceId(1), ProvinceId(3));
        assert!(h <= e13.cost, "h = {h}, cost = {}", e13.cost);
        assert!(h <= (DIST_SCALE * 0.5 * d) as u32 + 1, "h = {h}, d = {d}");
        assert!(f64::from(h) >= DIST_SCALE * 0.5 * d * 0.9, "h = {h}, d = {d}");
    }

    #[test]
    fn rejects_bad_extra_entries() {
        let grid = [1, 2, 0];
        let build = |extra: &[AdjacencyEntry]| {
            AdjacencyGraph::build(3, 3, 1, false, false, &grid, extra).unwrap_err()
        };
        assert!(matches!(
            build(&[entry(0, 1, EdgeKind::Strait)]),
            LoadError::UnknownAdjacencyProvince { from: 0, to: 1 }
        ));
        assert!(matches!(
            build(&[entry(1, 3, EdgeKind::Strait)]),
            LoadError::UnknownAdjacencyProvince { .. }
        ));
        assert!(matches!(
            build(&[entry(1, 1, EdgeKind::Strait)]),
            LoadError::SelfAdjacency { province: 1 }
        ));
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let e = AdjacencyEntry {
                from: 1,
                to: 2,
                kind: EdgeKind::Strait,
                cost_multiplier: Some(bad),
                through: None,
            };
            assert!(matches!(
                build(&[e]),
                LoadError::InvalidAdjacencyMultiplier { .. }
            ));
        }
        assert!(matches!(
            build(&[entry(1, 2, EdgeKind::Strait), entry(2, 1, EdgeKind::Canal)]),
            LoadError::DuplicateAdjacency { .. }
        ));
    }

    #[test]
    fn empty_graph_is_safe() {
        let g = AdjacencyGraph::empty();
        assert!(g.neighbors(ProvinceId(0)).is_empty());
        assert!(g.neighbors(ProvinceId(5)).is_empty());
        assert_eq!(g.heuristic(ProvinceId(0), ProvinceId(9)), 0);
        assert_eq!(g.centroid_uv_distance(ProvinceId(0), ProvinceId(9)), 0.0);
        // 空の画像でもビルドできる。
        let g = AdjacencyGraph::build(1, 0, 0, false, false, &[], &[]).unwrap();
        assert_eq!(g, AdjacencyGraph::empty());
    }

    #[test]
    fn heuristic_is_admissible_and_consistent_on_grid() {
        // 20x20 グリッド (各セルが 1 プロヴィンス) 全エッジで一貫性を確認。
        let (w, h) = (20usize, 20usize);
        let grid: Vec<u16> = (0..w * h).map(|i| i as u16 + 1).collect();
        let g =
            AdjacencyGraph::build(w * h + 1, w as u32, h as u32, true, false, &grid, &[]).unwrap();
        for goal in [1u16, 57, 200, 400] {
            for u in 1..=(w * h) as u16 {
                for e in g.neighbors(ProvinceId(u)) {
                    let hu = g.heuristic(ProvinceId(u), ProvinceId(goal));
                    let hv = g.heuristic(e.to, ProvinceId(goal));
                    assert!(hu <= e.cost + hv, "u={u} v={} goal={goal}", e.to.0);
                }
            }
            assert_eq!(g.heuristic(ProvinceId(goal), ProvinceId(goal)), 0);
        }
    }

    /// 始点から全頂点への最短コスト (Dijkstra、テスト用)。
    fn shortest_costs(g: &AdjacencyGraph, start: u16) -> Vec<u32> {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        let mut dist = vec![u32::MAX; g.num_provinces()];
        let mut heap = BinaryHeap::new();
        dist[usize::from(start)] = 0;
        heap.push(Reverse((0u32, start)));
        while let Some(Reverse((d, u))) = heap.pop() {
            if d > dist[usize::from(u)] {
                continue;
            }
            for e in g.neighbors(ProvinceId(u)) {
                let nd = d + e.cost;
                if nd < dist[usize::from(e.to.0)] {
                    dist[usize::from(e.to.0)] = nd;
                    heap.push(Reverse((nd, e.to.0)));
                }
            }
        }
        dist
    }

    /// 全頂点組で `h <= 最短コスト` (許容性) と、全エッジ・全ゴールで一貫性を検証する。
    fn assert_heuristic_admissible_and_consistent(g: &AdjacencyGraph) {
        let n = g.num_provinces() as u16;
        for goal in 1..n {
            assert_eq!(g.heuristic(ProvinceId(goal), ProvinceId(goal)), 0);
            for u in 1..n {
                let hu = g.heuristic(ProvinceId(u), ProvinceId(goal));
                for e in g.neighbors(ProvinceId(u)) {
                    let hv = g.heuristic(e.to, ProvinceId(goal));
                    assert!(hu <= e.cost + hv, "u={u} v={} goal={goal}", e.to.0);
                }
            }
        }
        for s in 1..n {
            let dist = shortest_costs(g, s);
            for t in 1..n {
                let h = g.heuristic(ProvinceId(s), ProvinceId(t));
                assert!(h <= dist[usize::from(t)], "h({s},{t}) = {h} > {}", dist[usize::from(t)]);
            }
        }
    }

    #[test]
    fn heuristic_is_admissible_on_wrap_x_ring_and_cylinder() {
        // 継ぎ目を跨ぐ最短差分が整数でも効く: 1 x 24 のリング (wrap_x のみ)。
        let ring: Vec<u16> = (1..=24).collect();
        let g = AdjacencyGraph::build(25, 24, 1, true, false, &ring, &[]).unwrap();
        assert_heuristic_admissible_and_consistent(&g);
        // 継ぎ目の反対側 (最も遠い 12 ホップ) でも、継ぎ目経由の近い側を過大評価しない。
        let h_near = g.heuristic(ProvinceId(1), ProvinceId(24));
        assert!(h_near <= g.neighbors(ProvinceId(1)).iter().find(|e| e.to.0 == 24).unwrap().cost);
        assert!(g.heuristic(ProvinceId(1), ProvinceId(13)) > 10 * h_near.max(1));

        // 不均一な形 (幅 1〜3 のプロヴィンスが混在する wrap_x の帯 6 x 3)。
        let strip = [
            1, 1, 2, 3, 3, 3, //
            4, 5, 5, 6, 6, 6, //
            7, 8, 9, 9, 10, 10,
        ];
        let g = AdjacencyGraph::build(11, 6, 3, true, false, &strip, &[]).unwrap();
        assert_heuristic_admissible_and_consistent(&g);

        // wrap_x + wrap_y (トーラス) と、海峡 (乗数 1.5) / 運河 (乗数 0.25) を含む場合。
        let torus: Vec<u16> = (1..=48).collect();
        let extra = [
            entry(1, 30, EdgeKind::Strait),
            AdjacencyEntry {
                from: 5,
                to: 44,
                kind: EdgeKind::Canal,
                cost_multiplier: Some(0.25),
                through: None,
            },
        ];
        let g = AdjacencyGraph::build(49, 8, 6, true, true, &torus, &extra).unwrap();
        assert_heuristic_admissible_and_consistent(&g);
    }

    #[test]
    fn heuristic_uses_only_integer_state_and_is_stable_across_builds() {
        // 同じ入力なら傾きも座標も完全に同一 (決定論)。
        let grid: Vec<u16> = (1..=60).collect();
        let a = AdjacencyGraph::build(61, 10, 6, true, false, &grid, &[]).unwrap();
        let b = AdjacencyGraph::build(61, 10, 6, true, false, &grid, &[]).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.int_coords.len(), a.centroids.len());
        // 整数座標は重心を COORD_SCALE 倍して丸めた値で、wrap 軸は周期内に収まる。
        for (c, q) in a.centroids.iter().zip(&a.int_coords).skip(1) {
            assert!((f64::from(c[0]) * COORD_SCALE as f64 - q[0] as f64).abs() <= 0.5 + 1e-9);
            assert!((0..=COORD_SCALE).contains(&q[0]));
        }
        // 傾きは乗数 1.0 の上限 (DIST_SCALE / COORD_SCALE) を超えない。
        assert!(a.heuristic_slope > 0 && a.heuristic_slope <= max_heuristic_slope());
        // エッジの無いグラフは常に 0。
        let lone = AdjacencyGraph::build(3, 3, 1, false, false, &[1, 0, 2], &[]).unwrap();
        assert_eq!(lone.heuristic(ProvinceId(1), ProvinceId(2)), 0);
    }

    #[test]
    fn blocked_suppresses_pixel_edge_and_warns_when_non_adjacent_or_with_multiplier() {
        // [1 2 0 / 3 3 0]: (1,2) と (1,3) と (2,3) が画素隣接。
        let grid = [1, 2, 0, 3, 3, 0];
        let kinds = [
            ProvinceKind::Sea,
            ProvinceKind::Land,
            ProvinceKind::Land,
            ProvinceKind::Land,
        ];
        let extra = [
            // 画素隣接 (1, 2) を Blocked で遮断。cost_multiplier 指定は警告。
            AdjacencyEntry {
                from: 1,
                to: 2,
                kind: EdgeKind::Blocked,
                cost_multiplier: Some(0.0), // Blocked では無視されエラーにもならない
                through: None,
            },
        ];
        let mut warnings = Vec::new();
        let g = AdjacencyGraph::build_with_kinds(&kinds, 3, 2, false, false, &grid, &extra, &mut warnings)
            .unwrap();
        assert_eq!(nb(&g, 1), vec![3]);
        assert_eq!(nb(&g, 2), vec![3]);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("cost_multiplier"), "{warnings:?}");
        assert_eq!(g.blocked_entries(), &[(ProvinceId(1), ProvinceId(2))]);

        // 画素上で非隣接のペア (1, 3 は今回は [1 0 3] にして非隣接にする) を Blocked にすると警告。
        let grid2 = [1, 0, 3];
        let mut warnings2 = Vec::new();
        let g2 = AdjacencyGraph::build_with_kinds(
            &kinds,
            3,
            1,
            false,
            false,
            &grid2,
            &[entry(1, 3, EdgeKind::Blocked)],
            &mut warnings2,
        )
        .unwrap();
        assert!(nb(&g2, 1).is_empty());
        assert_eq!(warnings2.len(), 1, "{warnings2:?}");
        assert!(warnings2[0].contains("隣接") || warnings2[0].contains("pixel-adjacent"));
    }

    #[test]
    fn through_validates_water_province_and_stores_mapping() {
        // P1(Land), P2(Land), P3(Sea), P4(Lake), P5(Impassable)
        let grid = [1, 3, 2, 4, 5, 0];
        let kinds = [
            ProvinceKind::Sea,
            ProvinceKind::Land,
            ProvinceKind::Land,
            ProvinceKind::Sea,
            ProvinceKind::Lake,
            ProvinceKind::Impassable,
        ];
        let ok_extra = [
            AdjacencyEntry {
                from: 1,
                to: 2,
                kind: EdgeKind::Strait,
                cost_multiplier: None,
                through: Some(3),
            },
            AdjacencyEntry {
                from: 2,
                to: 5,
                kind: EdgeKind::Strait,
                cost_multiplier: None,
                through: Some(4),
            },
        ];
        let mut warnings = Vec::new();
        let g = AdjacencyGraph::build_with_kinds(&kinds, 6, 1, false, false, &grid, &ok_extra, &mut warnings)
            .unwrap();
        assert!(warnings.is_empty());
        assert_eq!(g.through(ProvinceId(2), ProvinceId(1)), Some(ProvinceId(3)));
        assert_eq!(g.through(ProvinceId(2), ProvinceId(5)), Some(ProvinceId(4)));
        assert_eq!(g.through(ProvinceId(1), ProvinceId(3)), None);

        for bad_through in [0, 1, 5, 99] {
            let bad = [AdjacencyEntry {
                from: 1,
                to: 2,
                kind: EdgeKind::Strait,
                cost_multiplier: None,
                through: Some(bad_through),
            }];
            let err = AdjacencyGraph::build_with_kinds(
                &kinds,
                6,
                1,
                false,
                false,
                &grid,
                &bad,
                &mut Vec::new(),
            )
            .unwrap_err();
            assert!(
                matches!(err, LoadError::InvalidAdjacencyThrough { through, .. } if through == bad_through),
                "unexpected err for {bad_through}: {err}"
            );
        }
    }
}
