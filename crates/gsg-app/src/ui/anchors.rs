//! 県の「表示アンカー」: マーカー・ユニット・首都の印・戦闘・カメラ寄せなど、画面に置くものの基準点。
//!
//! `gsg-core` の `adjacency().centroids` は県の全画素の平均で、経路コストの計算に使うため動かせない。
//! 東京と伊豆・小笠原、鹿児島と離島のように離れ小島のある県では、その平均が海の上へ引かれてしまう。
//! ここでは GUI だけの基準点として、県の **最大の 4 連結成分** (画素数が最大。同数なら走査順で先のもの) の中で
//! 縁から最も遠い画素 (距離変換の極大) のあたりを選ぶ。成分の中に必ず収まる。
//!
//! 対象は陸の県だけ (海・湖・通行不能は `gsg-core` の重心のまま)。
//!
//! 縁からの距離が最大の 9 割以上ある画素のうち、成分の重心にいちばん近いものを取る
//! (細長い県で端へ寄らず、丸い県では重心に近い位置になる)。結果はアセット (`asset_data_hash`) ごとに 1 回だけ
//! 計算して保持する。乱数も浮動小数の和の順序依存も無く、同じ地図なら同じ値になる。

use std::cell::RefCell;
use std::sync::Arc;

use gsg_core::{ProvinceId, ProvinceKind, World};

/// 縁からの距離がこの割合 (分子 / 10) 以上の画素を「中央付近」の候補にする。
const CORE_PERCENT: u32 = 9;

/// 県 ID (添字) ごとの表示アンカー (正規化 UV)。画素の無い県は `gsg-core` の重心のまま。
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayAnchors {
    uv: Vec<[f32; 2]>,
}

impl DisplayAnchors {
    pub fn get(&self, id: ProvinceId) -> Option<[f32; 2]> {
        self.uv.get(usize::from(id.0)).copied()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.uv.len()
    }
}

thread_local! {
    /// 直近に使った地図のアンカー (GUI は 1 スレッドで描く)。キーはアセットのデータハッシュ。
    static CACHE: RefCell<Option<(u64, Arc<DisplayAnchors>)>> = const { RefCell::new(None) };
}

/// `world` の表示アンカー。地図が変わったときだけ計算し直す。
pub fn display_anchors(world: &World) -> Arc<DisplayAnchors> {
    let key = world.asset_data_hash();
    CACHE.with(|c| {
        if let Some((k, a)) = c.borrow().as_ref() {
            if *k == key {
                return a.clone();
            }
        }
        let a = Arc::new(compute(world));
        *c.borrow_mut() = Some((key, a.clone()));
        a
    })
}

/// 県 `id` の表示アンカー (UV)。範囲外の ID は `None`。
pub fn anchor_uv(world: &World, id: ProvinceId) -> Option<[f32; 2]> {
    display_anchors(world).get(id)
}

/// 全県のアンカーを求める (キャッシュしない)。
pub fn compute(world: &World) -> DisplayAnchors {
    let mut uv = world.adjacency().centroids.clone();
    let (w, h) = (world.map_width as usize, world.map_height as usize);
    let grid = &world.id_grid;
    if w == 0 || h == 0 || grid.len() != w * h {
        return DisplayAnchors { uv };
    }
    let n = uv.len();
    let (wrap_x, wrap_y) = (world.wrap_x, world.wrap_y);
    let neighbors = |i: usize| -> [Option<usize>; 4] {
        let (x, y) = (i % w, i / w);
        [
            if x > 0 { Some(i - 1) } else if wrap_x && w > 1 { Some(i + w - 1) } else { None },
            if x + 1 < w { Some(i + 1) } else if wrap_x && w > 1 { Some(i + 1 - w) } else { None },
            if y > 0 { Some(i - w) } else if wrap_y && h > 1 { Some(i + w * (h - 1)) } else { None },
            if y + 1 < h { Some(i + w) } else if wrap_y && h > 1 { Some(i - w * (h - 1)) } else { None },
        ]
    };

    // 陸の県だけを対象にする (海・湖・通行不能は重心のまま。画素の大半を占める海を飛ばせて速い)。
    let mut want = vec![false; n];
    for p in world.provinces.iter().filter(|p| p.kind == ProvinceKind::Land) {
        if let Some(w) = want.get_mut(usize::from(p.id.0)) {
            *w = p.id.0 != 0;
        }
    }

    // 1 パス目: 県ごとに最大の連結成分の「種」(走査順で最初の画素) と画素数を求める。
    let mut seen = vec![false; w * h];
    let mut best: Vec<(u32, usize)> = vec![(0, 0); n];
    let mut stack: Vec<usize> = Vec::new();
    for start in 0..w * h {
        let id = grid[start];
        if seen[start] || !want.get(usize::from(id)).copied().unwrap_or(false) {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut count = 0u32;
        while let Some(i) = stack.pop() {
            count += 1;
            for j in neighbors(i).into_iter().flatten() {
                if !seen[j] && grid[j] == id {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        if let Some(b) = best.get_mut(usize::from(id)) {
            if count > b.0 {
                *b = (count, start);
            }
        }
    }

    // 2 パス目: 最大成分だけを、種からの相対座標 (周期を展開した座標) で集めて距離変換する。
    seen.fill(false);
    let mut pixels: Vec<(i32, i32)> = Vec::new();
    let mut stack: Vec<(usize, i32, i32)> = Vec::new();
    let mut visited: Vec<usize> = Vec::new();
    for (id, &(count, seed)) in best.iter().enumerate().skip(1) {
        if count == 0 {
            continue;
        }
        pixels.clear();
        visited.clear();
        seen[seed] = true;
        visited.push(seed);
        stack.push((seed, 0, 0));
        while let Some((i, dx, dy)) = stack.pop() {
            pixels.push((dx, dy));
            let steps = [(-1, 0), (1, 0), (0, -1), (0, 1)];
            for (j, (sx, sy)) in neighbors(i).into_iter().zip(steps) {
                if let Some(j) = j {
                    if !seen[j] && usize::from(grid[j]) == id {
                        seen[j] = true;
                        visited.push(j);
                        stack.push((j, dx + sx, dy + sy));
                    }
                }
            }
        }
        for &i in &visited {
            seen[i] = false;
        }
        let (px, py) = pole(&pixels);
        let (sx, sy) = ((seed % w) as i64, (seed / w) as i64);
        let wrapped = |v: i64, size: usize, wrap: bool| if wrap { v.rem_euclid(size as i64) } else { v.clamp(0, size as i64 - 1) };
        let x = wrapped(sx + i64::from(px), w, wrap_x);
        let y = wrapped(sy + i64::from(py), h, wrap_y);
        uv[id] = [(x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32];
    }
    DisplayAnchors { uv }
}

/// 連結成分の画素 (相対座標) の中で、縁から遠く重心に近い画素 (相対座標) を返す。`pixels` は空でない。
fn pole(pixels: &[(i32, i32)]) -> (i32, i32) {
    let field = DistanceField::new(pixels);
    pick_core(pixels, &field, CORE_PERCENT * 10)
}

/// 連結成分 (相対座標の画素集合) の 3-4 チャムファー距離変換 (整数だけ。隣の画素 = 3、斜め = 4)。
/// 成分の外は 0。M5c の国名ラベルも同じ変換を使う。
pub(super) struct DistanceField {
    min_x: i32,
    min_y: i32,
    bw: usize,
    bh: usize,
    dist: Vec<u32>,
}

impl DistanceField {
    /// `pixels` は空でない。
    pub(super) fn new(pixels: &[(i32, i32)]) -> Self {
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for &(x, y) in pixels {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        // 外側に 1 画素の余白を足した局所格子。
        let bw = (max_x - min_x + 3) as usize;
        let bh = (max_y - min_y + 3) as usize;
        const FAR: u32 = u32::MAX / 2;
        let mut f = Self { min_x, min_y, bw, bh, dist: vec![0u32; bw * bh] };
        for &(x, y) in pixels {
            if let Some(i) = f.index(x, y) {
                f.dist[i] = FAR;
            }
        }
        let dist = &mut f.dist;
        for y in 1..bh - 1 {
            for x in 1..bw - 1 {
                let i = y * bw + x;
                if dist[i] == 0 {
                    continue;
                }
                let d = (dist[i - 1] + 3)
                    .min(dist[i - bw] + 3)
                    .min(dist[i - bw - 1] + 4)
                    .min(dist[i - bw + 1] + 4);
                dist[i] = dist[i].min(d);
            }
        }
        for y in (1..bh - 1).rev() {
            for x in (1..bw - 1).rev() {
                let i = y * bw + x;
                if dist[i] == 0 {
                    continue;
                }
                let d = (dist[i + 1] + 3)
                    .min(dist[i + bw] + 3)
                    .min(dist[i + bw + 1] + 4)
                    .min(dist[i + bw - 1] + 4);
                dist[i] = dist[i].min(d);
            }
        }
        f
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let lx = x - self.min_x + 1;
        let ly = y - self.min_y + 1;
        (lx >= 0 && ly >= 0 && (lx as usize) < self.bw && (ly as usize) < self.bh).then(|| ly as usize * self.bw + lx as usize)
    }

    /// 縁からの距離 (隣の画素 = 3)。成分の外は 0。
    pub(super) fn at(&self, x: i32, y: i32) -> u32 {
        self.index(x, y).map_or(0, |i| self.dist[i])
    }

    /// 成分の中で最も深い距離。
    pub(super) fn deepest(&self) -> u32 {
        self.dist.iter().copied().max().unwrap_or(0)
    }
}

/// 縁からの距離が最大の `percent` % 以上ある画素のうち、成分の重心にいちばん近いもの (相対座標)。
/// 同じ距離なら走査順 (y, x) で先のものを取り、結果を入力の並びに依らせない。
pub(super) fn pick_core(pixels: &[(i32, i32)], field: &DistanceField, percent: u32) -> (i32, i32) {
    let (mut sum_x, mut sum_y) = (0i64, 0i64);
    for &(x, y) in pixels {
        sum_x += i64::from(x);
        sum_y += i64::from(y);
    }
    let deepest = field.deepest();
    let cx = sum_x as f64 / pixels.len() as f64;
    let cy = sum_y as f64 / pixels.len() as f64;
    let mut pick = (f64::INFINITY, pixels[0]);
    for &(x, y) in pixels {
        if u64::from(field.at(x, y)) * 100 < u64::from(deepest) * u64::from(percent) {
            continue;
        }
        let d2 = (f64::from(x) - cx).powi(2) + (f64::from(y) - cy).powi(2);
        if d2 < pick.0 || (d2 == pick.0 && (y, x) < (pick.1 .1, pick.1 .0)) {
            pick = (d2, (x, y));
        }
    }
    pick.1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn load(dir: &str) -> World {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(dir);
        gsg_core::load_from_dir(&root).unwrap_or_else(|e| panic!("{dir} を読み込めること: {e}"))
    }

    /// 県 `id` の 4 連結成分を (画素数, 成分の画素集合のラベル) で返すテスト用の独立実装 (周期は考えない)。
    fn components(world: &World, id: u16) -> Vec<Vec<(usize, usize)>> {
        let (w, h) = (world.map_width as usize, world.map_height as usize);
        let mut seen = vec![false; w * h];
        let mut out = Vec::new();
        for s in 0..w * h {
            if seen[s] || world.id_grid[s] != id {
                continue;
            }
            let mut comp = Vec::new();
            let mut st = vec![s];
            seen[s] = true;
            while let Some(i) = st.pop() {
                let (x, y) = (i % w, i / w);
                comp.push((x, y));
                let mut nb = Vec::new();
                if x > 0 {
                    nb.push(i - 1);
                }
                if x + 1 < w {
                    nb.push(i + 1);
                }
                if y > 0 {
                    nb.push(i - w);
                }
                if y + 1 < h {
                    nb.push(i + w);
                }
                for j in nb {
                    if !seen[j] && world.id_grid[j] == id {
                        seen[j] = true;
                        st.push(j);
                    }
                }
            }
            out.push(comp);
        }
        out
    }

    fn province_named(world: &World, name: &str) -> ProvinceId {
        world
            .provinces
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("{name} がシナリオにあること"))
            .id
    }

    fn pixel_of(world: &World, uv: [f32; 2]) -> (usize, usize) {
        ((uv[0] * world.map_width as f32) as usize, (uv[1] * world.map_height as f32) as usize)
    }

    /// 各県のアンカーは、その県の最大の連結成分の画素の上にある (最大成分が複数なら、どれかの上)。
    #[test]
    fn anchor_lies_inside_the_largest_component_of_every_province() {
        let world = load("assets/prototype");
        let anchors = compute(&world);
        assert_eq!(anchors.len(), world.adjacency().centroids.len());
        for p in world.provinces.iter().filter(|p| p.id.0 != 0) {
            let comps = components(&world, p.id.0);
            if comps.is_empty() {
                continue;
            }
            let biggest = comps.iter().map(Vec::len).max().unwrap();
            let uv = anchors.get(p.id).unwrap();
            let px = pixel_of(&world, uv);
            assert_eq!(world.pick_province_uv(uv[0], uv[1]), p.id, "{}: アンカーが県の上にある", p.name);
            let host = comps.iter().find(|c| c.contains(&px)).unwrap_or_else(|| panic!("{}: 成分が見つからない", p.name));
            assert_eq!(host.len(), biggest, "{}: アンカーは最大成分の上にある", p.name);
        }
    }

    /// 東京のアンカーは本州の上 (伊豆・小笠原の島々ではなく)。コアの重心は島に引かれて本州から外れる。
    #[test]
    fn tokyo_anchor_is_on_honshu_far_from_the_izu_islands() {
        let world = load("assets/prototype");
        let tokyo = province_named(&world, "東京都");
        let comps = components(&world, tokyo.0);
        assert!(comps.len() > 1, "東京は離島を含む (成分 {})", comps.len());
        let main = comps.iter().max_by_key(|c| c.len()).unwrap();
        let anchors = compute(&world);
        let uv = anchors.get(tokyo).unwrap();
        assert!(main.contains(&pixel_of(&world, uv)), "東京のアンカーは本土の成分の上");
        // 島の画素 (本土以外の成分) からアンカーまでは、本土の幅よりずっと離れている。
        let (ax, ay) = pixel_of(&world, uv);
        let nearest_island = comps
            .iter()
            .filter(|c| !std::ptr::eq(*c, main))
            .flatten()
            .map(|&(x, y)| (x as f32 - ax as f32).hypot(y as f32 - ay as f32))
            .fold(f32::INFINITY, f32::min);
        assert!(nearest_island > 3.0, "島からアンカーまでの距離 {nearest_island} 画素");
        // 平均の重心は島に引かれてアンカーより南東へずれる (この修正の動機)。
        let centroid = world.adjacency().centroids[usize::from(tokyo.0)];
        let shift = ((centroid[0] - uv[0]) * world.map_width as f32).hypot((centroid[1] - uv[1]) * world.map_height as f32);
        assert!(shift > 1.0, "重心とアンカーの差 {shift} 画素");
    }

    #[test]
    fn anchors_are_deterministic_and_cached_per_asset() {
        let world = load("assets/prototype");
        assert_eq!(compute(&world), compute(&world));
        let a = display_anchors(&world);
        let b = display_anchors(&world);
        assert!(Arc::ptr_eq(&a, &b), "同じ地図なら計算し直さない");
        assert_eq!(anchor_uv(&world, ProvinceId(1)), a.get(ProvinceId(1)));
        assert_eq!(anchor_uv(&world, ProvinceId(u16::MAX)), None);
    }

    /// 同梱の 2 つの地図で計算時間を測る (`cargo test -p gsg-app anchors -- --nocapture` で表示)。
    #[test]
    fn anchor_computation_is_fast_on_both_maps() {
        for dir in ["assets/prototype", "assets"] {
            let world = load(dir);
            let t = std::time::Instant::now();
            let a = compute(&world);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            eprintln!("{dir}: {}x{} 画素, {} 県, アンカー計算 {ms:.1} ms", world.map_width, world.map_height, a.len());
            // CI の揺れを見込んだゆるい上限 (デバッグビルドでも 2 秒以内)。
            assert!(ms < 2000.0, "{dir}: {ms} ms");
        }
    }
}
