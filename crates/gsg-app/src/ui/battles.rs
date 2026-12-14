//! 戦闘 (M3c) のマップ表示 (Rev3 戦闘タグ `52×24`・赤攻撃矢印) と戦闘情報ヘルパ。
//!
//! 戦闘タグはユニットカウンターの真上 `4 px` 離れた位置 (水平中央揃え) に置き、重なりを根絶する。

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Shape, Stroke, StrokeKind};
use gsg_core::{Battle, BattleId, Fixed, ProvinceId, RealmId, TickUnit, UnitId, World};

use super::hud::OverlayView;
use super::icons::{self, Icon as Picto, PictogramAtlas};
use super::theme::{
    self, BATTLE as BATTLE_RED, BATTLE_EDGE, BATTLE_FILL, COUNTER_SHADOW, GAUGE_HIGH, GAUGE_LOW, GAUGE_MID,
};
use super::units::{marker_radius, symbol_size};
use super::{province_display, widgets, UiMode};

/// 画面上の 1 つの戦場マーカー (1 戦闘の 1 周期コピー)。
#[derive(Clone, Debug, PartialEq)]
pub struct BattleMarker {
    pub battle: BattleId,
    pub province: ProvinceId,
    /// 戦場の重心 (ユニットマーカーと同じ位置)。
    pub pos: Pos2,
    /// ユニットマーカーの基準半径。
    pub radius: f32,
    /// 攻撃側戦力比の百分率 (`0..=100`, タグ内数値)。
    pub progress: u8,
    /// 戦場にいるユニット数 (カウンターの幅を決める)。
    pub unit_count: usize,
}

impl BattleMarker {
    /// 戦場にあるユニットカウンターの矩形 (`units::counter_rect` と同じ寸法・同じ画素格子)。
    fn counter_rect(&self) -> Rect {
        let (w, h) = symbol_size(self.radius, self.unit_count > 1);
        super::widgets::snap_rect(Rect::from_center_size(self.pos, egui::vec2(w, h)))
    }

    /// 戦場の枠 (ユニットカウンターを囲む破線の四角)。
    fn ring_rect(&self) -> Rect {
        self.counter_rect().expand(theme::SPACE_XS)
    }

    /// 戦闘タグ `52×24` の矩形: カウンターの真上 `4 px` 離し、水平中央揃え。
    pub fn tag_rect(&self) -> Rect {
        let badge_bottom = self.counter_rect().top() - theme::BATTLE_TAG_GAP;
        super::widgets::snap_rect(Rect::from_min_size(
            Pos2::new(self.pos.x - theme::BATTLE_TAG_W * 0.5, badge_bottom - theme::BATTLE_TAG_H),
            egui::vec2(theme::BATTLE_TAG_W, theme::BATTLE_TAG_H),
        ))
    }

    /// 戦闘タグの中心 (ホバー・クリックの基準点)。
    pub fn badge_center(&self) -> Pos2 {
        self.tag_rect().center()
    }

    /// タップ当たり判定 (中心基準で最小 `36×36 px`)。
    fn hit_rect(&self) -> Rect {
        let r = self.tag_rect();
        Rect::from_center_size(
            r.center(),
            egui::vec2(r.width().max(theme::HIT_MIN), r.height().max(theme::HIT_MIN)),
        )
    }
}

/// 攻撃側戦力 / 総戦力 を `0..=100` の整数％で返す (`48` 等)。
pub fn battle_progress_pct(world: &World, battle: &Battle) -> u8 {
    let atk = total_strength(world, &battle.attackers).raw().max(0);
    let def = total_strength(world, &battle.defenders).raw().max(0);
    let total = atk + def;
    if total == 0 {
        return 50;
    }
    ((atk as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0) as u8
}

/// 兵力の上限に対する割合 (0.0..=1.0、表示専用)。
pub fn strength_ratio(world: &World, strength: Fixed) -> f32 {
    let max = world.scenario().rules.unit_max_strength().raw();
    if max <= 0 {
        return 0.0;
    }
    (strength.raw() as f32 / max as f32).clamp(0.0, 1.0)
}

pub fn strength_color(world: &World, ratio: f32) -> Color32 {
    let t = world.scenario().rules.retreat_threshold().raw() as f32 / Fixed::SCALE as f32;
    if ratio < t.max(0.05) {
        GAUGE_LOW
    } else if ratio < (t * 2.0).max(0.1) {
        GAUGE_MID
    } else {
        GAUGE_HIGH
    }
}

/// 兵力を小数 1 桁 (0 方向切り捨て) で整形する (`85.1`)。
#[allow(dead_code)]
pub fn format_strength(s: Fixed) -> String {
    super::format_fixed1(s)
}

#[allow(dead_code)]
pub fn group_by_realm(world: &World, ids: &[UnitId]) -> Vec<(RealmId, usize, Fixed)> {
    let mut by: BTreeMap<RealmId, (usize, Fixed)> = BTreeMap::new();
    for u in ids.iter().filter_map(|&id| world.unit(id)) {
        let e = by.entry(u.owner).or_insert((0, Fixed::ZERO));
        e.0 += 1;
        e.1 += u.strength;
    }
    by.into_iter().map(|(r, (n, s))| (r, n, s)).collect()
}

/// 戦闘ストリップ用の短い経過時間 (時間 tick は `24h`、日 tick は `3日`)。
pub fn format_elapsed_short(world: &World, ticks: u64) -> String {
    match world.clock().tick_unit {
        TickUnit::Hour => format!("{ticks}h"),
        TickUnit::Day => format!("{ticks}日"),
    }
}

/// `ids` の総兵力 (存在しないユニットは 0)。
pub fn total_strength(world: &World, ids: &[UnitId]) -> Fixed {
    ids.iter().filter_map(|&id| world.unit(id)).map(|u| u.strength).sum()
}

/// 開始からの経過 tick を人が読める形にする (時間 tick は日数も添える)。
pub fn format_elapsed(world: &World, ticks: u64) -> String {
    match world.clock().tick_unit {
        TickUnit::Hour => format!("{ticks} tick ({} 日 {} 時間)", ticks / 24, ticks % 24),
        TickUnit::Day => format!("{ticks} 日"),
    }
}

fn centroid(world: &World, id: ProvinceId) -> Option<[f32; 2]> {
    world.adjacency().centroids.get(usize::from(id.0)).copied()
}

/// 戦闘の呼び名。開発者モードは `戦闘 #ID`、プレイヤーモードは `戦闘`。
pub fn battle_title(id: BattleId, mode: UiMode) -> String {
    match mode {
        UiMode::Developer => format!("戦闘 #{id}"),
        UiMode::Player => "戦闘".to_string(),
    }
}

/// 画面内に見える戦場マーカーを作る (描画とクリック判定で共用)。
pub fn build_battle_markers(view: &OverlayView<'_>, world: &World) -> Vec<BattleMarker> {
    let radius = marker_radius(view);
    let clip = view.rect.expand(radius + 14.0);
    let mut out = Vec::new();
    for b in world.battles() {
        let Some(uv) = centroid(world, b.province) else {
            continue;
        };
        let progress = battle_progress_pct(world, b);
        for pos in view.camera.project_uv_point(uv, view.rect, view.map_size) {
            if clip.contains(pos) {
                out.push(BattleMarker {
                    battle: b.id,
                    province: b.province,
                    pos,
                    radius,
                    progress,
                    unit_count: world.units_at(b.province).count(),
                });
            }
        }
    }
    out
}

/// 戦闘タグに当たったマーカー (当たり判定は最小 `36×36 px`)。
pub fn hit_battle_badge(markers: &[BattleMarker], pos: Pos2) -> Option<&BattleMarker> {
    markers
        .iter()
        .filter(|m| m.hit_rect().contains(pos))
        .min_by(|a, b| a.badge_center().distance(pos).total_cmp(&b.badge_center().distance(pos)))
}

/// 戦場の枠 (ユニットカウンターの背面に描く赤い破線の四角)。
pub fn draw_battle_rings(painter: &egui::Painter, markers: &[BattleMarker]) -> usize {
    for m in markers {
        let rect = m.ring_rect();
        painter.rect_filled(rect, theme::CORNER_RADIUS, BATTLE_FILL);
        let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
        painter.extend(Shape::dashed_line(&corners, Stroke::new(1.5, BATTLE_EDGE), 4.0, 3.0));
    }
    markers.len()
}

/// Rev3 戦闘タグ (直角 `52×24`: 上に `[剣] 50%`、下端 `4 px` に青 / 赤の綱引きバー)。
pub fn draw_battle_badges(painter: &egui::Painter, atlas: &PictogramAtlas, markers: &[BattleMarker]) -> usize {
    for m in markers {
        let tag = m.tag_rect();
        // 1. シャープ影 (2×2 px、ぼかし無し)
        painter.rect_filled(tag.translate(egui::vec2(2.0, 2.0)), CornerRadius::ZERO, COUNTER_SHADOW);
        // 2. 白地 + 赤 2 px 枠
        painter.rect_filled(tag, CornerRadius::ZERO, theme::SURFACE_BG);
        painter.rect_stroke(tag, CornerRadius::ZERO, theme::DANGER_PANEL_STROKE, StrokeKind::Inside);
        let inner = tag.shrink(theme::PANEL_BORDER_WIDTH);
        // 3. 上段: 剣 12 px + `%` 付きの優勢数値
        let top_row = Rect::from_min_max(inner.min, Pos2::new(inner.right(), inner.bottom() - 4.0));
        let ic = Rect::from_center_size(Pos2::new(inner.left() + 8.0, top_row.center().y), egui::vec2(12.0, 12.0));
        icons::paint_icon(painter, atlas, Picto::Swords, ic, BATTLE_RED);
        widgets::paint_text_left(
            painter,
            top_row,
            ic.right() + 2.0,
            &format!("{}%", m.progress),
            &theme::mono_small(),
            BATTLE_RED,
        );
        // 4. 下端 4 px: 攻撃側 (青) / 防御側 (赤) の綱引きバー
        let bar = Rect::from_min_max(Pos2::new(inner.left(), inner.bottom() - 4.0), inner.max);
        let split = widgets::snap(bar.left() + bar.width() * (f32::from(m.progress) / 100.0).clamp(0.0, 1.0));
        painter.rect_filled(Rect::from_min_max(bar.min, Pos2::new(split, bar.max.y)), CornerRadius::ZERO, theme::ACCENT);
        painter.rect_filled(Rect::from_min_max(Pos2::new(split, bar.min.y), bar.max), CornerRadius::ZERO, theme::DANGER);
    }
    markers.len()
}

/// 攻撃側ユニットのいるプロヴィンス → 戦場 の赤い太矢印 (黒縁 + 赤芯 + 矢じり) を描く。
pub fn draw_battle_arrows(painter: &egui::Painter, view: &OverlayView<'_>, world: &World) -> usize {
    let radius = marker_radius(view);
    let clip = view.rect.expand(24.0);
    let head_len = (radius * 1.5).clamp(9.0, 16.0);
    let mut drawn = 0;
    for b in world.battles() {
        let Some(goal) = centroid(world, b.province) else {
            continue;
        };
        let origins: BTreeSet<ProvinceId> = b
            .attackers
            .iter()
            .filter_map(|&id| world.unit(id))
            .map(|u| u.location)
            .filter(|&p| p != b.province)
            .collect();
        for from in origins {
            let Some(start) = centroid(world, from) else {
                continue;
            };
            for (p0, p1) in view.camera.project_uv_segment(start, goal, view.rect, view.map_size) {
                let len = p0.distance(p1);
                if len < 1.0 {
                    continue;
                }
                let dir = (p1 - p0) / len;
                let tail_gap = (radius + 3.0).min(len * 0.25);
                let tip_gap = (radius + 8.0).min(len * 0.4);
                let tail = p0 + dir * tail_gap;
                let tip = p1 - dir * tip_gap;
                let base = tip - dir * head_len.min((tip - tail).length());
                let visible = crate::camera::clip_segment_to_rect(tail, base, clip);
                let tip_visible = clip.contains(tip);
                if visible.is_none() && !tip_visible {
                    continue;
                }
                if let Some((a, b2)) = visible {
                    painter.line_segment([a, b2], Stroke::new(7.4, theme::BORDER));
                    painter.line_segment([a, b2], Stroke::new(4.2, BATTLE_RED));
                }
                let normal = egui::vec2(-dir.y, dir.x);
                let half = head_len * 0.55;
                let head = vec![tip, base + normal * half, base - normal * half];
                painter.add(Shape::convex_polygon(head, BATTLE_RED, Stroke::new(1.4, theme::BORDER)));
                drawn += 1;
            }
        }
    }
    drawn
}

/// 選択パネルのユニット情報に足す戦闘の行 (ラベル, 値)。
#[allow(dead_code)]
pub fn unit_battle_rows(world: &World, id: UnitId, mode: UiMode) -> Vec<(String, String)> {
    let now = world.clock().tick;
    let mut rows = Vec::new();
    let mut push = |role: &str, b: &Battle| {
        let elapsed = now.saturating_sub(b.start_tick);
        let text = match mode {
            UiMode::Developer => format!(
                "{role}: {} ({}, 開始から {})",
                province_display(world, b.province, mode),
                battle_title(b.id, mode),
                format_elapsed(world, elapsed)
            ),
            UiMode::Player => format!("{role}（{}）", format_elapsed_short(world, elapsed)),
        };
        rows.push(("戦闘".to_string(), text));
    };
    if let Some(b) = world.attacking_battle(id) {
        push("攻撃中", b);
    }
    if let Some(b) = world.defending_battle(id) {
        push("防御中", b);
    }
    rows
}
