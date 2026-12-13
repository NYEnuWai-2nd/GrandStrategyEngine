//! ユニットのマップ表示 (マーカー・残り経路) と、選択パネル用のユニット情報。
//!
//! - マーカーは所在プロヴィンスの重心に 1 つ (同じプロヴィンスに複数いれば個数バッジ)。記号は「枠付き長方形に対角線 2 本」
//!   (歩兵の兵科記号) を陣営色で描き、下に兵力バー。選択中は四隅の括弧で囲む。
//! - 画面外 (ビューポートをマーカー半径ぶん広げた矩形の外) のマーカー・線分は作らない。
//!   [`Camera2D::project_uv_point`] は不可視の周期コピーを返さないので、1 万プロヴィンス規模でも
//!   コストは「ユニットのいるプロヴィンス数」に比例する。
//! - `wrap_x` / `wrap_y` の地図では、見えている周期コピーすべてに描く。
//! - 半径は「画面 1pt あたりのマップテクセル数」から決める (地図の解像度に依存せず、拡大で大きく)。

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Pos2, Rect, Stroke};
use gsg_core::{ProvinceId, RealmId, UnitId, World};

use super::battles::{format_strength, strength_color, strength_ratio, unit_battle_rows};
use super::hud::OverlayView;
use super::theme::{self, HALO, MARKER_DARK, MARKER_OUTLINE, MARKER_TRACK, SELECT_RING, UNIT_PATH, UNIT_PATH_SELECTED};
use super::widgets::{self, Value};
use super::{province_display, realm_color, realm_display, UiMode};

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
    /// 選択中ユニットがこのプロヴィンスに 1 つ以上いる。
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
///
/// `selected` は選択中のユニット (`UnitId` 昇順)。1 つでも選択中のユニットがいるマーカーは `selected` になる。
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

/// ユニット記号 (長方形) の大きさ `(幅, 高さ)`。モックの 28 × 20 を最大に、ズームで小さくなる (幅は偶数)。
pub fn symbol_size(radius: f32) -> (f32, f32) {
    let w = ((radius * 2.6).clamp(14.0, 28.0) / 2.0).round() * 2.0;
    (w, (w * 5.0 / 7.0).round())
}

/// 記号の矩形 (兵力バーは含まない)。
fn symbol_rect(m: &UnitMarker) -> Rect {
    let (w, h) = symbol_size(m.radius);
    Rect::from_center_size(widgets::snap_pos(m.pos), egui::vec2(w, h))
}

/// `pos` に最も近いマーカー (記号の矩形を 3pt 広げた範囲)。
pub fn hit_marker(markers: &[UnitMarker], pos: Pos2) -> Option<&UnitMarker> {
    markers
        .iter()
        .filter(|m| symbol_rect(m).expand(3.0).contains(pos))
        .min_by(|a, b| a.pos.distance(pos).total_cmp(&b.pos.distance(pos)))
}

/// 歩兵の兵科記号: 枠付き長方形 (白地 + 暗い枠) の中に陣営色、白い対角線 2 本。
pub fn paint_unit_symbol(painter: &egui::Painter, rect: Rect, fill: Color32) {
    painter.rect_filled(rect, theme::CORNER_RADIUS, MARKER_OUTLINE);
    painter.rect_stroke(rect, theme::CORNER_RADIUS, Stroke::new(1.5, theme::BORDER), egui::StrokeKind::Inside);
    let inner = rect.shrink(1.5);
    painter.rect_filled(inner, theme::CORNER_RADIUS, fill);
    let diag = Stroke::new(1.2, MARKER_OUTLINE);
    painter.line_segment([inner.left_top(), inner.right_bottom()], diag);
    painter.line_segment([inner.right_top(), inner.left_bottom()], diag);
}

/// マーカー群を描く。描いたマーカー数を返す。
pub fn draw_unit_markers(painter: &egui::Painter, world: &World, markers: &[UnitMarker]) -> usize {
    // 選択中のマーカーを最後 (最前面) に描く。
    let order = markers.iter().filter(|m| !m.selected).chain(markers.iter().filter(|m| m.selected));
    for m in order {
        let rect = symbol_rect(m);
        let fill = realm_color(world, m.owner);
        paint_unit_symbol(painter, rect, fill);
        // 兵力バー (記号の下、上限に対する割合)。
        let bar = Rect::from_min_size(Pos2::new(rect.left() + 1.0, rect.bottom() + 1.0), egui::vec2(rect.width() - 2.0, 3.0));
        painter.rect_filled(bar, theme::CORNER_RADIUS, MARKER_TRACK);
        let gauge = Rect::from_min_size(bar.min, egui::vec2((bar.width() * m.strength_ratio).round(), bar.height()));
        painter.rect_filled(gauge, theme::CORNER_RADIUS, strength_color(world, m.strength_ratio));
        if m.units.len() > 1 {
            let text = m.units.len().to_string();
            let side = 12.0;
            let badge = Rect::from_min_size(Pos2::new(rect.right() - side / 2.0, rect.top() - side / 2.0), egui::vec2(side, side));
            painter.rect_filled(badge, theme::CORNER_RADIUS, MARKER_DARK);
            painter.rect_stroke(badge, theme::CORNER_RADIUS, Stroke::new(1.0, MARKER_OUTLINE), egui::StrokeKind::Inside);
            widgets::paint_text_center(painter, badge, &text, &theme::mono_small(), MARKER_OUTLINE);
        }
        if m.selected {
            // 四隅の括弧 (黒の太線の上に黄色の線)。
            let r = rect.expand(4.0);
            let len = 7.0;
            let corners = [
                (r.left_top(), egui::vec2(1.0, 0.0), egui::vec2(0.0, 1.0)),
                (r.right_top(), egui::vec2(-1.0, 0.0), egui::vec2(0.0, 1.0)),
                (r.left_bottom() + egui::vec2(0.0, 4.0), egui::vec2(1.0, 0.0), egui::vec2(0.0, -1.0)),
                (r.right_bottom() + egui::vec2(0.0, 4.0), egui::vec2(-1.0, 0.0), egui::vec2(0.0, -1.0)),
            ];
            for stroke in [Stroke::new(3.5, theme::BORDER), Stroke::new(2.0, SELECT_RING)] {
                for (corner, dx, dy) in corners {
                    painter.line_segment([corner, corner + dx * len], stroke);
                    painter.line_segment([corner, corner + dy * len], stroke);
                }
            }
        }
    }
    markers.len()
}

/// 移動中ユニットの残り経路 (現在地 → path) を折れ線で描く。描いた線分数を返す。
///
/// 選択中ユニット (複数可) の経路は太く明るい色で最前面に、終点に小円を付ける。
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
        let (color, width) = if is_sel {
            (UNIT_PATH_SELECTED, 3.0)
        } else {
            (UNIT_PATH, 2.0)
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
                    painter.circle(p, r, color, Stroke::new(1.4, MARKER_OUTLINE));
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

/// 選択パネルのユニット見出し。開発者モードは `ユニット #ID`、プレイヤーモードは `<国名>のユニット`。
pub fn unit_title(world: &World, id: UnitId, mode: UiMode) -> String {
    match mode {
        UiMode::Developer => format!("ユニット #{id}"),
        UiMode::Player => world.unit(id).map_or_else(
            || "ユニット".to_string(),
            |u| format!("{}のユニット", realm_display(world, u.owner, mode)),
        ),
    }
}

/// 選択パネルに出すユニット情報の行 (ラベル, 値)。存在しなければ `None`。
///
/// プレイヤーモードでは `ProvinceId` / `UnitId` / `BattleId` / 国タグを含めない。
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
                // 攻撃側として戦闘中は進行が凍結される (ETA は勝ったあとの見込み)。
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

/// インスペクタの表に出すユニット情報の行 (ラベル, 値の種類)。兵力は数値 (右揃え)、所有国は色見本つき。
pub fn unit_value_rows(world: &World, id: UnitId, mode: UiMode) -> Option<Vec<(String, Value)>> {
    let owner = world.unit(id)?.owner;
    let rows = unit_info_rows(world, id, mode)?;
    let owner_label = format!("所有{}", world.scenario().labels.realm);
    Some(
        rows.into_iter()
            .map(|(k, v)| {
                let value = if k == "兵力" {
                    Value::number(v)
                } else if k == owner_label {
                    Value::swatch(v, realm_color(world, owner))
                } else {
                    Value::text(v)
                };
                (k, value)
            })
            .collect(),
    )
}

/// 一覧の行に出すユニットの状態: 戦闘中 / 移動中 / 待機中。
pub fn unit_status_label(world: &World, id: UnitId) -> &'static str {
    if world.attacking_battle(id).is_some() || world.defending_battle(id).is_some() {
        "戦闘中"
    } else if world.unit(id).is_some_and(|u| u.movement.is_some()) {
        "移動中"
    } else {
        "待機中"
    }
}

/// 一覧の行に出すユニットの名前 (ユニットに名前は無いので所在地で呼ぶ。開発者モードは `#ID` つき)。
pub fn unit_row_name(world: &World, id: UnitId, mode: UiMode) -> String {
    let place = world.unit(id).map_or_else(String::new, |u| province_display(world, u.location, mode));
    match mode {
        UiMode::Developer => format!("#{id} {place}"),
        UiMode::Player => place,
    }
}
