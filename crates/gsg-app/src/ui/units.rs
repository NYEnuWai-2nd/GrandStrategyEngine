//! ユニットのマップ表示 (Rev3 NATO 歩兵カウンター・残り経路) と詳細情報ヘルパ。
//!
//! - マップ上のユニットカード (単独 `36×24 px` / 複数 `48×24 px` 基準、ズーム倍率 `0.85..=1.35`): シャープ影 `2×2` +
//!   純白カード (`#FFFFFF`) + 黒枠 (`1.5 px`, 選択中は `2.4 px`) + 左端に実測の兵力バー 1 本 (`4 px`) +
//!   中央に陣営色 NATO 歩兵記号 (`X`)。師団数は 2 師団以上のときだけ右に出す (単独に `1` は描かない)。
//! - タップ当たり判定は中心基準で最小 `36×36 px`。
//! - 移動経路は `#111111` 外枠 + `#FFFFFF` 芯の高コントラスト二重線 (選択中は実線、非選択は破線)。
//! - 画面外カリング・`wrap_x`/`wrap_y` 周期コピーは維持。

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Shape, Stroke, StrokeKind};
use gsg_core::{ProvinceId, RealmId, UnitId, World};

use super::battles::{format_strength, strength_color, strength_ratio, unit_battle_rows};
use super::hud::OverlayView;
use super::theme::{self, COUNTER_SHADOW};
use super::widgets;
use super::{province_display, realm_color, realm_display, UiMode};

/// 画面上の 1 つのユニットマーカー (1 プロヴィンスの 1 周期コピー)。
#[derive(Clone, Debug, PartialEq)]
pub struct UnitMarker {
    pub province: ProvinceId,
    pub pos: Pos2,
    pub radius: f32,
    /// そのプロヴィンスにいるユニット (`UnitId` 昇順)。
    pub units: Vec<UnitId>,
    /// 表示色の所有国 (選択中ユニットがいればその所有国、なければ先頭ユニットの所有国)。
    pub owner: RealmId,
    /// 選択中ユニットがこのプロヴィンスに 1 つ以上いる。
    pub selected: bool,
    /// このプロヴィンスのユニットの平均兵力 (上限に対する割合 `0.0..=1.0`)。
    pub strength_ratio: f32,
}

/// ズームに応じたマーカー基準半径 (論理ポイント)。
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
pub fn build_unit_markers(view: &OverlayView<'_>, world: &World, selected: &[UnitId]) -> Vec<UnitMarker> {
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
        let first_selected = units.iter().copied().find(|id| selected.binary_search(id).is_ok());
        let is_selected = first_selected.is_some();
        let owner_unit = first_selected.or_else(|| units.first().copied());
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

/// マーカー基準半径から求めるカウンターの拡大率 (`0.85..=1.35`)。
fn counter_scale(radius: f32) -> f32 {
    (radius / 8.0).clamp(theme::COUNTER_SCALE_MIN, theme::COUNTER_SCALE_MAX)
}

/// カウンターの拡大縮小後サイズ `(幅, 高さ)`。単独 `36×24`、複数 (2 師団以上) は右に数字枠を足して `48×24`。
pub fn symbol_size(radius: f32, multi: bool) -> (f32, f32) {
    let s = counter_scale(radius);
    let w = if multi { theme::COUNTER_W_MULTI } else { theme::COUNTER_W };
    ((w * s).round(), (theme::COUNTER_H * s).round())
}

/// カウンター全体の矩形。
pub fn counter_rect(m: &UnitMarker) -> Rect {
    let (w, h) = symbol_size(m.radius, m.units.len() > 1);
    widgets::snap_rect(Rect::from_center_size(m.pos, egui::vec2(w, h)))
}

/// `pos` に最も近いマーカー。当たり判定は中心基準で最小 `36×36 px` を保証する。
pub fn hit_marker(markers: &[UnitMarker], pos: Pos2) -> Option<&UnitMarker> {
    markers
        .iter()
        .filter(|m| {
            let r = counter_rect(m);
            let hit = Rect::from_center_size(
                r.center(),
                egui::vec2(r.width().max(theme::HIT_MIN), r.height().max(theme::HIT_MIN)),
            );
            hit.contains(pos)
        })
        .min_by(|a, b| a.pos.distance(pos).total_cmp(&b.pos.distance(pos)))
}

/// 歩兵の兵科記号 (`rect` の中に陣営色と白い対角線 2 本、`1 px #111111` 枠)。
pub fn paint_unit_symbol(painter: &egui::Painter, rect: Rect, fill: Color32) {
    painter.rect_filled(rect, CornerRadius::ZERO, fill);
    painter.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, theme::BORDER), StrokeKind::Inside);
    let inner = rect.shrink(1.0);
    let diag = Stroke::new(1.2, theme::MARKER_OUTLINE);
    painter.line_segment([inner.left_top(), inner.right_bottom()], diag);
    painter.line_segment([inner.right_top(), inner.left_bottom()], diag);
}

/// Rev3 NATO ユニットカウンターを描く。描いたマーカー数を返す。
pub fn draw_unit_markers(painter: &egui::Painter, world: &World, markers: &[UnitMarker]) -> usize {
    let order = markers.iter().filter(|m| !m.selected).chain(markers.iter().filter(|m| m.selected));
    for m in order {
        let s = counter_scale(m.radius);
        let card = counter_rect(m);
        let multi = m.units.len() > 1;

        // 1. シャープ影 (2×2 px オフセット、ぼかし無し)
        let shadow = card.translate(egui::vec2(2.0, 2.0));
        painter.rect_filled(shadow, CornerRadius::ZERO, COUNTER_SHADOW);

        // 2. 純白ベースカード + 黒枠 (選択時は 2.4 px で強調)
        let border_w = if m.selected { 2.4 } else { 1.5 };
        painter.rect_filled(card, CornerRadius::ZERO, theme::SURFACE_BG);
        painter.rect_stroke(card, CornerRadius::ZERO, Stroke::new(border_w, theme::BORDER), StrokeKind::Inside);

        let pad = (3.0 * s).round().max(2.0);
        let inner_y = card.top() + pad;
        let inner_h = (card.height() - 2.0 * pad).max(6.0);
        let bar_w = 4.0;

        // 3. 左端: 実測の兵力バー 1 本 (4 px 幅、GAUGE_* で色分け)
        let track = Rect::from_min_size(Pos2::new(card.left() + pad, inner_y), egui::vec2(bar_w, inner_h));
        widgets::paint_strength_bar(painter, track, m.strength_ratio, strength_color(world, m.strength_ratio));

        // 4. 中央の陣営色 NATO 歩兵記号ボックス (複数のときは右に師団数の枠を残す)
        let count_w = if multi { (16.0 * s).round() } else { 0.0 };
        let nato_left = track.right() + pad;
        let nato_right = card.right() - pad - count_w;
        let nato = Rect::from_min_max(Pos2::new(nato_left, inner_y), Pos2::new(nato_right.max(nato_left + 6.0), inner_y + inner_h));
        paint_unit_symbol(painter, nato, realm_color(world, m.owner));

        // 5. 師団数は 2 師団以上のときだけ描く (単独 `1` はノイズ)
        if multi {
            let count_rect = Rect::from_min_max(Pos2::new(nato.right(), inner_y), Pos2::new(card.right() - 1.0, inner_y + inner_h));
            widgets::paint_text_center(painter, count_rect, &m.units.len().to_string(), &theme::mono_small(), theme::TEXT_PRIMARY);
        }
    }
    markers.len()
}

/// 白黒二重線 (`BORDER` 外枠 + `SURFACE_BG` 芯) の 1 線分。`dash` が `Some((線, 空白))` なら破線。
fn double_line(painter: &egui::Painter, p0: Pos2, p1: Pos2, outer: f32, inner: f32, dash: Option<(f32, f32)>) {
    let outer_s = Stroke::new(outer, theme::BORDER);
    let inner_s = Stroke::new(inner, theme::SURFACE_BG);
    match dash {
        Some((on, off)) => {
            let pts = [p0, p1];
            painter.extend(Shape::dashed_line(&pts, outer_s, on, off));
            painter.extend(Shape::dashed_line(&pts, inner_s, on, off));
        }
        None => {
            painter.line_segment([p0, p1], outer_s);
            painter.line_segment([p0, p1], inner_s);
        }
    }
}

/// 移動中ユニットの残り経路 (現在地 → path) を白黒二重線で描く (選択中は実線 + `8×8` 終点、非選択は破線 + `6×6`)。
/// 描いた線分数を返す。
pub fn draw_unit_paths(
    painter: &egui::Painter,
    view: &OverlayView<'_>,
    world: &World,
    selected: &[UnitId],
) -> usize {
    let clip = view.rect.expand(16.0);
    let mut drawn = 0;
    let moving = world.units().iter().filter(|u| u.movement.is_some());
    let (sel, others): (Vec<_>, Vec<_>) = moving.partition(|u| selected.binary_search(&u.id).is_ok());
    for (u, is_sel) in others.into_iter().map(|u| (u, false)).chain(sel.into_iter().map(|u| (u, true))) {
        let Some(mv) = u.movement.as_ref() else {
            continue;
        };
        let uvs: Vec<[f32; 2]> = std::iter::once(u.location)
            .chain(mv.path.iter().copied())
            .filter_map(|p| centroid(world, p))
            .collect();
        let (outer, inner, dash, goal_side) = if is_sel {
            (6.0, 3.0, None, 8.0)
        } else {
            (4.0, 2.0, Some((6.0, 4.0)), 6.0)
        };
        let segs: Vec<(Pos2, Pos2)> = uvs
            .windows(2)
            .flat_map(|w| view.camera.project_uv_segment_clipped(w[0], w[1], view.rect, clip, view.map_size))
            .collect();
        for &(p0, p1) in &segs {
            double_line(painter, p0, p1, outer, inner, dash);
        }
        if let Some(&goal) = uvs.last().filter(|_| uvs.len() > 1) {
            for p in view.camera.project_uv_point(goal, view.rect, view.map_size) {
                if clip.contains(p) {
                    let r = widgets::snap_rect(Rect::from_center_size(p, egui::vec2(goal_side, goal_side)));
                    painter.rect_filled(r, CornerRadius::ZERO, theme::SURFACE_BG);
                    painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(2.0, theme::BORDER), StrokeKind::Inside);
                }
            }
        }
        drawn += segs.len();
    }
    drawn
}

/// `tick` 時点の日時文字列 (`World::format_datetime` と同じ書式)。
#[allow(dead_code)]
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

/// ユニット詳細情報 (ラベル, 値)。テストで参照する。
#[allow(dead_code)]
pub fn unit_info_rows(world: &World, id: UnitId, mode: UiMode) -> Option<Vec<(String, String)>> {
    let u = world.unit(id)?;
    let labels = &world.scenario().labels;
    let place = |p: ProvinceId| province_display(world, p, mode);
    let mut rows = vec![
        (format!("所有{}", labels.realm), realm_display(world, u.owner, mode)),
        ("現在地".to_string(), place(u.location)),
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
    rows.extend(unit_battle_rows(world, id, mode));
    match &u.movement {
        Some(mv) => {
            let dest = mv.path.last().copied().unwrap_or(u.location);
            rows.push((
                "行き先".into(),
                format!("{} (残り {} {})", place(dest), mv.path.len(), labels.province),
            ));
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
                rows.push(("次".into(), format!("{} (進捗 {progress})", place(next))));
            }
            let eta = match world.unit_eta_ticks(id) {
                Some(_) if world.attacking_battle(id).is_some() => "戦闘中のため停止 (勝てば進軍)".into(),
                Some(n) => {
                    let at = world.clock().tick.saturating_add(n);
                    match mode {
                        UiMode::Developer => format!("tick {at} (あと {n} tick, {})", format_tick_datetime(world, at)),
                        UiMode::Player => format!("あと {n} tick ({})", format_tick_datetime(world, at)),
                    }
                }
                None => "不明".into(),
            };
            rows.push(("到着見込み".into(), eta));
        }
        None => rows.push(("行き先".into(), "待機中".into())),
    }
    let here = world.units_at(u.location).count();
    if here > 1 {
        rows.push(("同じ場所".into(), format!("{here} 体 (マーカーを選び直すと切替)")));
    }
    Some(rows)
}
