//! 戦闘 (M3c) のマップ表示と、選択パネル用の戦闘情報。
//!
//! - 戦場マーカー: 戦闘中プロヴィンスの重心に赤い破線の四角 (ユニット記号の背面) と、左上に ✕ を描いた赤いひし形のバッジ。
//! - 攻撃矢印: 攻撃側ユニットのいるプロヴィンスの重心 → 戦場の重心へ赤い矢印 (同じ出発地は 1 本にまとめる)。
//! - カリング・`wrap_x`・ズームの扱いはユニットマーカー ([`super::units`]) と同じ
//!   (画面外のものは作らず、見えている周期コピーすべてに描く。半径は [`super::units::marker_radius`])。
//! - 兵力の数値整形・色分けなど、表示用の小さなヘルパもここに置く。
//!   表示用の浮動小数 (`f32`) はシミュレーション状態に影響しない。

use std::collections::{BTreeMap, BTreeSet};

use eframe::egui::{self, Color32, Pos2, Shape, Stroke};
use gsg_core::{Battle, BattleId, Fixed, ProvinceId, RealmId, TickUnit, UnitId, World};

use super::hud::OverlayView;
use super::theme::{
    self, BATTLE as BATTLE_RED, BATTLE_EDGE, BATTLE_FILL, GAUGE_HIGH, GAUGE_LOW, GAUGE_MID, HALO, MARKER_OUTLINE,
};
use super::units::{marker_radius, symbol_size};
use super::{province_display, UiMode};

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
    /// 戦場の枠 (ユニット記号を囲む正方形の半辺)。
    fn ring_half(&self) -> f32 {
        let (w, _) = symbol_size(self.radius);
        (w / 2.0 + 4.0).round()
    }

    /// ひし形バッジの中心 (ユニット記号の個数バッジ = 右上 の反対側)。
    fn badge_center(&self) -> Pos2 {
        let (w, h) = symbol_size(self.radius);
        Pos2::new((self.pos.x - w / 2.0).round(), (self.pos.y - h / 2.0 - 2.0).round())
    }

    /// ひし形の中心から頂点までの距離。
    fn badge_radius(&self) -> f32 {
        (self.radius * 0.9).max(7.0).round()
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
    super::format_fixed1(s)
}

/// `ids` を所有国 (`RealmId` 昇順) ごとにまとめる: (所有国, ユニット数, 総兵力)。
pub fn group_by_realm(world: &World, ids: &[UnitId]) -> Vec<(RealmId, usize, Fixed)> {
    let mut by: BTreeMap<RealmId, (usize, Fixed)> = BTreeMap::new();
    for u in ids.iter().filter_map(|&id| world.unit(id)) {
        let e = by.entry(u.owner).or_insert((0, Fixed::ZERO));
        e.0 += 1;
        e.1 += u.strength;
    }
    by.into_iter().map(|(r, (n, s))| (r, n, s)).collect()
}

/// 戦闘ボックスの見出し用の短い経過時間 (時間 tick は `24h`、日 tick は `3日`)。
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
        .filter(|m| {
            let d = m.badge_center();
            (d.x - pos.x).abs() + (d.y - pos.y).abs() <= m.badge_radius() + 3.0
        })
        .min_by(|a, b| {
            a.badge_center()
                .distance(pos)
                .total_cmp(&b.badge_center().distance(pos))
        })
}

/// 戦場の枠 (ユニット記号の背面に描く赤い破線の四角)。
pub fn draw_battle_rings(painter: &egui::Painter, markers: &[BattleMarker]) -> usize {
    for m in markers {
        let half = m.ring_half();
        let rect = egui::Rect::from_center_size(m.pos, egui::vec2(half * 2.0, half * 2.0));
        painter.rect_filled(rect, theme::CORNER_RADIUS, BATTLE_FILL);
        let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
        painter.extend(Shape::dashed_line(&corners, Stroke::new(1.5, BATTLE_EDGE), 4.0, 3.0));
    }
    markers.len()
}

/// ✕ を描いた赤いひし形のバッジ (ユニット記号の前面に描く)。
pub fn draw_battle_badges(painter: &egui::Painter, markers: &[BattleMarker]) -> usize {
    for m in markers {
        let c = m.badge_center();
        let r = m.badge_radius();
        let diamond = vec![c + egui::vec2(0.0, -r), c + egui::vec2(r, 0.0), c + egui::vec2(0.0, r), c + egui::vec2(-r, 0.0)];
        painter.add(Shape::convex_polygon(diamond, BATTLE_RED, Stroke::new(1.5, theme::BORDER)));
        let d = r * 0.4;
        let cross = Stroke::new(theme::ICON_STROKE, MARKER_OUTLINE);
        painter.line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], cross);
        painter.line_segment([c + egui::vec2(d, -d), c + egui::vec2(-d, d)], cross);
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
        let elapsed = now.saturating_sub(b.start_tick);
        let text = match mode {
            UiMode::Developer => format!(
                "{role}: {} ({}, 開始から {})",
                province_display(world, b.province, mode),
                battle_title(b.id, mode),
                format_elapsed(world, elapsed)
            ),
            // プレイヤーには県名は繰り返さず、経過だけを 1 行で。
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
