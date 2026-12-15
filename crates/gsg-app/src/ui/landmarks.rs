//! M5a Step 2: 要所 (州タグ) の地図マーカー。
//!
//! 州タグ (`provinces.json` の任意 `tags`) のうち、ピクトグラムの表 [`TAG_ICONS`] にあるものだけを地図に描く
//! (首都 ★・大都市の街並み)。どの州が首都かはデータが決め、Rust には州 ID を書かない。表にないタグは
//! マーカーなし (将来は表に 1 行足してピクトグラムを `tools/gen_pictograms.py` で作る)。
//!
//! 見た目はユニットカウンターと同じ規則: 白地 + 黒枠 `1.5 px` + `2×2` のシャープ影、単色ピクトグラムを
//! `TEXT_PRIMARY` で、下端 `4 px` に実効支配している陣営の色の帯。占領されているとき (支配者が所有国と違う)
//! は枠とピクトグラムを `DANGER` にする。1 辺は `20 px` を基準に拡大率 (`0.85..=1.35`) で `4 px` 刻み
//! (最小 `20 px` = 16 px のピクトグラムが潰れない大きさ)。ユニットのいる県ではカウンターの真下に置いて
//! 重ならない (戦闘タグはカウンターの上)。

use std::collections::BTreeSet;

use eframe::egui::{self, Color32, CornerRadius, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2};
use gsg_core::{ProvinceId, RealmId, World};

use super::breakdown::BreakdownTarget;
use super::hud::OverlayView;
use super::icons::{self, Icon, PictogramAtlas};
use super::theme::{self, COUNTER_SHADOW};
use super::{loc, realm_color, units, widgets};

/// タグ名 → マーカーのピクトグラム (並びが描く順・優先順)。表にないタグはマーカーなし。
pub const TAG_ICONS: [(&str, Icon); 2] = [("capital", Icon::Star), ("metropolis", Icon::City)];

/// マーカー 1 つの基準の 1 辺 (論理 pt)。
const BASE_SIDE: f32 = 18.0;
/// マーカーの最小の 1 辺。
const MIN_SIDE: f32 = 20.0;
/// 同じ県のマーカーどうし・カウンターとの間隔。
const GAP: f32 = theme::U;
/// 下端の陣営色の帯の高さ。
const BAND_H: f32 = theme::U;

/// タグのピクトグラム (表にないタグは `None`)。
pub fn tag_icon(tag: &str) -> Option<Icon> {
    TAG_ICONS.iter().find(|(t, _)| *t == tag).map(|&(_, icon)| icon)
}

/// タグの表示名 (文言の表 `province_tag.<tag>`。無ければ既定の呼び名、それも無ければタグ名)。
pub fn tag_label(tag: &str) -> String {
    let default = match tag {
        "capital" => "首都",
        "metropolis" => "大都市",
        other => other,
    };
    loc::t(&format!("province_tag.{tag}"), default)
}

/// 県のタグのうちマーカーを持つもの (表の順)。
pub fn province_landmarks(world: &World, province: ProvinceId) -> Vec<(&'static str, Icon)> {
    let tags: Vec<&str> = world.province_tags(province).collect();
    TAG_ICONS.iter().filter(|(t, _)| tags.contains(t)).copied().collect()
}

/// 県パネルの「要所」の行に出すタグ: マーカーのあるタグと、修正値に結びついているタグ (`province_tags`)。
pub fn notable_tags(world: &World, province: ProvinceId) -> Vec<String> {
    world
        .province_tags(province)
        .filter(|t| tag_icon(t).is_some() || world.modifiers().province_tags.contains_key(*t))
        .map(str::to_string)
        .collect()
}

/// 要所の行をタップしたときに開く内訳の対象: 県のタグに結びついた修正値の最初の効果の数値を、支配者 `holder` について。
pub fn landmark_target(world: &World, province: ProvinceId, holder: RealmId) -> Option<BreakdownTarget> {
    let mods = world.modifiers();
    world
        .province_tags(province)
        .filter_map(|tag| mods.province_tags.get(tag))
        .flatten()
        .filter_map(|&m| mods.get(m))
        .flat_map(|m| m.effects.iter())
        .map(|e| BreakdownTarget::new(holder, e.target.kind, e.target.resource))
        .next()
}

/// 画面上の 1 つの県のマーカー群 (1 周期コピー)。
#[derive(Clone, Debug, PartialEq)]
pub struct LandmarkMarker {
    pub province: ProvinceId,
    /// マーカー群の中心。
    pub center: Pos2,
    /// 1 つあたりの 1 辺。
    pub side: f32,
    pub icons: Vec<Icon>,
    /// 実効支配している陣営 (無主なら帯を描かない)。
    pub controller: RealmId,
    /// 支配者が所有国と違う (占領されている)。
    pub occupied: bool,
}

/// マーカー 1 つの 1 辺 (カウンターと同じ拡大率で `4 px` 刻み、最小 `20 px`)。
pub fn marker_side(radius: f32) -> f32 {
    let s = units::counter_scale(radius);
    (((BASE_SIDE * s) / theme::U).round() * theme::U).max(MIN_SIDE)
}

/// 群を構成する各マーカーの矩形 (左から右へ)。
pub fn marker_rects(m: &LandmarkMarker) -> Vec<Rect> {
    let n = m.icons.len() as f32;
    let total = n * m.side + (n - 1.0).max(0.0) * GAP;
    let left = m.center.x - total * 0.5;
    (0..m.icons.len())
        .map(|i| {
            let x = left + i as f32 * (m.side + GAP);
            widgets::snap_rect(Rect::from_min_size(Pos2::new(x, m.center.y - m.side * 0.5), Vec2::splat(m.side)))
        })
        .collect()
}

/// 画面内に見える要所のマーカーを作る (表にあるタグを持つ県だけ)。
pub fn build_landmark_markers(view: &OverlayView<'_>, world: &World) -> Vec<LandmarkMarker> {
    // 表にあるタグがシナリオに 1 つも無ければ、県を調べるまでもない。
    if !world.tag_names().iter().any(|t| tag_icon(t).is_some()) {
        return Vec::new();
    }
    let radius = units::marker_radius(view);
    let side = marker_side(radius);
    let clip = view.rect.expand(side * 2.0);
    let occupied_by_units: BTreeSet<ProvinceId> = world.units().iter().map(|u| u.location).collect();
    let anchors = super::anchors::display_anchors(world);
    let mut out = Vec::new();
    for p in world.provinces.iter().filter(|p| p.id.0 != 0) {
        let found = province_landmarks(world, p.id);
        if found.is_empty() {
            continue;
        }
        let Some(uv) = anchors.get(p.id) else {
            continue;
        };
        // ユニットのいる県ではカウンターの真下へずらす (いなければ県の中心)。
        let drop = if occupied_by_units.contains(&p.id) {
            let multi = world.units_at(p.id).nth(1).is_some();
            let (_, h) = units::symbol_size(radius, multi);
            h * 0.5 + GAP + side * 0.5
        } else {
            0.0
        };
        for pos in view.camera.project_uv_point(uv, view.rect, view.map_size) {
            let center = Pos2::new(pos.x, pos.y + drop);
            if !clip.contains(center) {
                continue;
            }
            out.push(LandmarkMarker {
                province: p.id,
                center,
                side,
                icons: found.iter().map(|&(_, icon)| icon).collect(),
                controller: p.controller.unwrap_or(RealmId(0)),
                occupied: super::is_occupied(world, p),
            });
        }
    }
    separate_overlapping(&mut out);
    out
}

/// マーカー群の外接矩形。
fn group_rect(m: &LandmarkMarker) -> Rect {
    marker_rects(m).into_iter().reduce(|a, b| a.union(b)).unwrap_or(Rect::NOTHING)
}

/// 隣り合う小さな県 (東京と神奈川など) のマーカーが重なったら、後の方 (県 ID 順) を左右へずらす。
/// 決定論的 (並び順だけで決まる)。数回で収まらなければそのまま描く。
fn separate_overlapping(markers: &mut [LandmarkMarker]) {
    for i in 1..markers.len() {
        for _ in 0..4 {
            let r = group_rect(&markers[i]);
            let Some(other) = markers[..i].iter().map(group_rect).find(|o| o.expand(GAP * 0.5).intersects(r)) else {
                break;
            };
            let dx = if r.center().x >= other.center().x {
                other.right() + GAP - r.left()
            } else {
                other.left() - GAP - r.right()
            };
            markers[i].center.x += dx;
        }
    }
}

/// 要所のマーカーを描く。描いたマーカー (ピクトグラム) の数を返す。
pub fn draw_landmark_markers(painter: &Painter, atlas: &PictogramAtlas, world: &World, markers: &[LandmarkMarker]) -> usize {
    let mut drawn = 0;
    for m in markers {
        let (border, glyph): (Stroke, Color32) = if m.occupied {
            (theme::DANGER_PANEL_STROKE, theme::DANGER)
        } else {
            (theme::BTN_STROKE, theme::TEXT_PRIMARY)
        };
        for (rect, &icon) in marker_rects(m).into_iter().zip(&m.icons) {
            painter.rect_filled(rect.translate(egui::vec2(2.0, 2.0)), CornerRadius::ZERO, COUNTER_SHADOW);
            painter.rect_filled(rect, CornerRadius::ZERO, theme::SURFACE_BG);
            painter.rect_stroke(rect, CornerRadius::ZERO, border, StrokeKind::Inside);
            let inner = rect.shrink(border.width);
            if m.controller.0 != 0 {
                let band = Rect::from_min_max(Pos2::new(inner.left(), inner.bottom() - BAND_H), inner.max);
                painter.rect_filled(band, CornerRadius::ZERO, realm_color(world, m.controller));
            }
            // ピクトグラムは帯を除いた正方形の中 (1 辺 = 枠・帯・余白を引いた高さ)。
            let glyph_side = (m.side - 2.0 * border.width - BAND_H - theme::U).max(8.0).floor();
            let gc = Pos2::new(rect.center().x, inner.top() + (inner.height() - BAND_H) * 0.5);
            icons::paint_icon(painter, atlas, icon, Rect::from_center_size(widgets::snap_pos(gc), Vec2::splat(glyph_side)), glyph);
            drawn += 1;
        }
    }
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_markers_are_pushed_apart_sideways() {
        let mk = |id: u16, x: f32| LandmarkMarker {
            province: ProvinceId(id),
            center: Pos2::new(x, 100.0),
            side: 20.0,
            icons: vec![Icon::Star],
            controller: RealmId(0),
            occupied: false,
        };
        let mut ms = vec![mk(13, 100.0), mk(14, 96.0), mk(15, 300.0)];
        separate_overlapping(&mut ms);
        assert!(!group_rect(&ms[0]).intersects(group_rect(&ms[1])));
        assert!(ms[1].center.x < ms[0].center.x, "左にあった方は左へ");
        assert_eq!(ms[2].center.x, 300.0, "離れているものは動かない");
    }

    #[test]
    fn only_listed_tags_have_a_marker_icon() {
        assert_eq!(tag_icon("capital"), Some(Icon::Star));
        assert_eq!(tag_icon("metropolis"), Some(Icon::City));
        assert_eq!(tag_icon("port"), None);
        assert_eq!(tag_icon(""), None);
        // 表のタグ名は重ならない (どちらのピクトグラムか曖昧にならない)。
        for (i, (a, _)) in TAG_ICONS.iter().enumerate() {
            assert!(TAG_ICONS[i + 1..].iter().all(|(b, _)| a != b), "{a}");
        }
    }

    #[test]
    fn tag_label_falls_back_to_a_plain_name_then_the_tag() {
        assert_eq!(tag_label("capital"), "首都");
        assert_eq!(tag_label("metropolis"), "大都市");
        assert_eq!(tag_label("port"), "port");
    }

    #[test]
    fn marker_side_is_on_the_four_px_grid_and_at_least_twenty() {
        for r in [3.5_f32, 5.0, 8.0, 11.0] {
            let s = marker_side(r);
            assert!(s >= MIN_SIDE && (s / theme::U).fract() == 0.0, "r={r} side={s}");
        }
        assert_eq!(marker_side(8.0), 20.0, "既定の拡大率で 20 px");
    }

    #[test]
    fn a_group_is_centred_and_its_markers_never_overlap() {
        let m = LandmarkMarker {
            province: ProvinceId(1),
            center: Pos2::new(100.0, 100.0),
            side: 20.0,
            icons: vec![Icon::Star, Icon::City],
            controller: RealmId(1),
            occupied: false,
        };
        let rects = marker_rects(&m);
        assert_eq!(rects.len(), 2);
        assert!(!rects[0].intersects(rects[1]));
        assert!((rects[0].union(rects[1]).center().x - 100.0).abs() <= 1.0);
    }
}
