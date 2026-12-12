//! HUD: 上部バー、ホバーツールチップ、選択詳細パネル、マップ上のオーバーレイ線分。

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Shape, Stroke};
use gsg_core::{EdgeKind, Labels, MapMode, PathResult, ProvinceId, ProvinceKind, UnitId, World};

use super::theme::{self, Icon};
use super::{
    color_swatch, is_occupied, occupied_badge, province_kind_label, realm_color, realm_display, short_hash,
    suzerain_of, UiMode,
};
use crate::camera::Camera2D;
use crate::render::GpuStats;

/// 上部バーから要求された操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudAction {
    SetMapMode(MapMode),
    ToggleConsole,
    Reload,
    ResetCamera,
    TogglePause,
    SetSpeed(u8),
    ToggleAdjacencyOverlay,
    /// 開発者モードの表示切替 (開発者モードのときだけ上部バーに出る)。
    ToggleDevMode,
}

/// 上部バーの表示に必要な状態。
pub struct TopBarState {
    pub map_mode: MapMode,
    pub console_open: bool,
    pub zoom: f32,
    pub stats: GpuStats,
    /// 現在日時 (`1936-01-01 00:00`)。
    pub datetime_text: String,
    pub paused: bool,
    pub speed: u8,
    pub show_adjacency: bool,
    /// `scenario.json` の UI ラベル (国家 / 地方 / 県 など)。
    pub labels: Labels,
    /// 表示モード。プレイヤーモードでは開発用のボタン・統計を隠す。
    pub mode: UiMode,
    /// `World::state_hash()` (開発者モードのときだけ `Some`。毎フレーム計算しない)。
    pub state_hash: Option<u64>,
}

const MAP_MODES: [(MapMode, &str); 3] = [
    (MapMode::Country, "1"),
    (MapMode::State, "2"),
    (MapMode::Province, "3"),
];

/// 上部バーを描き、押された操作を返す。
///
/// プレイヤーモードでは リロード・隣接線・コンソール・GPU 統計を出さない (開発者モードでのみ表示)。
pub fn top_bar(ui: &mut egui::Ui, state: &TopBarState) -> Vec<HudAction> {
    let mut actions = Vec::new();
    let developer = state.mode.is_developer();
    egui::Panel::top("gsg_top_bar").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            // ---- 時間 ----
            ui.label(
                RichText::new(&state.datetime_text)
                    .monospace()
                    .strong()
                    .size(theme::TEXT_LARGE),
            );
            let (icon, tip) = if state.paused {
                (Icon::Play, "再生 (Space)")
            } else {
                (Icon::Pause, "一時停止 (Space)")
            };
            let resp = theme::icon_button(ui, icon, 24.0).on_hover_text(tip);
            if resp.clicked() {
                // ボタンにフォーカスを残すと直後の Space がボタン押下と二重発火するため手放す。
                resp.surrender_focus();
                actions.push(HudAction::TogglePause);
            }
            for speed in 1..=5u8 {
                let resp = ui
                    .selectable_label(state.speed == speed, speed.to_string())
                    .on_hover_text(format!("{speed}速 (+ / - で増減)"));
                if resp.clicked() {
                    resp.surrender_focus();
                    if state.speed != speed {
                        actions.push(HudAction::SetSpeed(speed));
                    }
                }
            }
            if state.paused {
                ui.label(RichText::new("一時停止中").color(theme::WARNING));
            }
            ui.separator();
            ui.label(RichText::new("マップモード").strong());
            for (mode, key) in MAP_MODES {
                // ラベルは scenario.labels の日本語だけ (「国家 (Country)」のような日英併記はしない)。
                let label = match mode {
                    MapMode::Country => &state.labels.realm,
                    MapMode::State => &state.labels.state,
                    MapMode::Province => &state.labels.province,
                };
                let resp = ui
                    .selectable_label(state.map_mode == mode, label)
                    .on_hover_text(format!("ショートカット: {key}"));
                if resp.clicked() && state.map_mode != mode {
                    actions.push(HudAction::SetMapMode(mode));
                }
            }
            ui.separator();
            if developer
                && ui
                    .selectable_label(state.console_open, "コンソール (F1)")
                    .on_hover_text("F1 または ` で開閉")
                    .clicked()
            {
                actions.push(HudAction::ToggleConsole);
            }
            if developer
                && ui
                    .button("リロード")
                    .on_hover_text("assets/ を再読み込み (失敗時は現状維持)")
                    .clicked()
            {
                actions.push(HudAction::Reload);
            }
            if ui
                .button("カメラリセット")
                .on_hover_text("Home / R")
                .clicked()
            {
                actions.push(HudAction::ResetCamera);
            }
            if developer {
                let resp = ui
                    .selectable_label(state.show_adjacency, "隣接線")
                    .on_hover_text("選択中プロヴィンスの隣接先を線で表示 (緑=陸路 / シアン破線=海峡)");
                if resp.clicked() {
                    resp.surrender_focus();
                    actions.push(HudAction::ToggleAdjacencyOverlay);
                }
                if ui
                    .selectable_label(true, state.mode.label())
                    .on_hover_text("クリックまたは F12 でプレイヤーモードに戻る")
                    .clicked()
                {
                    actions.push(HudAction::ToggleDevMode);
                }
            }
            ui.separator();
            // 途中で折り返さず、幅が足りなければ行ごと次の段へ回す。
            let stats = if developer {
                let hash = state.state_hash.map_or_else(String::new, |h| format!("   状態ハッシュ {}", short_hash(h)));
                format!(
                    "ズーム ×{:.2}   LUT転送 {}   ID転送 {}   ({}×{}){hash}",
                    state.zoom,
                    state.stats.lut_upload_count,
                    state.stats.id_upload_count,
                    state.stats.id_tex_size.0,
                    state.stats.id_tex_size.1,
                )
            } else {
                format!("ズーム ×{:.2}", state.zoom)
            };
            ui.add(egui::Label::new(RichText::new(stats).monospace().color(theme::TEXT_SECONDARY)).extend());
        });
    });
    actions
}

/// マップ上のプロヴィンスにホバー中のコンパクトなツールチップ。
///
/// 内部 ID・RGB・国タグはプレイヤーモードでは出さない。
pub fn hover_tooltip(ctx: &egui::Context, world: &World, prov: ProvinceId, pointer: egui::Pos2, mode: UiMode) {
    if prov.0 == 0 {
        return;
    }
    let Some(p) = world.province(prov) else {
        return;
    };
    let owner = world.province_owner(prov);
    let state_name = p
        .state_id
        .and_then(|sid| world.state(sid))
        .map(|s| s.name.as_str());
    egui::Area::new(egui::Id::unique("gsg_hover_tooltip"))
        .order(egui::Order::Tooltip)
        .fixed_pos(pointer + egui::vec2(18.0, 18.0))
        .constrain(true)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(280.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&p.name).strong().size(theme::TEXT_LARGE));
                    let sub = match (p.kind, state_name) {
                        (ProvinceKind::Land, Some(s)) => s,
                        (ProvinceKind::Land, None) => "?",
                        (_, Some(s)) => s,
                        (_, None) => province_kind_label(p.kind),
                    };
                    ui.label(RichText::new(sub).color(theme::TEXT_SECONDARY));
                });
                if !p.kind.is_water() && (p.kind == ProvinceKind::Land || owner.0 != 0) {
                    ui.horizontal(|ui| {
                        color_swatch(ui, realm_color(world, owner));
                        ui.label(format!("所有: {}", realm_display(world, owner, mode)));
                    });
                    if let Some(top) = suzerain_of(world, owner) {
                        ui.horizontal(|ui| {
                            color_swatch(ui, realm_color(world, top));
                            ui.label(format!("宗主: {}", realm_display(world, top, mode)));
                        });
                    }
                }
                if p.kind == ProvinceKind::Impassable {
                    ui.label(
                        RichText::new(format!("種別: {}", province_kind_label(p.kind)))
                            .color(theme::TEXT_SECONDARY),
                    );
                }
                if is_occupied(world, p) {
                    if let Some(ctl) = p.controller {
                        ui.horizontal(|ui| {
                            color_swatch(ui, realm_color(world, ctl));
                            ui.label(format!("占領: {}", realm_display(world, ctl, mode)));
                            occupied_badge(ui);
                        });
                    }
                }
            });
        });
}

/// 選択パネルの egui `Area` ID (テストからも参照)。
pub fn selection_panel_id() -> egui::Id {
    egui::Id::unique("gsg_selection_panel")
}

/// 選択パネルで押された閉じるボタン。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SelectionPanelAction {
    /// プロヴィンス選択の閉じるボタン。
    pub close_province: bool,
    /// ユニット選択の閉じるボタン。
    pub close_unit: bool,
}

/// 選択中ユニット・プロヴィンス / ステート / 国家の詳細パネル (右下の半透明オーバーレイ)。
///
/// 左下のコンソール (F1) と重ならないよう右下に固定する。ユニット選択中は上段にユニット情報を出し、
/// プロヴィンスも選択中なら下段に続けて出す (それぞれ独立に閉じられる)。
/// プレイヤーモードでは `ProvinceId` / `StateId` / `UnitId` / RGB を出さない。
pub fn selection_panel(
    ctx: &egui::Context,
    world: &World,
    selected: ProvinceId,
    selected_unit: Option<UnitId>,
    mode: UiMode,
) -> SelectionPanelAction {
    let mut action = SelectionPanelAction::default();
    let unit_rows =
        selected_unit.and_then(|id| super::units::unit_info_rows(world, id, mode).map(|r| (id, r)));
    let province = world.province(selected).filter(|_| selected.0 != 0);
    if unit_rows.is_none() && province.is_none() {
        return action;
    }

    egui::Area::new(selection_panel_id())
        .order(egui::Order::Middle)
        .anchor(
            egui::Align2::RIGHT_BOTTOM,
            egui::vec2(-theme::SCREEN_MARGIN, -theme::SCREEN_MARGIN),
        )
        .show(ctx, |ui| {
            egui::Frame::window(ui.style())
                .fill(theme::OVERLAY_BG)
                .stroke(Stroke::new(1.0, theme::BORDER))
                .show(ui, |ui| {
                    ui.set_min_width(260.0);
                    ui.set_max_width(400.0);
                    if let Some((id, rows)) = &unit_rows {
                        if unit_section(ui, world, *id, rows, mode) {
                            action.close_unit = true;
                        }
                        if province.is_some() {
                            ui.add_space(theme::SPACE_MD);
                            ui.separator();
                        }
                    }
                    if let Some(p) = province {
                        if province_section(ui, world, p, mode) {
                            action.close_province = true;
                        }
                        // 戦場プロヴィンスなら戦闘パネル (両陣営のユニット・総兵力・経過時間)。
                        if let Some(battle) = world.battle_at(p.id) {
                            ui.add_space(theme::SPACE_MD);
                            ui.separator();
                            super::battles::battle_section(ui, world, battle, mode);
                        }
                    }
                });
        });
    action
}

/// ユニット情報 (選択パネル上段)。閉じるボタンが押されたら `true`。
fn unit_section(ui: &mut egui::Ui, world: &World, id: UnitId, rows: &[(String, String)], mode: UiMode) -> bool {
    let mut close = false;
    let owner = world.unit(id).map(|u| u.owner);
    ui.horizontal(|ui| {
        if let Some(owner) = owner {
            color_swatch(ui, realm_color(world, owner));
        }
        ui.label(RichText::new(super::units::unit_title(world, id, mode)).heading().strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(ui, Icon::Close, 20.0)
                .on_hover_text("ユニットの選択を解除 (Esc)")
                .clicked()
            {
                close = true;
            }
        });
    });
    ui.label(
        RichText::new("右クリックで移動先を指定")
            .small()
            .color(theme::TEXT_SECONDARY),
    );
    egui::Grid::new("gsg_unit_grid")
        .num_columns(2)
        .spacing(theme::GRID_SPACING)
        .show(ui, |ui| {
            for (label, value) in rows {
                ui.label(label);
                ui.label(value);
                ui.end_row();
            }
        });
    close
}

/// プロヴィンス / ステート / 国家の詳細 (選択パネル)。閉じるボタンが押されたら `true`。
fn province_section(ui: &mut egui::Ui, world: &World, p: &gsg_core::Province, mode: UiMode) -> bool {
    let selected = p.id;
    let owner = world.province_owner(selected);
    let state = p.state_id.and_then(|sid| world.state(sid));
    let labels = &world.scenario().labels;
    let developer = mode.is_developer();
    let mut close = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(&p.name).heading().strong());
        if is_occupied(world, p) {
            occupied_badge(ui);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::icon_button(ui, Icon::Close, 20.0)
                .on_hover_text("選択を解除 (Esc)")
                .clicked()
            {
                close = true;
            }
        });
    });
    ui.separator();
    egui::Grid::new("gsg_selection_grid")
        .num_columns(2)
        .spacing(theme::GRID_SPACING)
        .show(ui, |ui| {
            // 内部 ID と RGB (マップ画像上の識別色) は開発者モードだけ。
            if developer {
                if p.kind.is_water() {
                    ui.label("プロヴィンス");
                } else {
                    ui.label(&labels.province);
                }
                ui.horizontal(|ui| {
                    color_swatch(ui, Color32::from_rgb(p.rgb[0], p.rgb[1], p.rgb[2]));
                    ui.label(format!(
                        "ID {}  {}",
                        p.id,
                        gsg_core::format_rgb_hex(&p.rgb)
                    ));
                });
                ui.end_row();
            }

            ui.label("種別");
            ui.label(province_kind_label(p.kind));
            ui.end_row();

            if !p.kind.is_water() {
                ui.label(&labels.state);
                match state {
                    Some(s) => {
                        ui.horizontal(|ui| {
                            color_swatch(ui, Color32::from_rgb(s.color[0], s.color[1], s.color[2]));
                            if developer {
                                ui.label(format!(
                                    "{} (ID {}, {} {})",
                                    s.name,
                                    s.id,
                                    s.provinces.len(),
                                    labels.province
                                ));
                            } else {
                                ui.label(format!("{} ({} {})", s.name, s.provinces.len(), labels.province));
                            }
                        });
                    }
                    None => {
                        ui.label("なし");
                    }
                }
                ui.end_row();

                if p.kind == ProvinceKind::Land || owner.0 != 0 {
                    ui.label(format!("所有{}", labels.realm));
                    ui.horizontal(|ui| {
                        color_swatch(ui, realm_color(world, owner));
                        ui.label(realm_display(world, owner, mode));
                    });
                    ui.end_row();

                    if let Some(top) = suzerain_of(world, owner) {
                        ui.label(format!("宗主{} (最上位)", labels.realm));
                        ui.horizontal(|ui| {
                            color_swatch(ui, realm_color(world, top));
                            ui.label(realm_display(world, top, mode));
                        });
                        ui.end_row();
                    }
                }

                if let Some(ctl) = p.controller {
                    ui.label(format!("占領{}", labels.realm));
                    ui.horizontal(|ui| {
                        color_swatch(ui, realm_color(world, ctl));
                        ui.label(realm_display(world, ctl, mode));
                    });
                    ui.end_row();
                }

                if owner.0 != 0 {
                    let owned_states = world.states.iter().filter(|s| s.owner == owner).count();
                    let controlled = world
                        .provinces
                        .iter()
                        .filter(|q| q.id.0 != 0 && q.controller == Some(owner))
                        .count();
                    ui.label(format!("{}規模", labels.realm));
                    ui.label(format!(
                        "{} {owned_states} / 支配{} {controlled}",
                        labels.state, labels.province
                    ));
                    ui.end_row();
                }
            }
        });
    close
}

// ---------------------------------------------------------------------------
// オーバーレイ線分 (マップ矩形でクリップ済みの Painter に描く)
// ---------------------------------------------------------------------------

/// オーバーレイ描画に必要な投影情報。
pub struct OverlayView<'a> {
    pub camera: &'a Camera2D,
    /// マップのビューポート矩形。
    pub rect: Rect,
    pub map_size: (u32, u32),
}

// 色はすべて `theme` のトークン (明るい海色・ライトテーマ上でも線を浮かせる暗色ハロー等)。
use theme::{
    EDGE_CANAL as CANAL_COLOR, EDGE_LAND as LAND_COLOR, EDGE_STRAIT as STRAIT_COLOR, HALO, MARKER_OUTLINE,
    PATH_GOAL as GOAL_COLOR, PATH_LINE as PATH_COLOR, PATH_START as START_COLOR,
};

impl OverlayView<'_> {
    /// 画面外の破線頂点を大量生成しないよう、少し広げた矩形で線分を切り詰める。
    fn clip_rect(&self) -> Rect {
        self.rect.expand(16.0)
    }

    fn segments(&self, a: [f32; 2], b: [f32; 2]) -> Vec<(Pos2, Pos2)> {
        self.camera
            .project_uv_segment_clipped(a, b, self.rect, self.clip_rect(), self.map_size)
    }

    fn points(&self, uv: [f32; 2]) -> Vec<Pos2> {
        let clip = self.clip_rect();
        self.camera
            .project_uv_point(uv, self.rect, self.map_size)
            .into_iter()
            .filter(|p| clip.contains(*p))
            .collect()
    }
}

fn centroid(world: &World, id: ProvinceId) -> Option<[f32; 2]> {
    world.adjacency().centroids.get(usize::from(id.0)).copied()
}

/// ハロー付きの実線 / 破線を 1 本描く。
fn styled_segment(painter: &egui::Painter, p0: Pos2, p1: Pos2, color: Color32, width: f32, dashed: bool) {
    let halo = Stroke::new(width + 2.5, HALO);
    let main = Stroke::new(width, color);
    if dashed {
        let pts = [p0, p1];
        painter.extend(Shape::dashed_line(&pts, halo, 7.0, 5.0));
        painter.extend(Shape::dashed_line(&pts, main, 7.0, 5.0));
    } else {
        painter.line_segment([p0, p1], halo);
        painter.line_segment([p0, p1], main);
    }
}

fn marker(painter: &egui::Painter, p: Pos2, radius: f32, fill: Color32) {
    painter.circle(p, radius, fill, Stroke::new(1.8, MARKER_OUTLINE));
    painter.circle_stroke(p, radius + 1.2, Stroke::new(1.0, HALO));
}

/// 隣接線の (色, 幅, 破線か)。
pub fn edge_style(kind: EdgeKind) -> (Color32, f32, bool) {
    match kind {
        EdgeKind::Land => (LAND_COLOR, 2.2, false),
        EdgeKind::Strait => (STRAIT_COLOR, 2.4, true),
        EdgeKind::Canal => (CANAL_COLOR, 2.4, true),
        EdgeKind::Blocked => (LAND_COLOR, 2.2, false),
    }
}

/// 選択中プロヴィンスから全隣接先への線分を描く。描いた線分数を返す。
pub fn draw_adjacency_overlay(
    painter: &egui::Painter,
    view: &OverlayView<'_>,
    world: &World,
    selected: ProvinceId,
) -> usize {
    let Some(from) = centroid(world, selected).filter(|_| selected.0 != 0) else {
        return 0;
    };
    let mut drawn = 0;
    for e in world.adjacency().neighbors(selected) {
        let Some(to) = centroid(world, e.to) else {
            continue;
        };
        let (color, width, dashed) = edge_style(e.kind);
        for (p0, p1) in view.segments(from, to) {
            styled_segment(painter, p0, p1, color, width, dashed);
            drawn += 1;
        }
        for p in view.points(to) {
            painter.circle(p, 3.0, color, Stroke::new(1.2, HALO));
        }
    }
    for p in view.points(from) {
        marker(painter, p, 4.5, LAND_COLOR);
    }
    drawn
}

/// 経路の折れ線＋始点・終点マーカーを描く。描いた線分数を返す。
pub fn draw_path_overlay(painter: &egui::Painter, view: &OverlayView<'_>, world: &World, path: &PathResult) -> usize {
    let uvs: Vec<[f32; 2]> = path.provinces.iter().filter_map(|&p| centroid(world, p)).collect();
    if uvs.len() != path.provinces.len() || uvs.is_empty() {
        return 0;
    }
    // 1. ハロー (下層) → 2. メイン線 → 3. 経由点 → 4. 始点・終点の順に重ねる。
    let segs: Vec<(Pos2, Pos2)> = uvs.windows(2).flat_map(|w| view.segments(w[0], w[1])).collect();
    for &(p0, p1) in &segs {
        painter.line_segment([p0, p1], Stroke::new(6.0, HALO));
    }
    for &(p0, p1) in &segs {
        painter.line_segment([p0, p1], Stroke::new(3.2, PATH_COLOR));
    }
    // 経由点の小円で折れ線の継ぎ目も埋める。
    for &uv in &uvs[1..uvs.len().saturating_sub(1)] {
        for p in view.points(uv) {
            painter.circle(p, 2.8, PATH_COLOR, Stroke::new(1.0, HALO));
        }
    }
    for p in view.points(uvs[0]) {
        marker(painter, p, 5.5, START_COLOR);
    }
    if let Some(&last) = uvs.last().filter(|_| uvs.len() > 1) {
        for p in view.points(last) {
            marker(painter, p, 6.5, GOAL_COLOR);
        }
    }
    segs.len()
}
