//! 戦闘 (M3c) のマップ表示と、選択パネル用の戦闘情報。
//!
//! - 戦場マーカー: 戦闘中プロヴィンスの重心に赤い輪 (ユニットマーカーの背面) と、左上に交差した剣のバッジ。
//! - 攻撃矢印: 攻撃側ユニットのいるプロヴィンスの重心 → 戦場の重心へ赤い矢印 (同じ出発地は 1 本にまとめる)。
//! - カリング・`wrap_x`・ズームの扱いはユニットマーカー ([`super::units`]) と同じ
//!   (画面外のものは作らず、見えている周期コピーすべてに描く。半径は [`super::units::marker_radius`])。
//! - 兵力の数値整形・色分けなど、表示用の小さなヘルパもここに置く。
//!   表示用の浮動小数 (`f32`) はシミュレーション状態に影響しない。

use std::collections::BTreeSet;

use eframe::egui::{self, Color32, Pos2, Shape, Stroke};
use gsg_core::{Battle, BattleId, Fixed, ProvinceId, TickUnit, UnitId, World};

use super::hud::OverlayView;
use super::theme::{
    self, BATTLE as BATTLE_RED, BATTLE_FILL, BATTLE_GUARD, GAUGE_HIGH, GAUGE_LOW, GAUGE_MID, HALO, MARKER_OUTLINE,
};
use super::units::marker_radius;
use super::{province_display, realm_display, UiMode};

/// 画面上の 1 つの戦場マーカー (1 戦闘の 1 周期コピー)。
#[derive(Clone, Debug, PartialEq)]
pub struct BattleMarker {
    pub battle: BattleId,
    pub province: ProvinceId,
    /// 戦場の重心 (ユニットマーカーと同じ位置)。
    pub pos: Pos2,
    /// ユニットマーカーの半径 (輪・バッジの大きさの基準)。
    pub radius: f32,
}

impl BattleMarker {
    /// 輪の半径。
    fn ring_radius(&self) -> f32 {
        self.radius + 7.0
    }

    /// 交差した剣のバッジの中心 (ユニットマーカーの個数バッジ = 右上 の反対側)。
    fn badge_center(&self) -> Pos2 {
        self.pos + egui::vec2(-self.radius * 0.9, -self.radius * 0.9 - 2.0)
    }

    fn badge_radius(&self) -> f32 {
        (self.radius * 0.9).max(7.5)
    }
}

/// 兵力の上限に対する割合 (0.0..=1.0、表示専用)。
pub fn strength_ratio(world: &World, strength: Fixed) -> f32 {
    let max = world.scenario().rules.unit_max_strength().raw();
    if max <= 0 {
        return 0.0;
    }
    (strength.raw() as f32 / max as f32).clamp(0.0, 1.0)
}

/// 兵力バーの色: 退却閾値付近を赤、その 2 倍までを橙、それ以上を緑にする。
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
pub fn format_strength(s: Fixed) -> String {
    let tenths = s.raw() / (Fixed::SCALE / 10);
    format!("{}.{}", tenths / 10, (tenths % 10).abs())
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
    let clip = view.rect.expand(radius + 12.0);
    let mut out = Vec::new();
    for b in world.battles() {
        let Some(uv) = centroid(world, b.province) else {
            continue;
        };
        for pos in view.camera.project_uv_point(uv, view.rect, view.map_size) {
            if clip.contains(pos) {
                out.push(BattleMarker {
                    battle: b.id,
                    province: b.province,
                    pos,
                    radius,
                });
            }
        }
    }
    out
}

/// 交差した剣のバッジに当たったマーカー。
pub fn hit_battle_badge(markers: &[BattleMarker], pos: Pos2) -> Option<&BattleMarker> {
    markers
        .iter()
        .filter(|m| m.badge_center().distance(pos) <= m.badge_radius() + 2.0)
        .min_by(|a, b| {
            a.badge_center()
                .distance(pos)
                .total_cmp(&b.badge_center().distance(pos))
        })
}

/// 戦場の輪 (ユニットマーカーの背面に描く)。
pub fn draw_battle_rings(painter: &egui::Painter, markers: &[BattleMarker]) -> usize {
    for m in markers {
        let r = m.ring_radius();
        painter.circle_filled(m.pos, r, BATTLE_FILL);
        painter.circle_stroke(m.pos, r, Stroke::new(4.6, HALO));
        painter.circle_stroke(m.pos, r, Stroke::new(3.0, BATTLE_RED));
    }
    markers.len()
}

/// 交差した剣のバッジ (ユニットマーカーの前面に描く)。
pub fn draw_battle_badges(painter: &egui::Painter, markers: &[BattleMarker]) -> usize {
    for m in markers {
        let c = m.badge_center();
        let r = m.badge_radius();
        painter.circle(c, r, BATTLE_RED, Stroke::new(1.4, MARKER_OUTLINE));
        let d = r * 0.5;
        let blade = Stroke::new((r * 0.26).clamp(1.4, 2.4), MARKER_OUTLINE);
        painter.line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], blade);
        painter.line_segment([c + egui::vec2(d, -d), c + egui::vec2(-d, d)], blade);
        // 柄 (十字鍔) を刃の端に付ける。
        let guard = Stroke::new(blade.width, BATTLE_GUARD);
        for s in [-1.0_f32, 1.0] {
            let tip = c + egui::vec2(s * d, s * d);
            painter.line_segment([tip + egui::vec2(-s * 1.8, s * 1.8), tip + egui::vec2(s * 1.8, -s * 1.8)], guard);
        }
    }
    markers.len()
}

/// 攻撃側ユニットのいるプロヴィンス → 戦場 の赤い矢印を描く。描いた矢印 (線分 + 矢じり) の数を返す。
pub fn draw_battle_arrows(painter: &egui::Painter, view: &OverlayView<'_>, world: &World) -> usize {
    let radius = marker_radius(view);
    let clip = view.rect.expand(24.0);
    let head_len = (radius * 1.5).clamp(8.0, 16.0);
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
                // 出発側はユニットマーカーの縁、到着側は戦場の輪の縁で止める。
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
                    painter.line_segment([a, b2], Stroke::new(6.0, HALO));
                    painter.line_segment([a, b2], Stroke::new(3.2, BATTLE_RED));
                }
                let normal = egui::vec2(-dir.y, dir.x);
                let half = head_len * 0.5;
                let head = vec![tip, base + normal * half, base - normal * half];
                painter.add(Shape::convex_polygon(head, BATTLE_RED, Stroke::new(1.4, MARKER_OUTLINE)));
                drawn += 1;
            }
        }
    }
    drawn
}

/// 選択パネルのユニット情報に足す戦闘の行 (ラベル, 値)。
pub fn unit_battle_rows(world: &World, id: UnitId, mode: UiMode) -> Vec<(String, String)> {
    let now = world.clock().tick;
    let mut rows = Vec::new();
    let mut push = |role: &str, b: &Battle| {
        rows.push((
            "戦闘".to_string(),
            format!(
                "{role}: {} ({}開始から {})",
                province_display(world, b.province, mode),
                match mode {
                    UiMode::Developer => format!("{}, ", battle_title(b.id, mode)),
                    UiMode::Player => String::new(),
                },
                format_elapsed(world, now.saturating_sub(b.start_tick))
            ),
        ));
    };
    if let Some(b) = world.attacking_battle(id) {
        push("攻撃中", b);
    }
    if let Some(b) = world.defending_battle(id) {
        push("防御中", b);
    }
    rows
}

/// 戦場プロヴィンスを選択したときの戦闘パネル (選択パネルの下段)。
pub fn battle_section(ui: &mut egui::Ui, world: &World, battle: &Battle, mode: UiMode) {
    let now = world.clock().tick;
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(battle_title(battle.id, mode))
                .heading()
                .strong()
                .color(BATTLE_RED),
        );
        let elapsed = format_elapsed(world, now.saturating_sub(battle.start_tick));
        let text = match mode {
            UiMode::Developer => format!("開始から {elapsed} (tick {} 〜)", battle.start_tick),
            UiMode::Player => format!("開始から {elapsed}"),
        };
        ui.label(egui::RichText::new(text).small().color(theme::TEXT_SECONDARY));
    });
    side_list(ui, world, "攻撃側", &battle.attackers, mode);
    ui.add_space(theme::SPACE_SM);
    side_list(ui, world, "防御側", &battle.defenders, mode);
}

fn side_list(ui: &mut egui::Ui, world: &World, title: &str, ids: &[UnitId], mode: UiMode) {
    let total = total_strength(world, ids);
    ui.label(
        egui::RichText::new(format!("{title} — {} 体 / 総兵力 {}", ids.len(), format_strength(total))).strong(),
    );
    egui::Grid::new(format!("gsg_battle_grid_{title}"))
        .num_columns(3)
        .spacing(theme::GRID_SPACING)
        .show(ui, |ui| {
            for &id in ids {
                let Some(u) = world.unit(id) else {
                    continue;
                };
                ui.horizontal(|ui| {
                    super::color_swatch(ui, super::realm_color(world, u.owner));
                    match mode {
                        UiMode::Developer => {
                            let tag = world.realm(u.owner).map_or_else(|| u.owner.to_string(), |r| r.tag.clone());
                            ui.label(format!("#{id} {tag}"));
                        }
                        UiMode::Player => {
                            ui.label(realm_display(world, u.owner, mode));
                        }
                    }
                });
                let ratio = strength_ratio(world, u.strength);
                ui.add(
                    egui::ProgressBar::new(ratio)
                        .desired_width(90.0)
                        .desired_height(8.0)
                        .fill(strength_color(world, ratio)),
                );
                ui.label(format!(
                    "{} / {}",
                    format_strength(u.strength),
                    format_strength(world.scenario().rules.unit_max_strength())
                ));
                ui.end_row();
            }
        });
}
