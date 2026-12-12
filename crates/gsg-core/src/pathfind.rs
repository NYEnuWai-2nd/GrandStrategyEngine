//! 世代カウンタ式の再利用可能 A* 経路探索。
//!
//! [`Pathfinder`] は可変スクラッチ領域なので [`crate::World`] の外 (呼び出し側) に保持する。
//! 探索ごとに世代カウンタを 2 進めるだけで `O(1)` 初期化でき、
//! `seen_gen[v]` が `open_mark` (発見済み) / `closed_mark` (最短確定) のどちらかで状態を判別する。

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::adjacency::AdjacencyGraph;
use crate::types::ProvinceId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathResult {
    /// 始点から終点まで (両端含む)。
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
    pub fn new() -> Self {
        Self::default()
    }

    /// `num_provinces` 頂点分のワークスペースを先に確保しておく。
    pub fn with_capacity(num_provinces: usize) -> Self {
        Self {
            generation: 0,
            seen_gen: vec![0; num_provinces],
            g_score: vec![0; num_provinces],
            came_from: vec![0; num_provinces],
            open: BinaryHeap::new(),
        }
    }

    /// A* で `start` から `goal` への最短経路を探す。
    ///
    /// - `start` / `goal` が `ProvinceId(0)`・範囲外・`can_enter` が偽なら `None`。
    /// - `can_enter` は中間頂点にも適用される (`same_owner` 等の通行条件)。
    /// - 初回のワークスペース拡張と結果 `Vec` 以外はアロケーションしない。
    pub fn find_path(
        &mut self,
        graph: &AdjacencyGraph,
        start: ProvinceId,
        goal: ProvinceId,
        can_enter: impl Fn(ProvinceId) -> bool,
    ) -> Option<PathResult> {
        let n = graph.num_provinces();
        if start.0 == 0 || goal.0 == 0 || usize::from(start.0) >= n || usize::from(goal.0) >= n {
            return None;
        }
        if !can_enter(start) || !can_enter(goal) {
            return None;
        }
        if start == goal {
            return Some(PathResult {
                provinces: vec![start],
                total_cost: 0,
            });
        }

        if self.seen_gen.len() < n {
            self.seen_gen.resize(n, 0);
            self.g_score.resize(n, 0);
            self.came_from.resize(n, 0);
        }
        if self.generation >= u32::MAX - 2 {
            self.seen_gen.fill(0);
            self.generation = 0;
        }
        self.generation += 2;
        let open_mark = self.generation - 1;
        let closed_mark = self.generation;

        self.open.clear();
        let s = usize::from(start.0);
        self.seen_gen[s] = open_mark;
        self.g_score[s] = 0;
        self.came_from[s] = start.0;
        self.open
            .push(Reverse((graph.heuristic(start, goal), start.0)));

        while let Some(Reverse((_, u_raw))) = self.open.pop() {
            let u = usize::from(u_raw);
            if self.seen_gen[u] == closed_mark {
                continue; // 古い重複エントリ
            }
            if u_raw == goal.0 {
                return Some(self.reconstruct(start, goal));
            }
            self.seen_gen[u] = closed_mark;
            let g_u = self.g_score[u];
            for edge in graph.neighbors(ProvinceId(u_raw)) {
                let v = usize::from(edge.to.0);
                if self.seen_gen[v] == closed_mark || !can_enter(edge.to) {
                    continue;
                }
                let tentative = g_u.saturating_add(edge.cost);
                let prev = if self.seen_gen[v] == open_mark {
                    self.g_score[v]
                } else {
                    u32::MAX
                };
                if tentative < prev {
                    self.seen_gen[v] = open_mark;
                    self.g_score[v] = tentative;
                    self.came_from[v] = u_raw;
                    self.open.push(Reverse((
                        tentative.saturating_add(graph.heuristic(edge.to, goal)),
                        edge.to.0,
                    )));
                }
            }
        }
        None
    }

    fn reconstruct(&self, start: ProvinceId, goal: ProvinceId) -> PathResult {
        let mut provinces = vec![goal];
        let mut cur = goal.0;
        while cur != start.0 {
            cur = self.came_from[usize::from(cur)];
            provinces.push(ProvinceId(cur));
        }
        provinces.reverse();
        PathResult {
            provinces,
            total_cost: self.g_score[usize::from(goal.0)],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adjacency::{AdjacencyEntry, EdgeKind};

    /// 1 行 `n` 個のプロヴィンス (id = x + 1)。
    fn line(n: u16) -> AdjacencyGraph {
        let grid: Vec<u16> = (1..=n).collect();
        AdjacencyGraph::build(
            usize::from(n) + 1,
            u32::from(n),
            1,
            false,
            false,
            &grid,
            &[],
        )
        .unwrap()
    }

    fn ids(r: &PathResult) -> Vec<u16> {
        r.provinces.iter().map(|p| p.0).collect()
    }

    #[test]
    fn finds_shortest_path_and_reuses_workspace_across_generations() {
        // 3x3: ids 1..=9。
        let grid: Vec<u16> = (1..=9).collect();
        let g = AdjacencyGraph::build(10, 3, 3, false, false, &grid, &[]).unwrap();
        let mut pf = Pathfinder::new();
        let r = pf
            .find_path(&g, ProvinceId(1), ProvinceId(9), |_| true)
            .unwrap();
        assert_eq!(r.provinces.len(), 5); // マンハッタン距離 4 + 1
        assert_eq!(r.provinces.first(), Some(&ProvinceId(1)));
        assert_eq!(r.provinces.last(), Some(&ProvinceId(9)));
        let gen_after_first = pf.generation;
        // 連続探索 (結果は毎回同一、世代カウンタは 2 ずつ進む)。
        for i in 0..50 {
            let a = pf
                .find_path(&g, ProvinceId(1), ProvinceId(9), |_| true)
                .unwrap();
            assert_eq!(a, r, "iteration {i}");
            let b = pf
                .find_path(&g, ProvinceId(9), ProvinceId(1), |_| true)
                .unwrap();
            assert_eq!(b.total_cost, r.total_cost);
        }
        assert_eq!(pf.generation, gen_after_first + 100 * 2);
        // 別の探索結果が前回の状態に汚染されない。
        let c = pf
            .find_path(&g, ProvinceId(4), ProvinceId(6), |_| true)
            .unwrap();
        assert_eq!(ids(&c), vec![4, 5, 6]);
        // 新しい Pathfinder と同じ結果。
        let fresh = Pathfinder::new()
            .find_path(&g, ProvinceId(4), ProvinceId(6), |_| true)
            .unwrap();
        assert_eq!(c, fresh);
    }

    #[test]
    fn start_equals_goal_and_invalid_endpoints() {
        let g = line(3);
        let mut pf = Pathfinder::new();
        let r = pf
            .find_path(&g, ProvinceId(2), ProvinceId(2), |_| true)
            .unwrap();
        assert_eq!(r.provinces, vec![ProvinceId(2)]);
        assert_eq!(r.total_cost, 0);
        assert!(pf
            .find_path(&g, ProvinceId(0), ProvinceId(2), |_| true)
            .is_none());
        assert!(pf
            .find_path(&g, ProvinceId(1), ProvinceId(0), |_| true)
            .is_none());
        assert!(pf
            .find_path(&g, ProvinceId(1), ProvinceId(99), |_| true)
            .is_none());
        // 空グラフ。
        assert!(pf
            .find_path(
                &AdjacencyGraph::empty(),
                ProvinceId(1),
                ProvinceId(2),
                |_| true
            )
            .is_none());
    }

    #[test]
    fn generation_counter_wraparound_at_u32_max_resets_safely() {
        let g = line(5);
        let mut pf = Pathfinder::new();
        let expected = pf
            .find_path(&g, ProvinceId(1), ProvinceId(5), |_| true)
            .unwrap();
        // 古いマークが残っていてもリセットされる。
        pf.generation = u32::MAX - 1;
        pf.seen_gen.fill(u32::MAX - 1);
        let r = pf
            .find_path(&g, ProvinceId(1), ProvinceId(5), |_| true)
            .unwrap();
        assert_eq!(r, expected);
        assert_eq!(pf.generation, 2);
        // 直前 (MAX - 2 ちょうど) でもリセット、MAX - 3 以下は通常加算。
        pf.generation = u32::MAX - 3;
        let r = pf
            .find_path(&g, ProvinceId(1), ProvinceId(5), |_| true)
            .unwrap();
        assert_eq!(r, expected);
        assert_eq!(pf.generation, u32::MAX - 1);
        let r = pf
            .find_path(&g, ProvinceId(1), ProvinceId(5), |_| true)
            .unwrap();
        assert_eq!(r, expected);
        assert_eq!(pf.generation, 2);
    }

    #[test]
    fn can_enter_closure_filters_blocked_provinces_and_sea() {
        // 2x3 グリッド: 1 2 3 / 4 5 6。
        let grid: Vec<u16> = (1..=6).collect();
        let g = AdjacencyGraph::build(7, 3, 2, false, false, &grid, &[]).unwrap();
        let mut pf = Pathfinder::new();
        let open = pf
            .find_path(&g, ProvinceId(1), ProvinceId(3), |_| true)
            .unwrap();
        assert_eq!(ids(&open), vec![1, 2, 3]);
        // 2 を塞ぐと迂回 (1-4-5-6-3)。
        let detour = pf
            .find_path(&g, ProvinceId(1), ProvinceId(3), |p| p.0 != 2)
            .unwrap();
        assert_eq!(ids(&detour), vec![1, 4, 5, 6, 3]);
        assert!(detour.total_cost > open.total_cost);
        // 2 と 5 を塞ぐと到達不可。
        assert!(pf
            .find_path(&g, ProvinceId(1), ProvinceId(3), |p| p.0 != 2 && p.0 != 5)
            .is_none());
        // 始点・終点が通行不可でも None。
        assert!(pf
            .find_path(&g, ProvinceId(1), ProvinceId(3), |p| p.0 != 1)
            .is_none());
        assert!(pf
            .find_path(&g, ProvinceId(1), ProvinceId(3), |p| p.0 != 3)
            .is_none());
        // 隣接外の海 (id 0) は決して経路に含まれない。
        assert!(!detour.provinces.contains(&ProvinceId(0)));
    }

    #[test]
    fn same_owner_style_filter_follows_controller_changes() {
        // 5 つ並び。controller を可変にして same_owner 相当の閉包で探索。
        let g = line(5);
        let mut controller = [0u16, 1, 1, 1, 1, 1];
        let mut pf = Pathfinder::new();
        let start_ctl = controller[1];
        let ok = pf
            .find_path(&g, ProvinceId(1), ProvinceId(5), |p| {
                controller[usize::from(p.0)] == start_ctl
            })
            .unwrap();
        assert_eq!(ids(&ok), vec![1, 2, 3, 4, 5]);
        controller[3] = 2; // 敵が 3 を占領 → 分断
        assert!(pf
            .find_path(&g, ProvinceId(1), ProvinceId(5), |p| {
                controller[usize::from(p.0)] == start_ctl
            })
            .is_none());
        // フィルタなしなら通れる。
        assert!(pf
            .find_path(&g, ProvinceId(1), ProvinceId(5), |_| true)
            .is_some());
    }

    #[test]
    fn strait_edge_connects_disconnected_islands() {
        // [1 2 0 0 3 4]: 2 と 3 の間は海。
        let grid = [1, 2, 0, 0, 3, 4];
        let mut pf = Pathfinder::new();
        let land = AdjacencyGraph::build(5, 6, 1, false, false, &grid, &[]).unwrap();
        assert!(pf
            .find_path(&land, ProvinceId(1), ProvinceId(4), |_| true)
            .is_none());
        let extra = [AdjacencyEntry {
            from: 2,
            to: 3,
            kind: EdgeKind::Strait,
            cost_multiplier: None,
            through: None,
        }];
        let g = AdjacencyGraph::build(5, 6, 1, false, false, &grid, &extra).unwrap();
        let r = pf
            .find_path(&g, ProvinceId(1), ProvinceId(4), |_| true)
            .unwrap();
        assert_eq!(ids(&r), vec![1, 2, 3, 4]);
    }

    #[test]
    fn wrap_x_shortest_goes_through_seam() {
        // 10x1 ring。1 → 10 は継ぎ目越えで 1 ホップ。
        let grid: Vec<u16> = (1..=10).collect();
        let g = AdjacencyGraph::build(11, 10, 1, true, false, &grid, &[]).unwrap();
        let mut pf = Pathfinder::new();
        let r = pf
            .find_path(&g, ProvinceId(1), ProvinceId(10), |_| true)
            .unwrap();
        assert_eq!(ids(&r), vec![1, 10]);
        let r = pf
            .find_path(&g, ProvinceId(2), ProvinceId(9), |_| true)
            .unwrap();
        assert_eq!(ids(&r), vec![2, 1, 10, 9]);
    }

    /// Dijkstra (h = 0) との総コスト一致で A* の最適性を確認する。
    fn dijkstra(g: &AdjacencyGraph, s: u16, t: u16) -> Option<u32> {
        let n = g.num_provinces();
        let mut dist = vec![u32::MAX; n];
        let mut heap = BinaryHeap::new();
        dist[usize::from(s)] = 0;
        heap.push(Reverse((0u32, s)));
        while let Some(Reverse((d, u))) = heap.pop() {
            if d > dist[usize::from(u)] {
                continue;
            }
            if u == t {
                return Some(d);
            }
            for e in g.neighbors(ProvinceId(u)) {
                let nd = d + e.cost;
                if nd < dist[usize::from(e.to.0)] {
                    dist[usize::from(e.to.0)] = nd;
                    heap.push(Reverse((nd, e.to.0)));
                }
            }
        }
        None
    }

    #[test]
    fn synthetic_10000_provinces_csr_build_and_astar_completes_fast() {
        let (w, h) = (100usize, 100usize);
        let grid: Vec<u16> = (1..=(w * h) as u32).map(|i| i as u16).collect();
        let t0 = std::time::Instant::now();
        let g =
            AdjacencyGraph::build(w * h + 1, w as u32, h as u32, true, false, &grid, &[]).unwrap();
        let build_time = t0.elapsed();
        assert_eq!(g.num_provinces(), 10_001);
        // 内部頂点は 4 隣接、wrap_x のため左右端も 4 隣接。上下端のみ 3。
        assert_eq!(g.neighbors(ProvinceId(1)).len(), 3);
        assert_eq!(g.neighbors(ProvinceId(5050)).len(), 4);

        let mut pf = Pathfinder::with_capacity(w * h + 1);
        let t1 = std::time::Instant::now();
        let r = pf
            .find_path(&g, ProvinceId(1), ProvinceId(10_000), |_| true)
            .expect("diagonal path");
        let astar_time = t1.elapsed();
        assert_eq!(r.provinces.first(), Some(&ProvinceId(1)));
        assert_eq!(r.provinces.last(), Some(&ProvinceId(10_000)));
        // wrap_x のため横方向は 1 ホップ、縦 99 ホップ。
        assert_eq!(r.provinces.len(), 1 + 1 + 99);
        assert_eq!(Some(r.total_cost), dijkstra(&g, 1, 10_000));
        // 連続探索でも最適。
        for (s, t) in [(1u16, 5000u16), (250, 9876), (9999, 3), (4321, 1234)] {
            let r = pf
                .find_path(&g, ProvinceId(s), ProvinceId(t), |_| true)
                .unwrap();
            assert_eq!(Some(r.total_cost), dijkstra(&g, s, t), "{s}->{t}");
        }
        // 緩い上限 (デバッグビルドでも十分余裕がある値)。
        assert!(build_time.as_secs() < 5, "build took {build_time:?}");
        assert!(astar_time.as_secs() < 5, "astar took {astar_time:?}");
    }
}
