//! 2D マップカメラ。
//!
//! 座標系:
//! - **UV**: マップ全体を `[0,1) x [0,1)` とする正規化座標 (左上原点)。
//! - **スクリーン**: egui の論理ポイント (`egui::Pos2`)。HiDPI 倍率 (125%/150%/200%) は
//!   egui が論理ポイントへ吸収済みなので、ここでは物理ピクセルを一切扱わない。
//!
//! [`Camera2D::visible_uv_bounds`] が「ビューポートに見えている UV 範囲」の唯一の真実源
//! (Single Source of Truth) で、シェーダーへ渡す uniform・ピック・パン・ズームはすべてこれを経由する。

use eframe::egui::{Pos2, Rect, Vec2};

/// ズーム倍率の下限 (1.0 = マップ全体がちょうど収まる)。
pub const MIN_ZOOM: f32 = 0.8;
/// ズーム倍率の上限。
pub const MAX_ZOOM: f32 = 32.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera2D {
    /// ビューポート中心が指すマップ UV。
    pub center_uv: [f32; 2],
    /// 1.0 でマップ全体がアスペクト比を保ったままビューポートに内接する。
    pub zoom: f32,
    /// 横方向 (X) にシームレスループするか (例: メルカトル図法の筒状世界地図)。
    pub wrap_x: bool,
    /// 縦方向 (Y) にシームレスループするか。
    pub wrap_y: bool,
}

impl Default for Camera2D {
    fn default() -> Self {
        Self {
            center_uv: [0.5, 0.5],
            zoom: 1.0,
            wrap_x: false,
            wrap_y: false,
        }
    }
}

impl Camera2D {
    /// 初期状態 (全体表示) に戻す (ラップ設定は維持)。
    pub fn reset(&mut self) {
        self.center_uv = [0.5, 0.5];
        self.zoom = 1.0;
    }

    /// 指定したマップ UV がビューポート中央に来るよう移動する。
    pub fn center_on(&mut self, uv: [f32; 2]) {
        if uv[0].is_finite() && uv[1].is_finite() {
            self.center_uv = uv;
            self.clamp_center();
        }
    }

    /// マップのラップ設定を反映し、中心座標を正規化する。
    pub fn set_wrap(&mut self, wrap_x: bool, wrap_y: bool) {
        self.wrap_x = wrap_x;
        self.wrap_y = wrap_y;
        self.clamp_center();
    }

    /// ビューポートに見えている UV 範囲 `(uv_min, uv_max)`。
    ///
    /// マップのピクセルアスペクト比 (`map_w / map_h`) とビューポートのアスペクト比から、
    /// ズーム 1.0 でマップ全体が内接 (contain) するよう短辺側を合わせる。
    /// これにより 1 マップテクセルは常に正方形で表示され、引き伸ばされない。
    pub fn visible_uv_bounds(&self, viewport_size: Vec2, map_size: (u32, u32)) -> ([f32; 2], [f32; 2]) {
        let span = self.uv_span(viewport_size, map_size);
        let half = [span[0] * 0.5, span[1] * 0.5];
        (
            [self.center_uv[0] - half[0], self.center_uv[1] - half[1]],
            [self.center_uv[0] + half[0], self.center_uv[1] + half[1]],
        )
    }

    /// 可視範囲の UV 幅・高さ。
    fn uv_span(&self, viewport_size: Vec2, map_size: (u32, u32)) -> [f32; 2] {
        let vw = viewport_size.x.max(1.0);
        let vh = viewport_size.y.max(1.0);
        let mw = map_size.0.max(1) as f32;
        let mh = map_size.1.max(1) as f32;
        let viewport_aspect = vw / vh;
        let map_aspect = mw / mh;
        let zoom = self.zoom.max(f32::EPSILON);
        if viewport_aspect >= map_aspect {
            // ビューポートの方が横長 → 高さを合わせ、横は余白。
            [viewport_aspect / map_aspect / zoom, 1.0 / zoom]
        } else {
            // ビューポートの方が縦長 → 幅を合わせ、縦は余白。
            [1.0 / zoom, map_aspect / viewport_aspect / zoom]
        }
    }

    /// 論理ポイント 1 つあたりの UV 幅 (`[du, dv]`)。シェーダーの境界線半径計算に使う。
    pub fn uv_per_point(&self, viewport_size: Vec2, map_size: (u32, u32)) -> [f32; 2] {
        let span = self.uv_span(viewport_size, map_size);
        [span[0] / viewport_size.x.max(1.0), span[1] / viewport_size.y.max(1.0)]
    }

    /// スクリーン座標 (論理ポイント) → マップ UV。
    ///
    /// `t = (pointer - rect.min) / rect.size()` は論理ポイント同士の比なので
    /// DPI スケーリングに依存せず、シェーダー側の `mix(uv_min, uv_max, frag_uv)` と厳密に一致する。
    pub fn screen_to_uv(&self, pointer_pos: Pos2, viewport_rect: Rect, map_size: (u32, u32)) -> [f32; 2] {
        let (uv_min, uv_max) = self.visible_uv_bounds(viewport_rect.size(), map_size);
        let size = viewport_rect.size();
        let t = [
            (pointer_pos.x - viewport_rect.min.x) / size.x.max(1.0),
            (pointer_pos.y - viewport_rect.min.y) / size.y.max(1.0),
        ];
        [
            uv_min[0] + t[0] * (uv_max[0] - uv_min[0]),
            uv_min[1] + t[1] * (uv_max[1] - uv_min[1]),
        ]
    }

    /// マップ UV → スクリーン座標 (論理ポイント)。[`Self::screen_to_uv`] の逆変換。
    pub fn uv_to_screen(&self, uv: [f32; 2], viewport_rect: Rect, map_size: (u32, u32)) -> Pos2 {
        let (uv_min, uv_max) = self.visible_uv_bounds(viewport_rect.size(), map_size);
        let t = [
            (uv[0] - uv_min[0]) / (uv_max[0] - uv_min[0]),
            (uv[1] - uv_min[1]) / (uv_max[1] - uv_min[1]),
        ];
        Pos2::new(
            viewport_rect.min.x + t[0] * viewport_rect.width(),
            viewport_rect.min.y + t[1] * viewport_rect.height(),
        )
    }

    /// 2 点の UV 座標 `from` → `to` 間の最短変位 `[du, dv]` を返す。
    ///
    /// ラップ有効軸では `[0, 1)` に正規化した上で `|d| <= 0.5` の短い側を選択する。
    /// 無効軸では単純差分 `to - from` を返す。非有限値を含む場合は `[0.0, 0.0]`。
    /// (描画は `project_uv_segment` が同じ軸計算を内部で行うため、現状はテスト検証用。)
    #[cfg(test)]
    pub fn shortest_uv_delta(&self, from: [f32; 2], to: [f32; 2]) -> [f32; 2] {
        [
            shortest_axis_delta(from[0], to[0], self.wrap_x).unwrap_or(0.0),
            shortest_axis_delta(from[1], to[1], self.wrap_y).unwrap_or(0.0),
        ]
    }

    /// 単一 UV 点を、ビューポート内に見えるすべての周期コピーのスクリーン座標へ投影する。
    ///
    /// 経路の始点・終点・中継点マーカー描画に用いる。`wrap_x` / `wrap_y` 無効時は最大 1 点、
    /// 有効時は全体縮小表示などで同一地点が複数回見えている場合に複数点を返す。
    pub fn project_uv_point(
        &self,
        uv: [f32; 2],
        viewport_rect: Rect,
        map_size: (u32, u32),
    ) -> Vec<Pos2> {
        let (uv_min, uv_max) = self.visible_uv_bounds(viewport_rect.size(), map_size);
        let Some((ax, _, kx_range)) =
            wrapped_segment_axis(uv[0], uv[0], self.wrap_x, uv_min[0], uv_max[0])
        else {
            return Vec::new();
        };
        let Some((ay, _, ky_range)) =
            wrapped_segment_axis(uv[1], uv[1], self.wrap_y, uv_min[1], uv_max[1])
        else {
            return Vec::new();
        };

        let mut out = Vec::new();
        for ky in ky_range {
            let v = ay + ky as f32;
            for kx in kx_range.clone() {
                let u = ax + kx as f32;
                out.push(self.uv_to_screen([u, v], viewport_rect, map_size));
            }
        }
        out
    }

    /// 2 点 UV (`a` → `b`) を結ぶ線分を、最短側 (`|du| <= 0.5`) かつビューポートと交差する
    /// すべての周期コピーについてスクリーン座標ペア `(p0, p1)` へ投影する。
    ///
    /// 日付変更線を跨ぐ場合や全体縮小表示時に同一線分が画面左右に重複表示される場合も、
    /// 可視範囲と交差するすべてのシフト `k` を漏れなく返す。
    pub fn project_uv_segment(
        &self,
        a: [f32; 2],
        b: [f32; 2],
        viewport_rect: Rect,
        map_size: (u32, u32),
    ) -> Vec<(Pos2, Pos2)> {
        let (uv_min, uv_max) = self.visible_uv_bounds(viewport_rect.size(), map_size);
        let Some((ax, du, kx_range)) =
            wrapped_segment_axis(a[0], b[0], self.wrap_x, uv_min[0], uv_max[0])
        else {
            return Vec::new();
        };
        let Some((ay, dv, ky_range)) =
            wrapped_segment_axis(a[1], b[1], self.wrap_y, uv_min[1], uv_max[1])
        else {
            return Vec::new();
        };

        let mut out = Vec::new();
        for ky in ky_range {
            let v0 = ay + ky as f32;
            let v1 = v0 + dv;
            for kx in kx_range.clone() {
                let u0 = ax + kx as f32;
                let u1 = u0 + du;
                let p0 = self.uv_to_screen([u0, v0], viewport_rect, map_size);
                let p1 = self.uv_to_screen([u1, v1], viewport_rect, map_size);
                out.push((p0, p1));
            }
        }
        out
    }

    /// [`Self::project_uv_segment`] の結果を [`clip_segment_to_rect`] で `clip_rect` に切り詰める。
    ///
    /// 高ズーム時に画面外へ大きくはみ出す破線・太線が大量の頂点を生成するのを防ぐために、
    /// `clip_rect` には通常 `viewport_rect.expand(16.0)` などを渡す。
    pub fn project_uv_segment_clipped(
        &self,
        a: [f32; 2],
        b: [f32; 2],
        viewport_rect: Rect,
        clip_rect: Rect,
        map_size: (u32, u32),
    ) -> Vec<(Pos2, Pos2)> {
        self.project_uv_segment(a, b, viewport_rect, map_size)
            .into_iter()
            .filter_map(|(p0, p1)| clip_segment_to_rect(p0, p1, clip_rect))
            .collect()
    }

    /// ドラッグパン。`pointer_delta` (論理ポイント) だけマップを手で掴んで動かす。
    pub fn pan_by_screen_delta(&mut self, pointer_delta: Vec2, viewport_size: Vec2, map_size: (u32, u32)) {
        let per_pt = self.uv_per_point(viewport_size, map_size);
        self.center_uv[0] -= pointer_delta.x * per_pt[0];
        self.center_uv[1] -= pointer_delta.y * per_pt[1];
        self.clamp_center();
    }

    /// カーソル中心ズーム。`factor > 1` で拡大。
    ///
    /// ズーム前後でカーソル直下のマップ UV が不変になるよう `center_uv` を補正する。
    pub fn zoom_at(&mut self, factor: f32, pointer_pos: Pos2, viewport_rect: Rect, map_size: (u32, u32)) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let anchor_uv = self.screen_to_uv(pointer_pos, viewport_rect, map_size);
        let new_zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if new_zoom == self.zoom {
            return;
        }
        self.zoom = new_zoom;
        let size = viewport_rect.size();
        let t = [
            (pointer_pos.x - viewport_rect.min.x) / size.x.max(1.0),
            (pointer_pos.y - viewport_rect.min.y) / size.y.max(1.0),
        ];
        let span = self.uv_span(size, map_size);
        // anchor_uv = center - span/2 + t*span  →  center = anchor_uv - (t - 0.5) * span
        self.center_uv = [
            anchor_uv[0] - (t[0] - 0.5) * span[0],
            anchor_uv[1] - (t[1] - 0.5) * span[1],
        ];
        self.clamp_center();
    }

    /// ループ有効軸は `[0,1)` へ周期折り返し、無効軸は `[0,1]` にクランプする。
    fn clamp_center(&mut self) {
        let wraps = [self.wrap_x, self.wrap_y];
        for (c, wrap) in self.center_uv.iter_mut().zip(wraps) {
            if !c.is_finite() {
                *c = 0.5;
            } else if wrap {
                *c = wrap_01(*c);
            } else {
                *c = c.clamp(0.0, 1.0);
            }
        }
    }
}

/// 値を `[0.0, 1.0)` に周期折り返しする (`rem_euclid` が `1.0` へ丸められた場合も `0.0` に揃える)。
#[inline]
fn wrap_01(v: f32) -> f32 {
    let w = v.rem_euclid(1.0);
    if w >= 1.0 { 0.0 } else { w }
}

/// 1 軸上の `from` → `to` 最短変位。`wrap` 有効時は `[0, 1)` 正規化後に `|d| <= 0.5` を選ぶ。
fn shortest_axis_delta(from: f32, to: f32, wrap: bool) -> Option<f32> {
    if !from.is_finite() || !to.is_finite() {
        return None;
    }
    if wrap {
        let a = wrap_01(from);
        let b = wrap_01(to);
        let mut d = b - a;
        if d > 0.5 {
            d -= 1.0;
        } else if d < -0.5 {
            d += 1.0;
        }
        Some(d)
    } else {
        Some(to - from)
    }
}

/// 1 軸上の基準位置 `a_base`・変位 `delta`・可視範囲 `[uv_min, uv_max]` と交差する整数シフト範囲を返す。
fn wrapped_segment_axis(
    a: f32,
    b: f32,
    wrap: bool,
    uv_min: f32,
    uv_max: f32,
) -> Option<(f32, f32, std::ops::RangeInclusive<i32>)> {
    if !uv_min.is_finite() || !uv_max.is_finite() || uv_min > uv_max {
        return None;
    }
    let delta = shortest_axis_delta(a, b, wrap)?;
    let a_base = if wrap { wrap_01(a) } else { a };
    let seg_min = a_base.min(a_base + delta);
    let seg_max = a_base.max(a_base + delta);

    if wrap {
        let k_min = (uv_min - seg_max).ceil();
        let k_max = (uv_max - seg_min).floor();
        if !k_min.is_finite() || !k_max.is_finite() || k_min > k_max {
            return None;
        }
        // 異常な zoom 値で巨大ループになるのを防ぐ。
        let k_min_i = k_min.clamp(-1024.0, 1024.0) as i32;
        let k_max_i = k_max.clamp(-1024.0, 1024.0) as i32;
        if k_min_i > k_max_i {
            return None;
        }
        Some((a_base, delta, k_min_i..=k_max_i))
    } else if seg_max >= uv_min && seg_min <= uv_max {
        Some((a_base, delta, 0..=0))
    } else {
        None
    }
}

/// Liang-Barsky アルゴリズムにより線分 `(p0, p1)` を `rect` 内にクリップする。
///
/// 線分が `rect` と交差しない場合、または入力座標・矩形が非有限・空 (`width < 0` / `height < 0`)
/// の場合は `None` を返す。`Some((c0, c1))` を返すときは元の向き `p0 -> p1` を保ち、
/// 端点 `c0, c1` はともに `rect.contains(...)` を満たす。
pub fn clip_segment_to_rect(p0: Pos2, p1: Pos2, rect: Rect) -> Option<(Pos2, Pos2)> {
    if !p0.x.is_finite()
        || !p0.y.is_finite()
        || !p1.x.is_finite()
        || !p1.y.is_finite()
        || !rect.min.x.is_finite()
        || !rect.min.y.is_finite()
        || !rect.max.x.is_finite()
        || !rect.max.y.is_finite()
        || rect.min.x > rect.max.x
        || rect.min.y > rect.max.y
    {
        return None;
    }

    let x0 = f64::from(p0.x);
    let y0 = f64::from(p0.y);
    let dx = f64::from(p1.x) - x0;
    let dy = f64::from(p1.y) - y0;

    let min_x = f64::from(rect.min.x);
    let max_x = f64::from(rect.max.x);
    let min_y = f64::from(rect.min.y);
    let max_y = f64::from(rect.max.y);

    let edges = [
        (-dx, x0 - min_x),
        (dx, max_x - x0),
        (-dy, y0 - min_y),
        (dy, max_y - y0),
    ];

    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;

    for (p, q) in edges {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }

    if t0 > t1 {
        return None;
    }

    let c0 = if t0 == 0.0 {
        p0
    } else {
        Pos2::new(
            ((x0 + t0 * dx) as f32).clamp(rect.min.x, rect.max.x),
            ((y0 + t0 * dy) as f32).clamp(rect.min.y, rect.max.y),
        )
    };
    let c1 = if t1 == 1.0 {
        p1
    } else {
        Pos2::new(
            ((x0 + t1 * dx) as f32).clamp(rect.min.x, rect.max.x),
            ((y0 + t1 * dy) as f32).clamp(rect.min.y, rect.max.y),
        )
    };

    Some((c0, c1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-4;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
    }

    fn approx(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < EPS && (a[1] - b[1]).abs() < EPS
    }

    /// 1 UV 単位あたりのスクリーンポイント数を各軸で求め、テクセルが正方形か検証する。
    fn texel_aspect(cam: &Camera2D, vp: Vec2, map: (u32, u32)) -> f32 {
        let (min, max) = cam.visible_uv_bounds(vp, map);
        let px_per_texel_x = vp.x / ((max[0] - min[0]) * map.0 as f32);
        let px_per_texel_y = vp.y / ((max[1] - min[1]) * map.1 as f32);
        px_per_texel_x / px_per_texel_y
    }

    #[test]
    fn aspect_ratio_preserved_for_wide_and_tall_viewports() {
        let map = (2048, 4096); // 縦長マップ (日本)
        for vp in [
            Vec2::new(1920.0, 1080.0),
            Vec2::new(800.0, 1600.0),
            Vec2::new(300.0, 299.0),
            Vec2::new(1000.0, 2000.0),
        ] {
            for zoom in [MIN_ZOOM, 1.0, 3.7, MAX_ZOOM] {
                let cam = Camera2D {
                    center_uv: [0.3, 0.6],
                    zoom,
                    ..Default::default()
                };
                assert!((texel_aspect(&cam, vp, map) - 1.0).abs() < 1e-3, "vp={vp:?} zoom={zoom}");
            }
        }
    }

    #[test]
    fn zoom_one_fits_whole_map() {
        let cam = Camera2D::default();
        // 横長ビューポート × 縦長マップ: 縦がちょうど [0,1]、横は余白。
        let (min, max) = cam.visible_uv_bounds(Vec2::new(1600.0, 900.0), (1000, 2000));
        assert!(approx([min[1], max[1]], [0.0, 1.0]));
        assert!(min[0] < 0.0 && max[0] > 1.0);
        // 縦長ビューポート × 横長マップ: 横がちょうど [0,1]。
        let (min, max) = cam.visible_uv_bounds(Vec2::new(600.0, 1200.0), (2000, 1000));
        assert!(approx([min[0], max[0]], [0.0, 1.0]));
        assert!(min[1] < 0.0 && max[1] > 1.0);
    }

    #[test]
    fn screen_uv_round_trip() {
        let map = (1536, 2048);
        let vp = rect(37.5, 64.25, 1283.0, 711.0);
        let cam = Camera2D {
            center_uv: [0.42, 0.61],
            zoom: 5.3,
            ..Default::default()
        };
        for &(x, y) in &[(37.5, 64.25), (500.0, 400.0), (1320.5, 775.25), (900.1, 100.9)] {
            let p = Pos2::new(x, y);
            let uv = cam.screen_to_uv(p, vp, map);
            let back = cam.uv_to_screen(uv, vp, map);
            assert!((back - p).length() < 1e-2, "{p:?} -> {uv:?} -> {back:?}");
        }
        // 角は visible_uv_bounds と一致する。
        let (min, max) = cam.visible_uv_bounds(vp.size(), map);
        assert!(approx(cam.screen_to_uv(vp.min, vp, map), min));
        assert!(approx(cam.screen_to_uv(vp.max, vp, map), max));
        assert!(approx(cam.screen_to_uv(vp.center(), vp, map), cam.center_uv));
    }

    #[test]
    fn hidpi_independent() {
        // 同じ論理ポイント配置なら DPI 倍率に関係なく同じ UV になる
        // (egui は物理ピクセルを論理ポイントへ正規化済み)。比が同じなら結果も同じ。
        let map = (1024, 1024);
        let cam = Camera2D {
            center_uv: [0.5, 0.5],
            zoom: 2.0,
            ..Default::default()
        };
        let logical = cam.screen_to_uv(Pos2::new(250.0, 100.0), rect(0.0, 0.0, 1000.0, 800.0), map);
        for scale in [1.25_f32, 1.5, 2.0] {
            let phys = cam.screen_to_uv(
                Pos2::new(250.0 * scale, 100.0 * scale),
                rect(0.0, 0.0, 1000.0 * scale, 800.0 * scale),
                map,
            );
            assert!(approx(logical, phys), "scale {scale}");
        }
    }

    #[test]
    fn cursor_centered_zoom_keeps_uv_under_cursor() {
        let map = (2048, 4096);
        let vp = rect(0.0, 40.0, 1600.0, 860.0);
        let mut cam = Camera2D::default();
        let cursor = Pos2::new(700.0, 300.0);
        let before = cam.screen_to_uv(cursor, vp, map);
        for factor in [1.1_f32, 1.5, 2.0, 0.9, 3.0, 0.75] {
            let pre = cam.screen_to_uv(cursor, vp, map);
            cam.zoom_at(factor, cursor, vp, map);
            let post = cam.screen_to_uv(cursor, vp, map);
            assert!(approx(pre, post), "factor {factor}: {pre:?} -> {post:?}");
        }
        assert!(approx(before, cam.screen_to_uv(cursor, vp, map)));
        assert!(cam.zoom > 1.0);
    }

    #[test]
    fn zoom_is_clamped() {
        let map = (100, 100);
        let vp = rect(0.0, 0.0, 400.0, 400.0);
        let mut cam = Camera2D::default();
        cam.zoom_at(1000.0, vp.center(), vp, map);
        assert_eq!(cam.zoom, MAX_ZOOM);
        cam.zoom_at(1e-6, vp.center(), vp, map);
        assert_eq!(cam.zoom, MIN_ZOOM);
        cam.zoom_at(f32::NAN, vp.center(), vp, map);
        assert_eq!(cam.zoom, MIN_ZOOM);
    }

    #[test]
    fn pan_moves_map_with_pointer_and_clamps() {
        let map = (1000, 1000);
        let vp = rect(0.0, 0.0, 500.0, 500.0);
        let mut cam = Camera2D {
            center_uv: [0.5, 0.5],
            zoom: 4.0,
            ..Default::default()
        };
        let grab = Pos2::new(100.0, 120.0);
        let uv_under = cam.screen_to_uv(grab, vp, map);
        let delta = Vec2::new(30.0, -20.0);
        cam.pan_by_screen_delta(delta, vp.size(), map);
        // 掴んだ地点がポインタに追従する。
        assert!(approx(cam.screen_to_uv(grab + delta, vp, map), uv_under));

        cam.pan_by_screen_delta(Vec2::new(-1.0e6, 1.0e6), vp.size(), map);
        assert_eq!(cam.center_uv, [1.0, 0.0]);

        cam.reset();
        assert_eq!(cam, Camera2D::default());
    }

    #[test]
    fn pan_wraps_continuously_when_wrap_enabled() {
        let map = (1000, 1000);
        let vp = Vec2::new(500.0, 500.0);
        let mut cam = Camera2D {
            center_uv: [0.9, 0.5],
            zoom: 2.0,
            wrap_x: true,
            wrap_y: false,
        };
        // 左へドラッグ (delta.x < 0) → center_uv.x が増え、1.0 を超えて 0.1 付近へ折り返す。
        // zoom=2, vp=500 -> uv_per_point = 0.5 / 500 = 0.001, delta=-200 -> +0.2 -> 1.1 -> 0.1
        cam.pan_by_screen_delta(Vec2::new(-200.0, 0.0), vp, map);
        assert!(approx(cam.center_uv, [0.1, 0.5]), "got {:?}", cam.center_uv);

        // 右へドラッグ (delta.x > 0) → 0.0 を跨いで 0.9 へ戻る。
        cam.pan_by_screen_delta(Vec2::new(200.0, 0.0), vp, map);
        assert!(approx(cam.center_uv, [0.9, 0.5]), "got {:?}", cam.center_uv);

        // reset でも wrap_x は維持される。
        cam.reset();
        assert!(cam.wrap_x && !cam.wrap_y);
        assert_eq!(cam.center_uv, [0.5, 0.5]);
    }

    #[test]
    fn wrap_x_shortest_segment_crosses_seam_instead_of_long_way() {
        let map = (2000, 1000);
        let vp = rect(0.0, 0.0, 1000.0, 500.0);
        // カメラは日付変更線 u = 0.0 上に中心がある。
        let cam = Camera2D {
            center_uv: [0.0, 0.5],
            zoom: 2.0,
            wrap_x: true,
            wrap_y: false,
        };
        // u = 0.95 -> 0.05 は最短側 (+0.10) を選ぶべきで、中央経由 (-0.90) にはならない。
        let delta = cam.shortest_uv_delta([0.95, 0.5], [0.05, 0.5]);
        assert!(approx(delta, [0.10, 0.0]), "delta={delta:?}");

        let segs = cam.project_uv_segment([0.95, 0.5], [0.05, 0.5], vp, map);
        assert_eq!(segs.len(), 1, "segs={segs:?}");
        let (p0, p1) = segs[0];
        // zoom=2, アスペクト一致 (2:1) → 可視 UV X は [-0.25, +0.25] (幅 0.5)。
        // u = -0.05 は t = 0.4 → x = 400、u = +0.05 は t = 0.6 → x = 600。
        assert!((p0.x - 400.0).abs() < 1e-2 && (p0.y - 250.0).abs() < 1e-2, "p0={p0:?}");
        assert!((p1.x - 600.0).abs() < 1e-2 && (p1.y - 250.0).abs() < 1e-2, "p1={p1:?}");
        assert!((p1.x - p0.x) < 250.0, "must cross seam instead of long way");

        // 逆向き (0.05 -> 0.95) でも同様に短い側 (-0.10) で日付変更線を跨ぐ。
        let rev = cam.project_uv_segment([0.05, 0.5], [0.95, 0.5], vp, map);
        assert_eq!(rev.len(), 1);
        assert!((rev[0].0.x - 600.0).abs() < 1e-2);
        assert!((rev[0].1.x - 400.0).abs() < 1e-2);
    }

    #[test]
    fn wrap_x_emits_multiple_visible_copies_when_zoomed_out() {
        let map = (1000, 1000);
        let vp = rect(0.0, 0.0, 1000.0, 1000.0);
        let cam = Camera2D {
            center_uv: [0.5, 0.5],
            zoom: MIN_ZOOM, // 0.8 -> 可視 UV は [-0.125, 1.125]
            wrap_x: true,
            wrap_y: false,
        };
        // 日付変更線跨ぎの線分 0.95 -> 0.05 は左右両端に 2 本現れる。
        let segs = cam.project_uv_segment([0.95, 0.5], [0.05, 0.5], vp, map);
        assert_eq!(segs.len(), 2, "expected 2 periodic copies, got {segs:?}");
        for &(p0, p1) in &segs {
            // どちらも最短長 (0.1 UV = 0.1 / 1.25 * 1000 = 80pt) のまま。
            assert!(((p1.x - p0.x) - 80.0).abs() < 1e-2, "len={}", p1.x - p0.x);
        }

        // 点投影も両端に 2 回現れる (u = 0.05 -> u = 0.05 と u = 1.05)。
        let pts = cam.project_uv_point([0.05, 0.5], vp, map);
        assert_eq!(pts.len(), 2, "pts={pts:?}");
    }

    #[test]
    fn wrap_y_shortest_segment_and_non_wrapped_culling() {
        let map = (1000, 1000);
        let vp = rect(0.0, 0.0, 500.0, 500.0);

        // wrap_y 有効時は Y 方向も最短側で折り返す。
        let cam_y = Camera2D {
            center_uv: [0.5, 0.0],
            zoom: 2.0,
            wrap_x: false,
            wrap_y: true,
        };
        let segs = cam_y.project_uv_segment([0.5, 0.95], [0.5, 0.05], vp, map);
        assert_eq!(segs.len(), 1);
        assert!((segs[0].0.y - 200.0).abs() < 1e-2);
        assert!((segs[0].1.y - 300.0).abs() < 1e-2);

        // wrap 無効時は長経路をそのまま使い、完全に画面外なら空になる。
        let cam_plain = Camera2D {
            center_uv: [0.5, 0.5],
            zoom: 4.0, // 可視範囲 [0.375, 0.625]
            wrap_x: false,
            wrap_y: false,
        };
        assert_eq!(cam_plain.shortest_uv_delta([0.95, 0.5], [0.05, 0.5]), [-0.90, 0.0]);
        assert!(
            cam_plain
                .project_uv_segment([0.05, 0.1], [0.15, 0.2], vp, map)
                .is_empty()
        );
    }

    #[test]
    fn segment_clipping_stays_inside_viewport_rect() {
        let clip = rect(100.0, 50.0, 400.0, 300.0); // [100..500] x [50..350]

        // 完全内側: 変化なし。
        let inside = clip_segment_to_rect(Pos2::new(150.0, 100.0), Pos2::new(400.0, 300.0), clip);
        assert_eq!(inside, Some((Pos2::new(150.0, 100.0), Pos2::new(400.0, 300.0))));

        // 斜め横断: 左右上下境界で切り詰められ、向きを保ったまま clip 内に収まる。
        let (c0, c1) =
            clip_segment_to_rect(Pos2::new(0.0, 200.0), Pos2::new(600.0, 200.0), clip).unwrap();
        assert_eq!(c0, Pos2::new(100.0, 200.0));
        assert_eq!(c1, Pos2::new(500.0, 200.0));
        assert!(clip.contains(c0) && clip.contains(c1));

        // 巨大座標 (32x ズーム想定の画面外頂点) でも高精度にクリップされる。
        let (c0, c1) = clip_segment_to_rect(
            Pos2::new(-100_000.0, -50_000.0),
            Pos2::new(100_600.0, 50_400.0),
            clip,
        )
        .unwrap();
        assert!(clip.contains(c0) && clip.contains(c1));
        assert!((c0.x - 100.0).abs() < 1e-2);
        assert!((c1.x - 500.0).abs() < 1e-2);

        // 完全外側 (平行および斜めコーナー外)。
        assert_eq!(
            clip_segment_to_rect(Pos2::new(50.0, 0.0), Pos2::new(50.0, 400.0), clip),
            None
        );
        assert_eq!(
            clip_segment_to_rect(Pos2::new(0.0, 100.0), Pos2::new(100.0, 0.0), clip),
            None
        );

        // 境界上・角1点接触・非有限値・空矩形。
        assert_eq!(
            clip_segment_to_rect(Pos2::new(50.0, 50.0), Pos2::new(600.0, 50.0), clip),
            Some((Pos2::new(100.0, 50.0), Pos2::new(500.0, 50.0)))
        );
        assert_eq!(
            clip_segment_to_rect(Pos2::new(90.0, 60.0), Pos2::new(110.0, 40.0), clip),
            Some((Pos2::new(100.0, 50.0), Pos2::new(100.0, 50.0)))
        );
        assert_eq!(
            clip_segment_to_rect(Pos2::new(f32::NAN, 100.0), Pos2::new(200.0, 200.0), clip),
            None
        );
        assert_eq!(
            clip_segment_to_rect(Pos2::new(150.0, 150.0), Pos2::new(200.0, 200.0), Rect::NOTHING),
            None
        );
    }

    #[test]
    fn project_uv_segment_clipped_combines_wrap_and_clip() {
        let map = (2000, 1000);
        let vp = rect(100.0, 50.0, 800.0, 400.0);
        let cam = Camera2D {
            center_uv: [0.0, 0.5],
            zoom: 4.0, // 可視 X: [-0.125, 0.125]
            wrap_x: true,
            wrap_y: false,
        };
        // 左端 (u = -0.125) を跨いで外へ出る線分 (0.80 -> 0.05、最短変位 +0.25)。
        let clipped = cam.project_uv_segment_clipped([0.80, 0.5], [0.05, 0.5], vp, vp, map);
        assert_eq!(clipped.len(), 1);
        let (p0, p1) = clipped[0];
        assert!(vp.contains(p0) && vp.contains(p1), "p0={p0:?} p1={p1:?}");
        assert!((p0.x - vp.min.x).abs() < 1e-2);
    }
}
