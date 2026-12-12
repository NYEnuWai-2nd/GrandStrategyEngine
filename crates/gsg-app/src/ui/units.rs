//! ユニットのマップ表示 (マーカー・残り経路) と、選択パネル用のユニット情報。
//!
//! - マーカーは所在プロヴィンスの重心に 1 つ (同じプロヴィンスに複数いれば個数バッジ)。
//! - 画面外 (ビューポートをマーカー半径ぶん広げた矩形の外) のマーカー・線分は作らない。
//!   [`Camera2D::project_uv_point`] は不可視の周期コピーを返さないので、1 万プロヴィンス規模でも
//!   コストは「ユニットのいるプロヴィンス数」に比例する。
//! - `wrap_x` / `wrap_y` の地図では、見えている周期コピーすべてに描く。
//! - 半径は「画面 1pt あたりのマップテクセル数」から決める (地図の解像度に依存せず、拡大で大きく)。

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, FontId, Pos2, Stroke};
use gsg_core::{ProvinceId, RealmId, UnitId, World};

use super::battles::{format_strength, strength_color, strength_ratio, unit_battle_rows};
use super::hud::OverlayView;
use super::{realm_color, realm_label};

/// 残り経路の色 (M2 の経路表示 = 金色 と区別する青)。
pub const UNIT_PATH_COLOR: Color32 = Color32::from_rgb(40, 120, 245);
/// 選択中ユニットの残り経路の色。
pub const SELECTED_UNIT_PATH_COLOR: Color32 = Color32::from_rgb(0, 200, 255);
const HALO: Color32 = Color32::from_rgba_premultiplied(10, 20, 40, 170);
const SELECT_RING: Color32 = Color32::from_rgb(255, 205, 30);
const BAR_BG: Color32 = Color32::from_rgb(30, 34, 44);

/// 画面上の 1 つのマーカー (1 プロヴィンスの 1 周期コピー)。
#[derive(Clone, Debug, PartialEq)]
pub struct UnitMarker {
    pub province: ProvinceId,
    pub pos: Pos2,
    pub radius: f32,
    /// そのプロヴィンスにいるユニット (`UnitId` 昇順)。
    pub units: Vec<UnitId>,
    /// 表示色の所有国 (選択中ユニットがいればその所有国、なければ先頭ユニットの所有国)。
    pub owner: RealmId,
    /// 選択中ユニットがこのプロヴィンスにいる。
    pub selected: bool,
    /// このプロヴィンスのユニットの平均兵力 (上限に対する割合 0.0..=1.0、兵力バー用)。
    pub strength_ratio: f32,
}

/// ズームに応じたマーカー半径 (論理ポイント)。
pub fn marker_radius(view: &OverlayView<'_>) -> f32 {
    let uvpp = view.camera.uv_per_point(view.rect.size(), view.map_size)[0];
    let texels_per_point = uvpp * view.map_size.0.max(1) as f32;
    let points_per_texel = if texels_per_point > 0.0 { 1.0 / texels_per_point } else { 1.0 };
    (3.0 + 4.0 * points_per_texel.sqrt()).clamp(3.5, 11.0)
}

fn centroid(world: &World, id: ProvinceId) -> Option<[f32; 2]> {
    world.adjacency().centroids.get(usize::from(id.0)).copied()
}

/// 画面内に見えるユニットマーカーを作る (描画とクリック判定で共用)。
pub fn build_unit_markers(view: &OverlayView<'_>, world: &World, selected: Option<UnitId>) -> Vec<UnitMarker> {
    let mut by_province: BTreeMap<ProvinceId, Vec<UnitId>> = BTreeMap::new();
    for u in world.units() {
        by_province.entry(u.location).or_default().push(u.id);
    }
    let radius = marker_radius(view);
    let clip = view.rect.expand(radius + 2.0);
    let mut out = Vec::new();
    for (province, units) in by_province {
        let Some(uv) = centroid(world, province) else {
            continue;
        };
        let positions = view.camera.project_uv_point(uv, view.rect, view.map_size);
        if positions.iter().all(|p| !clip.contains(*p)) {
            continue;
        }
        let is_selected = selected.is_some_and(|s| units.contains(&s));
        let owner_unit = if is_selected { selected } else { units.first().copied() };
        let owner = owner_unit
            .and_then(|id| world.unit(id))
            .map_or(RealmId(0), |u| u.owner);
        let total: gsg_core::Fixed = units.iter().filter_map(|&id| world.unit(id)).map(|u| u.strength).sum();
        let max = world.scenario().rules.unit_max_strength().raw().saturating_mul(units.len() as i64);
        let strength_ratio = if max > 0 { (total.raw() as f32 / max as f32).clamp(0.0, 1.0) } else { 0.0 };
        for pos in positions.into_iter().filter(|p| clip.contains(*p)) {
            out.push(UnitMarker {
                province,
                pos,
                radius,
                units: units.clone(),
                owner,
                selected: is_selected,
                strength_ratio,
            });
        }
    }
    out
}

/// `pos` に最も近いマーカー (半径 + 3pt 以内)。
pub fn hit_marker(markers: &[UnitMarker], pos: Pos2) -> Option<&UnitMarker> {
    markers
        .iter()
        .filter(|m| m.pos.distance(pos) <= m.radius + 3.0)
        .min_by(|a, b| a.pos.distance(pos).total_cmp(&b.pos.distance(pos)))
}

/// マーカー群を描く。描いたマーカー数を返す。
pub fn draw_unit_markers(painter: &egui::Painter, world: &World, markers: &[UnitMarker]) -> usize {
    // 選択中のマーカーを最後 (最前面) に描く。
    let order = markers.iter().filter(|m| !m.selected).chain(markers.iter().filter(|m| m.selected));
    for m in order {
        let fill = realm_color(world, m.owner);
        if m.selected {
            painter.circle_stroke(m.pos, m.radius + 3.2, Stroke::new(3.0, HALO));
            painter.circle_stroke(m.pos, m.radius + 3.2, Stroke::new(2.0, SELECT_RING));
        }
        painter.circle_stroke(m.pos, m.radius + 1.2, Stroke::new(1.4, HALO));
        painter.circle(m.pos, m.radius, fill, Stroke::new(1.6, Color32::WHITE));
        if m.units.len() > 1 {
            let text = m.units.len().to_string();
            let size = (m.radius * 1.05).clamp(8.0, 12.0);
            let badge = m.pos + egui::vec2(m.radius * 0.85, -m.radius * 0.85);
            let br = size * 0.62 + if text.len() > 1 { 2.0 } else { 0.0 };
            painter.circle(badge, br, Color32::from_rgb(30, 34, 44), Stroke::new(1.0, Color32::WHITE));
            painter.text(badge, egui::Align2::CENTER_CENTER, text, FontId::proportional(size), Color32::WHITE);
        }
        // 兵力バー (マーカーの下、上限に対する割合)。
        let bar_w = (m.radius * 2.0).max(10.0);
        let bar = egui::Rect::from_center_size(
            m.pos + egui::vec2(0.0, m.radius + 6.5),
            egui::vec2(bar_w, 4.0),
        );
        painter.rect_filled(bar.expand(1.0), 1.5, BAR_BG);
        let fill = egui::Rect::from_min_size(bar.min, egui::vec2(bar_w * m.strength_ratio, bar.height()));
        painter.rect_filled(fill, 1.0, strength_color(world, m.strength_ratio));
    }
    markers.len()
}

/// 移動中ユニットの残り経路 (現在地 → path) を折れ線で描く。描いた線分数を返す。
///
/// 選択中ユニットの経路は太く明るい色で最前面に、終点に小円を付ける。
pub fn draw_unit_paths(
    painter: &egui::Painter,
    view: &OverlayView<'_>,
    world: &World,
    selected: Option<UnitId>,
) -> usize {
    let clip = view.rect.expand(16.0);
    let mut drawn = 0;
    let moving = world.units().iter().filter(|u| u.movement.is_some());
    let (sel, others): (Vec<_>, Vec<_>) = moving.partition(|u| Some(u.id) == selected);
    for (u, is_sel) in others.into_iter().map(|u| (u, false)).chain(sel.into_iter().map(|u| (u, true))) {
        let Some(mv) = u.movement.as_ref() else {
            continue;
        };
        let uvs: Vec<[f32; 2]> = std::iter::once(u.location)
            .chain(mv.path.iter().copied())
            .filter_map(|p| centroid(world, p))
            .collect();
        let (color, width) = if is_sel {
            (SELECTED_UNIT_PATH_COLOR, 3.0)
        } else {
            (UNIT_PATH_COLOR, 2.0)
        };
        let segs: Vec<(Pos2, Pos2)> = uvs
            .windows(2)
            .flat_map(|w| view.camera.project_uv_segment_clipped(w[0], w[1], view.rect, clip, view.map_size))
            .collect();
        for &(p0, p1) in &segs {
            painter.line_segment([p0, p1], Stroke::new(width + 2.6, HALO));
        }
        for &(p0, p1) in &segs {
            painter.line_segment([p0, p1], Stroke::new(width, color));
        }
        if let Some(&goal) = uvs.last().filter(|_| uvs.len() > 1) {
            for p in view.camera.project_uv_point(goal, view.rect, view.map_size) {
                if clip.contains(p) {
                    let r = if is_sel { 4.5 } else { 3.0 };
                    painter.circle(p, r, color, Stroke::new(1.4, Color32::WHITE));
                }
            }
        }
        drawn += segs.len();
    }
    drawn
}

/// `tick` 時点の日時文字列 (`World::format_datetime` と同じ書式)。
pub fn format_tick_datetime(world: &World, tick: u64) -> String {
    let mut clock = *world.clock();
    clock.tick = tick;
    let d = clock.current_date();
    let month = world.scenario().month_text(d.month);
    match clock.tick_unit {
        gsg_core::TickUnit::Hour => format!("{:04}-{}-{:02} {:02}:00", d.year, month, d.day, d.hour),
        gsg_core::TickUnit::Day => format!("{:04}-{}-{:02}", d.year, month, d.day),
    }
}

fn province_text(world: &World, id: ProvinceId) -> String {
    world
        .province(id)
        .map_or_else(|| format!("プロヴィンス {id}"), |p| format!("{} ({})", p.name, id))
}

/// 選択パネルに出すユニット情報の行 (ラベル, 値)。存在しなければ `None`。
pub fn unit_info_rows(world: &World, id: UnitId) -> Option<Vec<(String, String)>> {
    let u = world.unit(id)?;
    let mut rows = vec![
        ("所有国".to_string(), realm_label(world, u.owner)),
        ("現在地".to_string(), province_text(world, u.location)),
        (
            "兵力".to_string(),
            format!(
                "{} / {} ({}%)",
                format_strength(u.strength),
                format_strength(world.scenario().rules.unit_max_strength()),
                (strength_ratio(world, u.strength) * 100.0).round()
            ),
        ),
    ];
    rows.extend(unit_battle_rows(world, id));
    match &u.movement {
        Some(mv) => {
            let dest = mv.path.last().copied().unwrap_or(u.location);
            rows.push(("行き先".into(), format!("{} (残り {} プロヴィンス)", province_text(world, dest), mv.path.len())));
            if let Some(&next) = mv.path.first() {
                let cost = world
                    .adjacency()
                    .neighbors(u.location)
                    .iter()
                    .find(|e| e.to == next)
                    .map(|e| e.cost);
                let progress = match cost {
                    Some(c) => format!("{} / {}", mv.progress, c),
                    None => mv.progress.to_string(),
                };
                rows.push(("次".into(), format!("{} (進捗 {progress})", province_text(world, next))));
            }
            let eta = match world.unit_eta_ticks(id) {
                // 攻撃側として戦闘中は進行が凍結される (ETA は勝ったあとの見込み)。
                Some(_) if world.attacking_battle(id).is_some() => "戦闘中のため停止 (勝てば進軍)".into(),
                Some(n) => {
                    let at = world.clock().tick.saturating_add(n);
                    format!("tick {at} (あと {n} tick, {})", format_tick_datetime(world, at))
                }
                None => "不明".into(),
            };
            rows.push(("到着見込み".into(), eta));
        }
        None => rows.push(("行き先".into(), "待機中".into())),
    }
    let here = world.units_at(u.location).count();
    if here > 1 {
        rows.push(("同じ場所".into(), format!("{here} 体 (マーカーのクリックで切替)")));
    }
    Some(rows)
}
