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

    /// マップ UV → スクリーン座標 (論理ポイント)。[`Self::screen_to_uv`] の逆変換 (検証用)。
    #[cfg(test)]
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
                let w = c.rem_euclid(1.0);
                *c = if w >= 1.0 { 0.0 } else { w };
            } else {
                *c = c.clamp(0.0, 1.0);
            }
        }
    }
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
}
