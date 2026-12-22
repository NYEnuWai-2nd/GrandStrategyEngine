//! M5a Step 2: 要所 (州タグ) の地図マーカー。
//!
//! 州タグ (`provinces.json` の任意 `tags`) のうち、ピクトグラムの表 [`TAG_ICONS`] にあるものだけを地図に描く
//! (首都 ★・大都市の街並み)。どの州が首都かはデータが決め、Rust には州 ID を書かない。表にないタグは
//! マーカーなし (将来は表に 1 行足してピクトグラムを `tools/gen_pictograms.py` で作る)。
//!
//! M5a Step 4: 本来の首都 (`rules.capital_tag` の州タグ) は ★、本来の首都を失った陣営の**臨時首都**
//! (`World::temporary_capital_of`。動的な状態でタグではない) は中抜きの ☆。本来の首都は占領されても ★ のまま
//! (赤枠)、☆ は臨時首都がある間だけ出る。どの県かはデータと状態が決め、Rust には州 ID を書かない。
//!
//! 見た目はユニットカウンターと同じ規則: 白地 + 黒枠 `1.5 px` + `2×2` のシャープ影、単色ピクトグラムを
//! `TEXT_PRIMARY` で、下端 `4 px` に実効支配している陣営の色の帯。占領されているとき (支配者が所有国と違う)
//! は枠とピクトグラムを `DANGER` にする。1 辺は `20 px` を基準に拡大率 (`0.85..=1.35`) で `4 px` 刻み
//! (最小 `20 px` = 16 px のピクトグラムが潰れない大きさ)。ユニットのいる県ではカウンターの真下に置いて
//! 重ならない (戦闘タグはカウンターの上)。

use std::collections::BTreeSet;

use eframe::egui::{self, Color32, CornerRadius, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2};
use gsg_core::{ProvinceId, ProvinceKind, RealmId, World};

use super::breakdown::BreakdownTarget;
use super::hud::OverlayView;
use super::icons::{self, Icon, PictogramAtlas};
use super::theme::{self, COUNTER_SHADOW};
use super::{loc, realm_color, units, widgets};

/// タグ名 → マーカーのピクトグラム (並びが描く順・優先順)。表にないタグはマーカーなし。
pub const TAG_ICONS: [(&str, Icon); 2] = [("capital", Icon::Star), ("metropolis", Icon::City)];

/// 臨時首都のマーカー (本来の首都の ★ に対する中抜きの星)。
pub const TEMPORARY_CAPITAL_ICON: Icon = Icon::StarHollow;

/// マーカー 1 つの基準の 1 辺 (論理 pt)。
const BASE_SIDE: f32 = 18.0;
/// マーカーの最小の 1 辺。
const MIN_SIDE: f32 = 20.0;
/// 遠景 (部隊を小さな記号で描く段) のマーカーの 1 辺。
const CHIP_SIDE: f32 = 4.0 * theme::U;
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

/// 「臨時首都」の呼び名 (文言の表 `landmark.temporary_capital`)。
pub fn temporary_capital_label() -> String {
    loc::t("landmark.temporary_capital", "臨時首都")
}

/// 「本来の首都」の呼び名 (文言の表 `landmark.original_capital`)。
pub fn original_capital_label() -> String {
    loc::t("landmark.original_capital", "本来の首都")
}

/// 「勝利点」の呼び名 (文言の表 `label.victory_points`)。
pub fn victory_points_label() -> String {
    loc::t("label.victory_points", "勝利点")
}

/// シナリオに勝利点のある県が 1 つでもあるか (県パネルの勝利点の行を出すかどうか)。
pub fn has_victory_points(world: &World) -> bool {
    world.provinces.iter().any(|p| p.id.0 != 0 && world.province_victory_points(p.id) > 0)
}

/// タグのマーカー: 表のタグか、シナリオが本来の首都のタグと決めたタグ (★)。
pub fn landmark_icon(world: &World, tag: &str) -> Option<Icon> {
    tag_icon(tag).or_else(|| (world.capital_tag() == Some(tag)).then_some(Icon::Star))
}

/// 県のタグから出るマーカー (表の順: ★ → 街並み)。臨時首都の ☆ は含まない ([`marker_icons`])。
pub fn province_landmarks(world: &World, province: ProvinceId) -> Vec<Icon> {
    let rank = |icon: &Icon| TAG_ICONS.iter().position(|(_, i)| i == icon).unwrap_or(usize::MAX);
    let mut icons: Vec<Icon> = world.province_tags(province).filter_map(|t| landmark_icon(world, t)).collect();
    icons.sort_by_key(rank);
    icons.dedup();
    icons
}

/// 地図に描く県のマーカー全部: タグのもの + 臨時首都なら ☆ (最後)。
pub fn marker_icons(world: &World, province: ProvinceId) -> Vec<Icon> {
    let mut icons = province_landmarks(world, province);
    if world.temporary_capital_of(province).is_some() {
        icons.push(TEMPORARY_CAPITAL_ICON);
    }
    icons
}

/// 県パネルの「要所」の行の 1 項目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LandmarkEntry {
    pub label: String,
    pub icon: Option<Icon>,
}

/// 県パネルの「要所」の行に出す項目: マーカーのあるタグ・修正値に結びついているタグ (`province_tags`)・臨時首都。
/// 本来の首都は、その陣営が臨時首都を持っている間 (= 首都を失っている間) だけ「本来の首都」と呼び分ける。
pub fn panel_landmarks(world: &World, province: ProvinceId) -> Vec<LandmarkEntry> {
    let mut out: Vec<LandmarkEntry> = world
        .province_tags(province)
        .filter(|t| landmark_icon(world, t).is_some() || world.modifiers().province_tags.contains_key(*t))
        .map(|tag| {
            let original = world.capital_tag() == Some(tag)
                && world.original_capital_of(province).is_some_and(|r| world.temporary_capital(r).is_some());
            LandmarkEntry {
                label: if original { original_capital_label() } else { tag_label(tag) },
                icon: landmark_icon(world, tag),
            }
        })
        .collect();
    if world.temporary_capital_of(province).is_some() {
        out.push(LandmarkEntry { label: temporary_capital_label(), icon: Some(TEMPORARY_CAPITAL_ICON) });
    }
    out
}

/// 県パネルに足される行数 (要所の行 + 勝利点の行 + 数値の行)。パネルの高さの見積もり用。
pub fn panel_extra_rows(world: &World, province: ProvinceId, mode: super::UiMode) -> usize {
    let land = world.province(province).is_some_and(|p| p.kind == ProvinceKind::Land);
    usize::from(land && !panel_landmarks(world, province).is_empty()) + usize::from(land && has_victory_points(world))
        + usize::from(land && !super::breakdown::province_stats(world, province, mode).is_empty())
}

/// 要所の行をタップしたときに開く内訳の対象: 県のタグに結びついた修正値の最初の効果の数値を、支配者 `holder` について。
pub fn landmark_target(world: &World, province: ProvinceId, holder: RealmId) -> Option<BreakdownTarget> {
    let mods = world.modifiers();
    // 臨時首都の県は、予約名 `@temporary_capital` に結びついた修正値も内訳の入口にする。
    let temporary: &[u16] = if world.temporary_capital_of(province).is_some() { &mods.temporary_capital } else { &[] };
    world
        .province_tags(province)
        .filter_map(|tag| mods.province_tags.get(tag))
        .flatten()
        .chain(temporary)
        .filter_map(|&m| mods.get(m))
        .flat_map(|m| m.effects.iter().map(|e| (m.scope, e.target)))
        // M7c-2: 県の修正値はその県の値、宣言された数値はそのスコープの実体の値を開く。
        .find_map(|(scope, target)| BreakdownTarget::for_province(world, holder, province, scope, target))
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
    if units::is_chip(radius) {
        // 遠景では部隊の小さな記号と同じ高さ。
        return CHIP_SIDE;
    }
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
    let radius = units::marker_radius(view);
    let clip = view.rect.expand(marker_side(radius) * 2.0);
    landmark_markers_with(world, radius, |uv| view.camera.project_uv_point(uv, view.rect, view.map_size), Some(clip), true)
}

/// 要所のマーカーを、県の表示アンカー (UV) を `project` で移した位置に作る。`clip` の外のものは落とす
/// (`None` なら落とさない。国名ラベルが画面の外も含めた地図全体のマーカーを知るのに使う)。
/// `separate` が偽なら、重なったマーカーを左右へずらさない (ずらす前の位置)。
pub fn landmark_markers_with(
    world: &World,
    radius: f32,
    project: impl Fn([f32; 2]) -> Vec<Pos2>,
    clip: Option<Rect>,
    separate: bool,
) -> Vec<LandmarkMarker> {
    // 表にあるタグも臨時首都もシナリオに無ければ、県を調べるまでもない。
    if world.temporary_capitals().is_empty() && !world.tag_names().iter().any(|t| landmark_icon(world, t).is_some()) {
        return Vec::new();
    }
    let side = marker_side(radius);
    let occupied_by_units: BTreeSet<ProvinceId> = world.units().iter().map(|u| u.location).collect();
    let anchors = super::anchors::display_anchors(world);
    let mut out = Vec::new();
    for p in world.provinces.iter().filter(|p| p.id.0 != 0) {
        let found = marker_icons(world, p.id);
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
        for pos in project(uv) {
            let center = Pos2::new(pos.x, pos.y + drop);
            if clip.is_some_and(|c| !c.contains(center)) {
                continue;
            }
            out.push(LandmarkMarker {
                province: p.id,
                center,
                side,
                icons: found.clone(),
                controller: p.controller.unwrap_or(RealmId(0)),
                occupied: super::is_occupied(world, p),
            });
        }
    }
    if separate {
        separate_overlapping(&mut out);
    }
    out
}

/// マーカー群の外接矩形。
pub fn group_rect(m: &LandmarkMarker) -> Rect {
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
    fn capital_labels_have_plain_defaults_and_the_hollow_star_is_not_a_tag_icon() {
        assert_eq!(temporary_capital_label(), "臨時首都");
        assert_eq!(original_capital_label(), "本来の首都");
        assert_eq!(victory_points_label(), "勝利点");
        // ☆ は州タグではなく状態から出る (表にはない)。★ の表の項目とも別の絵。
        assert!(TAG_ICONS.iter().all(|&(_, icon)| icon != TEMPORARY_CAPITAL_ICON));
        assert_ne!(TEMPORARY_CAPITAL_ICON, Icon::Star);
    }

    #[test]
    fn marker_side_is_on_the_four_px_grid_and_at_least_twenty() {
        for r in [5.6_f32, 8.0, 11.0] {
            let s = marker_side(r);
            assert!(s >= MIN_SIDE && (s / theme::U).fract() == 0.0, "r={r} side={s}");
        }
        // 遠景 (部隊を小さな記号で描く段) では部隊の記号に合わせて小さく描く。
        for r in [3.5_f32, 5.0, 5.5] {
            assert!(units::is_chip(r));
            assert_eq!(marker_side(r), CHIP_SIDE, "r={r}");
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
