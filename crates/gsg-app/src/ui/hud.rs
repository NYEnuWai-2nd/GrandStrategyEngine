//! HUD (Neon 案): 上部の全幅バー 1 本・左下のインスペクタ・左下の 1 行ログ・右下のマップモード切替、
//! ホバーツールチップ、マップ上のオーバーレイ線分 (隣接線・経路)。
//!
//! 画面に置くのはこの 4 要素だけ (縦長のサイドバー・2 段パネル・見出しの色帯・長い操作ヒントは置かない)。
//! すべて直角・1 px の線・4 px 格子で、色は [`super::theme`] のトークンだけを使う。
//! 開発者モードでは上部バーの下に開発用の 2 段目を足す (プレイヤーモードの見た目は変えない)。
//!
//! 入力はマウス・タッチのどちらでも成り立つ: ここで出す操作はすべて「押す・タップする」だけで、
//! ホバー・右クリック・ファンクションキーにしかない操作は作らない。

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Shape, Stroke};
use gsg_core::{
    BattleSide, EdgeKind, Fixed, Labels, MapMode, PathResult, ProvinceId, ProvinceKind, RealmId, UnitId, World,
};

use super::theme::{self, Icon};
use super::widgets::{self, ButtonStyle, Cell, Edge, Value};
use super::{
    battles, format_fixed1, is_occupied, province_kind_label, realm_color, realm_display, short_hash, suzerain_of,
    units, UiMode,
};
use crate::camera::Camera2D;
use crate::render::GpuStats;

/// 上部バー・開発者 2 段目・マップモード切替から要求された操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudAction {
    SetMapMode(MapMode),
    ToggleConsole,
    Reload,
    ResetCamera,
    TogglePause,
    SetSpeed(u8),
    ToggleAdjacencyOverlay,
    /// 開発者モードの表示切替 (開発者モードのときだけ開発者 2 段目に出る)。
    ToggleDevMode,
    /// メニューの開閉。
    ToggleMenu,
}

// ---------------------------------------------------------------------------
// 上部バー
// ---------------------------------------------------------------------------

/// 上部バーの資源の欄。
#[derive(Clone, Debug, PartialEq)]
pub struct ResourceBar {
    /// 資源の呼び名 (`scenario.labels.resource`)。
    pub label: String,
    pub stockpile: String,
    /// `+14.0/日` のような日次収支。
    pub income: String,
}

/// 上部バーの支配率の欄。
#[derive(Clone, Debug, PartialEq)]
pub struct LandBar {
    /// 支配県数 / 全県数 (`22/47`)。
    pub counts: String,
    /// `46.8%`。
    pub ratio: String,
    /// 勝利条件 (`70%`)。勝敗判定が無ければ `None`。
    pub target: Option<String>,
    /// 勝利条件までの進み具合 (0.0..=1.0)。
    pub progress: Option<f32>,
    /// 期限までの残り日数。
    pub days_left: Option<u64>,
}

/// 上部バーに出す、操作する陣営の情報。
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerBar {
    pub name: String,
    pub color: Color32,
    pub resource: Option<ResourceBar>,
    pub land: LandBar,
    /// 交戦中の相手 (最上位 Realm の名前)。
    pub enemies: Vec<String>,
}

/// 開発者 2 段目に出す情報。
#[derive(Clone, Debug)]
pub struct DevBar {
    pub console_open: bool,
    pub show_adjacency: bool,
    pub zoom: f32,
    pub stats: GpuStats,
    /// `World::state_hash()` (開発者モードのときだけ `Some`。毎フレーム計算しない)。
    pub state_hash: Option<u64>,
}

/// 上部バーの表示に必要な状態。
pub struct TopBarState {
    /// 操作する陣営 (`None` = 観戦・未選択)。
    pub player: Option<PlayerBar>,
    /// 陣営が無いときに左端へ出す文言 (`観戦` など)。
    pub no_player_label: &'static str,
    /// 現在日時 (`1936-01-01 00:00`)。
    pub datetime_text: String,
    pub paused: bool,
    pub speed: u8,
    pub menu_open: bool,
    /// 表示モード。プレイヤーモードでは開発用の 2 段目を出さない。
    pub mode: UiMode,
    pub dev: DevBar,
}

const SPEED_KEYS: [&str; 5] = ["speed1", "speed2", "speed3", "speed4", "speed5"];

/// 上部バーのセル列 (左側)。幅・並びは [`top_bar_right_cells`] と合わせてモックどおり。
pub fn top_bar_left_cells(state: &TopBarState) -> Vec<Cell> {
    let mut cells = Vec::new();
    match &state.player {
        Some(p) => {
            cells.push(
                Cell::new(theme::HEADER_BG)
                    .swatch(p.color)
                    .run(&p.name, theme::body(), theme::HEADER_FG)
                    .min_width(36.0 * theme::U),
            );
            if let Some(r) = &p.resource {
                cells.push(
                    Cell::new(theme::BAR_BG)
                        .run(&r.label, theme::small(), theme::TEXT_SECONDARY)
                        .run(&r.stockpile, theme::mono(), theme::TEXT_PRIMARY)
                        .run(&r.income, theme::mono_small(), theme::POSITIVE)
                        .min_width(44.0 * theme::U),
                );
            }
            let mut land = Cell::new(theme::BAR_BG)
                .run("支配率", theme::small(), theme::TEXT_SECONDARY)
                .run(&p.land.counts, theme::mono(), theme::TEXT_PRIMARY)
                .run(&p.land.ratio, theme::mono(), theme::ACCENT)
                .min_width(46.0 * theme::U);
            if let Some(target) = &p.land.target {
                land = land.run(format!("/ {target}"), theme::mono_small(), theme::TEXT_SECONDARY);
            }
            if let Some(progress) = p.land.progress {
                land = land.meter(progress);
            }
            cells.push(land);
            if let Some(days) = p.land.days_left {
                cells.push(
                    Cell::new(theme::BAR_BG)
                        .run("期限まで", theme::small(), theme::TEXT_SECONDARY)
                        .run(format!("{days} 日"), theme::mono(), theme::TEXT_PRIMARY),
                );
            }
            if !p.enemies.is_empty() {
                cells.push(
                    Cell::new(theme::DANGER_BG)
                        .run(format!("交戦中: {}", p.enemies.join("、")), theme::small(), theme::DANGER_FG)
                        .min_width(36.0 * theme::U)
                        .centered(),
                );
            }
        }
        None => {
            cells.push(
                Cell::new(theme::HEADER_BG)
                    .run(state.no_player_label, theme::body(), theme::HEADER_FG)
                    .min_width(36.0 * theme::U),
            );
        }
    }
    cells
}

/// 上部バーのセル列 (右端): 日時・再生・速度 1〜5・一時停止表示・メニュー。
pub fn top_bar_right_cells(state: &TopBarState) -> Vec<Cell> {
    let mut cells = Vec::new();
    cells.push(
        Cell::new(theme::SURFACE_BG)
            .run(&state.datetime_text, theme::mono(), theme::TEXT_PRIMARY)
            .min_width(38.0 * theme::U)
            .centered()
            .edge(Edge::Left),
    );
    let (icon, tip) = if state.paused { (Icon::Play, "再生 (Space)") } else { (Icon::Pause, "一時停止 (Space)") };
    cells.push(
        Cell::new(theme::SURFACE_BG)
            .icon(icon, theme::TEXT_PRIMARY)
            .min_width(8.0 * theme::U)
            .centered()
            .edge(Edge::Left)
            .key("pause")
            .tooltip(tip),
    );
    for speed in 1..=5u8 {
        let selected = state.speed == speed;
        let (fill, fg) = if selected { (theme::HEADER_BG, theme::HEADER_FG) } else { (theme::SURFACE_BG, theme::TEXT_PRIMARY) };
        cells.push(
            Cell::new(fill)
                .run(speed.to_string(), theme::mono(), fg)
                .min_width(7.0 * theme::U)
                .centered()
                .edge(Edge::Left)
                .key(SPEED_KEYS[usize::from(speed - 1)])
                .tooltip(format!("{speed}速 (+ / - で増減)")),
        );
    }
    let chip = if state.paused {
        Cell::new(theme::PAUSE_BG).run("一時停止", theme::small(), theme::PAUSE_FG)
    } else {
        Cell::new(theme::SURFACE_BG).run("進行中", theme::small(), theme::TEXT_SECONDARY)
    };
    cells.push(
        chip.min_width(18.0 * theme::U)
            .centered()
            .edge(Edge::Left)
            .key("pause_chip")
            .tooltip(if state.paused { "再生 (Space)" } else { "一時停止 (Space)" }),
    );
    let (fill, fg) = if state.menu_open { (theme::HEADER_BG, theme::HEADER_FG) } else { (theme::SUBTLE_BG, theme::TEXT_PRIMARY) };
    cells.push(
        Cell::new(fill)
            .run("メニュー", theme::small(), fg)
            .min_width(18.0 * theme::U)
            .centered()
            .edge(Edge::Left)
            .key("menu")
            .tooltip("セーブ・ロード・やり直し・表示モード"),
    );
    cells
}

/// 上部バーを描き、押された操作を返す。プレイヤーモードでは開発者 2 段目を出さない。
pub fn top_bar(ui: &mut egui::Ui, state: &TopBarState) -> Vec<HudAction> {
    let mut actions = Vec::new();
    egui::Panel::top("gsg_top_bar")
        .exact_size(theme::BAR_H)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.fill(theme::BAR_BG))
        .show(ui, |ui| {
            let rect = widgets::full_width_rect(ui, theme::BAR_H);
            widgets::paint_edges(ui.painter(), rect, [false, false, true, false], theme::BORDER);
            let h = theme::BAR_H - 1.0;
            widgets::layout_cells_left(ui, rect.left(), rect.top(), h, &top_bar_left_cells(state));
            let right = widgets::layout_cells_right(ui, rect.right(), rect.top(), h, &top_bar_right_cells(state));
            // 右側のセル: [日時][再生][1..5][一時停止表示][メニュー]。
            let clicked = |i: usize| right.get(i).and_then(Option::as_ref).is_some_and(|r| r.clicked());
            if clicked(1) || clicked(7) {
                actions.push(HudAction::TogglePause);
            }
            for speed in 1..=5u8 {
                if clicked(1 + usize::from(speed)) && state.speed != speed {
                    actions.push(HudAction::SetSpeed(speed));
                }
            }
            if clicked(8) {
                actions.push(HudAction::ToggleMenu);
            }
        });
    if state.mode.is_developer() {
        dev_bar(ui, state, &mut actions);
    }
    actions
}

/// 開発者モードの 2 段目 (コンソール・リロード・隣接線・GPU 統計・状態ハッシュ)。
fn dev_bar(ui: &mut egui::Ui, state: &TopBarState, actions: &mut Vec<HudAction>) {
    let dev = &state.dev;
    egui::Panel::top("gsg_dev_bar")
        .exact_size(theme::STRIP_H)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.fill(theme::BAR_BG))
        .show(ui, |ui| {
            let rect = widgets::full_width_rect(ui, theme::STRIP_H);
            widgets::paint_edges(ui.painter(), rect, [false, false, true, false], theme::BORDER);
            let h = theme::STRIP_H - 1.0;
            let toggle = |on: bool| {
                if on {
                    (theme::HEADER_BG, theme::HEADER_FG)
                } else {
                    (theme::SURFACE_BG, theme::TEXT_PRIMARY)
                }
            };
            let (c_fill, c_fg) = toggle(dev.console_open);
            let (a_fill, a_fg) = toggle(dev.show_adjacency);
            let mut cells = vec![
                Cell::new(theme::PAUSE_BG)
                    .run(UiMode::Developer.label(), theme::small(), theme::PAUSE_FG)
                    .key("devmode")
                    .tooltip("クリックまたは F12 でプレイヤーモードに戻る"),
                Cell::new(c_fill)
                    .run("コンソール (F1)", theme::small(), c_fg)
                    .key("console")
                    .tooltip("F1 または ` で開閉"),
                Cell::new(theme::SURFACE_BG)
                    .run("リロード", theme::small(), theme::TEXT_PRIMARY)
                    .key("reload")
                    .tooltip("assets/ を再読み込み (失敗時は現状維持)"),
                Cell::new(a_fill)
                    .run("隣接線", theme::small(), a_fg)
                    .key("adjacency")
                    .tooltip("選択中プロヴィンスの隣接先を線で表示 (緑=陸路 / シアン破線=海峡)"),
            ];
            let stat = |text: String| Cell::new(theme::BAR_BG).run(text, theme::mono_small(), theme::TEXT_SECONDARY).edge(Edge::None);
            cells.push(stat(format!("ズーム ×{:.2}", dev.zoom)));
            cells.push(stat(format!("LUT転送 {}", dev.stats.lut_upload_count)));
            cells.push(stat(format!("ID転送 {}", dev.stats.id_upload_count)));
            cells.push(stat(format!("画像 {}×{}", dev.stats.id_tex_size.0, dev.stats.id_tex_size.1)));
            if let Some(hash) = dev.state_hash {
                cells.push(stat(format!("状態ハッシュ {}", short_hash(hash))));
            }
            let (responses, _) = widgets::layout_cells_left(ui, rect.left(), rect.top(), h, &cells);
            let clicked = |i: usize| responses.get(i).and_then(Option::as_ref).is_some_and(|r| r.clicked());
            if clicked(0) {
                actions.push(HudAction::ToggleDevMode);
            }
            if clicked(1) {
                actions.push(HudAction::ToggleConsole);
            }
            if clicked(2) {
                actions.push(HudAction::Reload);
            }
            if clicked(3) {
                actions.push(HudAction::ToggleAdjacencyOverlay);
            }
        });
}

// ---------------------------------------------------------------------------
// 右下: マップモード切替
// ---------------------------------------------------------------------------

/// マップモード切替の表示に必要な状態。
pub struct MapStripState {
    pub map_mode: MapMode,
    /// `scenario.json` の UI ラベル (国家 / 地方 / 県 など)。
    pub labels: Labels,
}

const MAP_MODES: [(MapMode, &str); 3] = [
    (MapMode::Country, "mm_country"),
    (MapMode::State, "mm_state"),
    (MapMode::Province, "mm_province"),
];

/// 右下端の連結セグメント `[国家][地方][県][初期化]` (初期化 = カメラのリセット)。
pub fn map_mode_strip(ctx: &egui::Context, state: &MapStripState) -> Vec<HudAction> {
    let mut actions = Vec::new();
    let mut cells = Vec::new();
    for (mode, key) in MAP_MODES {
        // ラベルは scenario.labels の日本語だけ (日英併記はしない)。
        let label = match mode {
            MapMode::Country => &state.labels.realm,
            MapMode::State => &state.labels.state,
            MapMode::Province => &state.labels.province,
        };
        let (fill, fg) = if state.map_mode == mode {
            (theme::HEADER_BG, theme::HEADER_FG)
        } else {
            (theme::SURFACE_BG, theme::TEXT_PRIMARY)
        };
        cells.push(
            Cell::new(fill)
                .run(label, theme::small(), fg)
                .min_width(12.0 * theme::U)
                .centered()
                .edge(Edge::Left)
                .key(key)
                .tooltip(format!("マップモード: {label}")),
        );
    }
    cells.push(
        Cell::new(theme::SUBTLE_BG)
            .run("初期化", theme::small(), theme::TEXT_PRIMARY)
            .min_width(14.0 * theme::U)
            .centered()
            .edge(Edge::Left)
            .key("mm_reset")
            .tooltip("カメラを初期位置に戻す (Home / R)"),
    );
    egui::Area::new(egui::Id::unique("gsg_map_mode_strip"))
        .fade_in(false)
        .order(egui::Order::Middle)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let total: f32 = cells.iter().map(|c| widgets::cell_width(ui.painter(), c)).sum();
            let (rect, _) = ui.allocate_exact_size(egui::vec2(total, theme::STRIP_H), Sense::hover());
            widgets::paint_edges(ui.painter(), rect, [true, false, false, false], theme::BORDER);
            let responses = widgets::layout_cells_left(ui, rect.left(), rect.top() + 1.0, theme::STRIP_H - 1.0, &cells).0;
            let clicked = |i: usize| responses.get(i).and_then(Option::as_ref).is_some_and(|r| r.clicked());
            for (i, (mode, _)) in MAP_MODES.iter().enumerate() {
                if clicked(i) && state.map_mode != *mode {
                    actions.push(HudAction::SetMapMode(*mode));
                }
            }
            if clicked(3) {
                actions.push(HudAction::ResetCamera);
            }
        });
    actions
}

// ---------------------------------------------------------------------------
// 左下: 1 行ログ
// ---------------------------------------------------------------------------

/// 1 行ログ・履歴に出す 1 件の出来事。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// `01-03 12:00` (発生時の日時)。
    pub stamp: String,
    pub text: String,
    /// 危険色で出す (戦闘・宣戦・エラーなど)。
    pub error: bool,
    /// 発生した tick (優先度の判定用)。
    pub tick: u64,
    /// プレイヤーに直接関係しない (AI 同士の出来事など)。優先度が低く、関係するものがあればそちらを出す。
    pub minor: bool,
}

/// 1 行ログの履歴に出す件数。
pub const LOG_HISTORY_ROWS: usize = 10;

pub fn log_strip_id() -> egui::Id {
    egui::Id::unique("gsg_log_strip")
}

/// 左下端の 1 行ログ。クリックで直近の履歴を開閉する。`true` を返したら開閉を要求している。
pub fn log_strip(ctx: &egui::Context, latest: Option<&Notice>, history: &[&Notice], open: bool) -> bool {
    let mut toggle = false;
    if open {
        egui::Area::new(egui::Id::unique("gsg_log_history"))
        .fade_in(false)
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(0.0, -theme::STRIP_H))
            .show(ctx, |ui| {
                let h = theme::STRIP_H * history.len().max(1) as f32;
                let (rect, _) = ui.allocate_exact_size(egui::vec2(theme::LOG_W, h), Sense::click());
                ui.painter().rect_filled(rect, theme::CORNER_RADIUS, theme::SURFACE_BG);
                widgets::paint_edges(ui.painter(), rect, [true, true, false, false], theme::BORDER);
                if history.is_empty() {
                    let row = Rect::from_min_size(rect.min, egui::vec2(rect.width(), theme::STRIP_H));
                    widgets::paint_text_left(ui.painter(), row, row.left() + theme::SPACE_SM, "まだ出来事はありません", &theme::small(), theme::TEXT_SECONDARY);
                }
                for (i, n) in history.iter().enumerate() {
                    let row = Rect::from_min_size(rect.min + egui::vec2(0.0, i as f32 * theme::STRIP_H), egui::vec2(rect.width(), theme::STRIP_H));
                    paint_notice_row(ui.painter(), row, n);
                    if i + 1 < history.len() {
                        let y = row.bottom() - 0.5;
                        ui.painter().line_segment([Pos2::new(row.left(), y), Pos2::new(row.right(), y)], theme::DIVIDER_STROKE);
                    }
                }
            });
    }
    egui::Area::new(log_strip_id())
        .fade_in(false)
        .order(egui::Order::Middle)
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(egui::vec2(theme::LOG_W, theme::STRIP_H), Sense::click());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "ログ"));
            let fill = if response.hovered() { theme::SUBTLE_BG } else { theme::BAR_BG };
            ui.painter().rect_filled(rect, theme::CORNER_RADIUS, fill);
            widgets::paint_edges(ui.painter(), rect, [true, true, false, false], theme::BORDER);
            match latest {
                Some(n) => paint_notice_row(ui.painter(), rect, n),
                None => {
                    widgets::paint_text_left(ui.painter(), rect, rect.left() + theme::SPACE_SM, "新しい出来事はありません", &theme::small(), theme::TEXT_SECONDARY);
                }
            }
            if response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("クリックで履歴を開閉").clicked() {
                toggle = true;
            }
        });
    toggle
}

/// `[MM-DD HH:00] メッセージ` を 1 行に描く。
fn paint_notice_row(painter: &egui::Painter, row: Rect, n: &Notice) {
    let color = if n.error { theme::DANGER_TEXT } else { theme::TEXT_PRIMARY };
    let x = row.left() + theme::SPACE_SM;
    let stamp = format!("[{}]", n.stamp);
    let used = widgets::paint_text_left(painter, row, x, &stamp, &theme::mono_small(), theme::TEXT_SECONDARY);
    let text_x = x + used + theme::SPACE_SM;
    let galley = widgets::layout_truncated(painter, &n.text, &theme::small(), color, (row.right() - theme::SPACE_SM - text_x).max(1.0));
    let y = row.center().y - galley.size().y / 2.0;
    painter.galley(widgets::snap_pos(Pos2::new(text_x, y)), galley, color);
}

// ---------------------------------------------------------------------------
// ホバーツールチップ
// ---------------------------------------------------------------------------

/// マップ上のプロヴィンスにホバー中のコンパクトなツールチップ。
///
/// 内部 ID・RGB・国タグはプレイヤーモードでは出さない。ここに出す情報はインスペクタでも見られる
/// (タッチ操作ではツールチップが出ない)。
pub fn hover_tooltip(ctx: &egui::Context, world: &World, prov: ProvinceId, pointer: egui::Pos2, mode: UiMode) {
    if prov.0 == 0 {
        return;
    }
    let Some(p) = world.province(prov) else {
        return;
    };
    let owner = world.province_owner(prov);
    let state_name = p.state_id.and_then(|sid| world.state(sid)).map(|s| s.name.as_str());
    egui::Area::new(egui::Id::unique("gsg_hover_tooltip"))
        .fade_in(false)
        .order(egui::Order::Tooltip)
        .fixed_pos(pointer + egui::vec2(theme::SPACE_MD, theme::SPACE_MD))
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
                        super::color_swatch(ui, realm_color(world, owner));
                        ui.label(format!("所有: {}", realm_display(world, owner, mode)));
                    });
                    if let Some(top) = suzerain_of(world, owner) {
                        ui.horizontal(|ui| {
                            super::color_swatch(ui, realm_color(world, top));
                            ui.label(format!("宗主: {}", realm_display(world, top, mode)));
                        });
                    }
                }
                if p.kind == ProvinceKind::Impassable {
                    ui.label(RichText::new(format!("種別: {}", province_kind_label(p.kind))).color(theme::TEXT_SECONDARY));
                }
                if is_occupied(world, p) {
                    if let Some(ctl) = p.controller {
                        ui.horizontal(|ui| {
                            super::color_swatch(ui, realm_color(world, ctl));
                            ui.label(format!("占領: {}", realm_display(world, ctl, mode)));
                            super::occupied_badge(ui);
                        });
                    }
                }
            });
        });
}

// ---------------------------------------------------------------------------
// 左下: インスペクタ
// ---------------------------------------------------------------------------

/// インスペクタの egui `Area` ID (テストからも参照)。
pub fn inspector_id() -> egui::Id {
    egui::Id::unique("gsg_inspector")
}

/// インスペクタのタブ。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InspectorTab {
    #[default]
    Province,
    Unit,
}

/// 実際に表示するタブ: ユニットが無ければプロヴィンス、プロヴィンスが無ければユニット、両方あれば要求どおり。
pub fn resolve_tab(has_province: bool, has_unit: bool, requested: InspectorTab) -> InspectorTab {
    match (has_province, has_unit) {
        (_, false) => InspectorTab::Province,
        (false, true) => InspectorTab::Unit,
        (true, true) => requested,
    }
}

/// インスペクタの最下部に出す、文脈に合う操作 (プロヴィンス選択時)。
#[derive(Clone, Debug, PartialEq)]
pub enum ProvinceAction {
    /// 出す操作がない。
    None,
    /// 自陣営の支配地: 編成ボタン (`blocked` が `Some` なら押せないので、ボタンではなく理由を 1 行で出す)。
    Recruit { owner: RealmId, cost: Fixed, blocked: Option<String> },
    /// 戦争中でない他の最上位陣営の土地: 宣戦布告ボタン (押すと確認を出す)。
    DeclareWar { target: RealmId },
    /// 交戦中の陣営の土地: 「〜と交戦中」の表示。
    AtWar { with: RealmId },
}

/// 選んだプロヴィンスに対して、操作する陣営 (`player`) に出す操作を決める。
///
/// 陸地だけが対象。支配している最上位陣営 (支配者がいなければ所有国) が自陣営なら編成、他陣営なら宣戦布告 /
/// 交戦中の表示。操作する陣営が無いとき (観戦・未選択) は何も出さない。
pub fn province_action(world: &World, player: Option<RealmId>, prov: ProvinceId) -> ProvinceAction {
    use gsg_core::CommandError;
    let Some(player) = player.filter(|p| p.0 != 0) else {
        return ProvinceAction::None;
    };
    let Some(p) = world.province(prov).filter(|p| p.id.0 != 0 && p.kind == ProvinceKind::Land) else {
        return ProvinceAction::None;
    };
    let holder = p.controller.unwrap_or_else(|| world.province_owner(prov));
    if holder.0 == 0 {
        return ProvinceAction::None;
    }
    if world.same_top_realm(holder, player) {
        if !world.resources_enabled() {
            return ProvinceAction::None;
        }
        let cost = world.scenario().rules.recruit_cost();
        let resource = &world.scenario().labels.resource;
        let blocked = match world.check_recruit(holder, prov) {
            Ok(()) => None,
            Err(CommandError::InsufficientStockpile { need, have, .. }) => {
                Some(format!("{resource}が足りません (必要 {} / 現在 {})", format_fixed1(need), format_fixed1(have)))
            }
            Err(CommandError::BattleInProgress(_)) => Some("戦闘中のため編成できません".to_string()),
            Err(CommandError::ProvinceNotOwned { .. }) => Some("占領地では編成できません".to_string()),
            Err(_) => Some("ここでは編成できません".to_string()),
        };
        return ProvinceAction::Recruit { owner: holder, cost, blocked };
    }
    let target = world.top_realm(holder);
    if world.at_war(player, target) {
        ProvinceAction::AtWar { with: target }
    } else {
        ProvinceAction::DeclareWar { target }
    }
}

/// インスペクタの描画に必要な状態。
pub struct InspectorCtx<'a> {
    pub world: &'a World,
    pub selected: ProvinceId,
    /// 選択中のユニット (`UnitId` 昇順。複数のときは一覧を出す)。
    pub selected_units: &'a [UnitId],
    pub tab: InspectorTab,
    pub mode: UiMode,
    /// 操作する陣営 (最上位 Realm。`None` = 観戦・未選択)。
    pub player: Option<RealmId>,
    /// 選択中のユニットのうち命令できるもの (自陣営のユニット、または開発者モード)。
    pub commandable: &'a [UnitId],
    /// 移動先を選んでいる最中か (「移動先を選ぶ」を押した後)。
    pub move_pick: bool,
}

/// インスペクタから要求された操作。
#[derive(Clone, Debug, PartialEq)]
pub enum InspectorAction {
    SetTab(InspectorTab),
    /// 閉じる (プロヴィンスとユニットの選択を解除)。
    Close,
    Recruit { owner: RealmId, province: ProvinceId },
    /// 宣戦布告 (押すと確認を出す)。
    DeclareWar(RealmId),
    /// 「移動先を選ぶ」: 次のタップ / クリックを移動先にする。
    PickMoveTarget,
    CancelMovePick,
    StopUnit(UnitId),
    /// 選択中の命令できるユニットすべての移動を中止する (複数選択用)。
    StopSelected,
    /// 複数選択の一覧の行を押した: そのユニットだけの選択にする。
    NarrowTo(UnitId),
}

/// 左下のインスペクタ (幅 288 px、ログ帯の直上)。何も選んでいなければ出さない。
///
/// `プロヴィンス` / `選択ユニット` の 2 タブを 1 つの枠の中で切り替える。戦闘中は枠内に戦闘ボックス、
/// 最下部には文脈に合う操作だけを出す。プレイヤーモードでは `ProvinceId` / `StateId` / `UnitId` / RGB を出さない。
pub fn inspector(ctx: &egui::Context, c: &InspectorCtx<'_>) -> Vec<InspectorAction> {
    let mut actions = Vec::new();
    let world = c.world;
    let units: Vec<UnitId> = c.selected_units.iter().copied().filter(|&id| world.unit(id).is_some()).collect();
    let multi = units.len() > 1;
    let province = world.province(c.selected).filter(|_| c.selected.0 != 0);
    if units.is_empty() && province.is_none() {
        return actions;
    }
    let tab = resolve_tab(province.is_some(), !units.is_empty(), c.tab);
    let shown_province = province
        .map(|p| p.id)
        .or_else(|| units.first().and_then(|&id| world.unit(id)).map(|u| u.location));
    let Some(shown) = shown_province.and_then(|id| world.province(id)) else {
        return actions;
    };
    let battle = world.battle_at(shown.id);
    // タブの括弧の数: 単独選択はその県のユニット数 (従来どおり)、複数選択は選択数。
    let tab_count = if multi { units.len() } else { world.units_at(shown.id).count() };
    // 複数選択のユニットタブでは見出しも県名ではなく選択数にする。
    let multi_title = (multi && tab == InspectorTab::Unit).then(|| format!("{} 部隊を選択中", units.len()));

    egui::Area::new(inspector_id())
        .fade_in(false)
        .order(egui::Order::Middle)
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(0.0, -theme::STRIP_H))
        .show(ctx, |ui| {
            let frame = egui::Frame::NONE.fill(theme::SURFACE_BG).show(ui, |ui| {
                ui.set_width(theme::INSPECTOR_W);
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                inspector_header(ui, c, shown, battle.is_some() && multi_title.is_none(), multi_title.as_deref(), &mut actions);
                inspector_tabs(ui, province.is_some(), !units.is_empty(), tab, tab_count, &mut actions);
                let body = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(theme::SPACE_MD as i8, theme::SPACE_SM as i8));
                body.show(ui, |ui| match tab {
                    InspectorTab::Province => province_body(ui, c, shown),
                    InspectorTab::Unit => match units.as_slice() {
                        [] => {}
                        [id] => unit_body(ui, c, *id),
                        many => units_list_body(ui, c, many, &mut actions),
                    },
                });
                match tab {
                    InspectorTab::Province => province_footer(ui, c, shown.id, &mut actions),
                    InspectorTab::Unit => {
                        if !units.is_empty() {
                            unit_footer(ui, c, &mut actions);
                        }
                    }
                }
            });
            widgets::paint_edges(ui.painter(), frame.response.rect, [true, true, false, false], theme::BORDER);
        });
    actions
}

fn inspector_header(
    ui: &mut egui::Ui,
    c: &InspectorCtx<'_>,
    shown: &gsg_core::Province,
    in_battle: bool,
    title: Option<&str>,
    actions: &mut Vec<InspectorAction>,
) {
    let rect = widgets::full_width_rect(ui, theme::BAR_H);
    ui.painter().rect_filled(rect, theme::CORNER_RADIUS, theme::HEADER_BG);
    widgets::paint_edges(ui.painter(), rect, [false, false, true, false], theme::BORDER);
    let mut x = rect.left() + theme::SPACE_MD;
    x += widgets::paint_text_left(ui.painter(), rect, x, title.unwrap_or(&shown.name), &theme::large(), theme::HEADER_FG);
    x += theme::SPACE_SM;
    let chip = |ui: &mut egui::Ui, x: f32, text: &str, fill: Color32, fg: Color32| -> f32 {
        let font = theme::small();
        let w = widgets::text_width(ui.painter(), text, &font) + 2.0 * theme::SPACE_SM;
        let r = Rect::from_min_size(widgets::snap_pos(Pos2::new(x, rect.center().y - 2.0 * theme::U)), egui::vec2(widgets::snap(w), 4.0 * theme::U));
        ui.painter().rect_filled(r, theme::CORNER_RADIUS, fill);
        widgets::paint_edges(ui.painter(), r, [true, true, true, true], theme::HEADER_FG);
        widgets::paint_text_center(ui.painter(), r, text, &font, fg);
        r.width() + theme::SPACE_SM
    };
    if in_battle {
        x += chip(ui, x, "戦闘中", theme::DANGER_BG, theme::DANGER_FG);
    }
    if title.is_none() && is_occupied(c.world, shown) {
        chip(ui, x, "占領中", theme::PAUSE_BG, theme::PAUSE_FG);
    }
    let close = Rect::from_center_size(Pos2::new(rect.right() - theme::SPACE_SM - theme::ICON_BOX / 2.0, rect.center().y), egui::vec2(theme::ICON_BOX, theme::ICON_BOX));
    let resp = ui.interact(close, ui.scope_id().with("inspector_close"), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, Icon::Close.name()));
    if resp.hovered() {
        ui.painter().rect_filled(close, theme::CORNER_RADIUS, theme::TEXT_SECONDARY);
    }
    theme::paint_icon(ui.painter(), close, Icon::Close, theme::HEADER_FG);
    if resp.on_hover_text("選択を解除 (Esc)").clicked() {
        actions.push(InspectorAction::Close);
    }
}

fn inspector_tabs(
    ui: &mut egui::Ui,
    has_province: bool,
    has_unit: bool,
    tab: InspectorTab,
    unit_count: usize,
    actions: &mut Vec<InspectorAction>,
) {
    let rect = widgets::full_width_rect(ui, theme::STRIP_H);
    let half = rect.width() / 2.0;
    let unit_label = if has_unit { format!("選択ユニット ({unit_count})") } else { "選択ユニット".to_string() };
    let tabs = [
        (InspectorTab::Province, "プロヴィンス", has_province, "tab_province"),
        (InspectorTab::Unit, unit_label.as_str(), has_unit, "tab_unit"),
    ];
    for (i, (which, label, enabled, key)) in tabs.into_iter().enumerate() {
        let r = Rect::from_min_size(Pos2::new(rect.left() + half * i as f32, rect.top()), egui::vec2(half, rect.height()));
        let active = tab == which;
        let (fill, fg) = if active {
            (theme::SURFACE_BG, theme::TEXT_PRIMARY)
        } else {
            (theme::SUBTLE_BG, theme::TEXT_SECONDARY)
        };
        ui.painter().rect_filled(r, theme::CORNER_RADIUS, fill);
        widgets::paint_edges(ui.painter(), r, [false, i == 0, !active, false], theme::BORDER);
        widgets::paint_text_center(ui.painter(), r, label, &theme::small(), if enabled { fg } else { theme::TEXT_SECONDARY });
        if enabled {
            let resp = ui.interact(r, ui.scope_id().with(key), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Tab, true, label));
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !active {
                actions.push(InspectorAction::SetTab(which));
            }
        }
    }
}

/// プロヴィンスタブの本文 (表と戦闘ボックス)。
fn province_body(ui: &mut egui::Ui, c: &InspectorCtx<'_>, p: &gsg_core::Province) {
    let world = c.world;
    let mode = c.mode;
    let developer = mode.is_developer();
    let labels = &world.scenario().labels;
    let owner = world.province_owner(p.id);
    let state = p.state_id.and_then(|sid| world.state(sid));
    let mut rows: Vec<(String, Value)> = Vec::new();
    // 内部 ID と RGB (マップ画像上の識別色) は開発者モードだけ。
    if developer {
        let swatch = Color32::from_rgb(p.rgb[0], p.rgb[1], p.rgb[2]);
        let name = if p.kind.is_water() { "プロヴィンス" } else { labels.province.as_str() };
        rows.push((name.to_string(), Value::swatch(format!("ID {}  {}", p.id, gsg_core::format_rgb_hex(&p.rgb)), swatch)));
    }
    rows.push(("種別".into(), Value::text(province_kind_label(p.kind))));
    if !p.kind.is_water() {
        let state_row = match state {
            Some(s) => {
                let swatch = Color32::from_rgb(s.color[0], s.color[1], s.color[2]);
                let text = if developer {
                    format!("{} (ID {}, {} {})", s.name, s.id, s.provinces.len(), labels.province)
                } else {
                    format!("{}（{} {}）", s.name, s.provinces.len(), labels.province)
                };
                Value::swatch(text, swatch)
            }
            None => Value::text("なし"),
        };
        rows.push((labels.state.clone(), state_row));
        if p.kind == ProvinceKind::Land || owner.0 != 0 {
            rows.insert(0, (format!("所有{}", labels.realm), Value::swatch(realm_display(world, owner, mode), realm_color(world, owner))));
            if let Some(top) = suzerain_of(world, owner) {
                rows.push((format!("宗主{}", labels.realm), Value::swatch(realm_display(world, top, mode), realm_color(world, top))));
            }
        }
        if let Some(ctl) = p.controller.filter(|_| is_occupied(world, p)) {
            rows.push((format!("占領{}", labels.realm), Value::swatch(realm_display(world, ctl, mode), realm_color(world, ctl))));
        }
        if owner.0 != 0 {
            let owned_states = world.states.iter().filter(|s| s.owner == owner).count();
            let controlled = world.provinces.iter().filter(|q| q.id.0 != 0 && q.controller == Some(owner)).count();
            rows.push((
                format!("{}規模", labels.realm),
                Value::number(format!("{} {owned_states} / 支配{} {controlled}", labels.state, labels.province)),
            ));
        }
    }
    let n = rows.len();
    for (i, (label, value)) in rows.iter().enumerate() {
        widgets::kv_row(ui, label, value, i + 1 == n);
    }
    if let Some(battle) = world.battle_at(p.id) {
        ui.add_space(theme::SPACE_SM);
        battle_box(ui, world, battle, mode);
    }
}

/// 戦闘ボックス: 危険色の見出し (経過時間と攻撃側 vs 防御側の総兵力) + 攻撃側 / 防御側の 2 列。
fn battle_box(ui: &mut egui::Ui, world: &World, battle: &gsg_core::Battle, mode: UiMode) {
    let now = world.clock().tick;
    let elapsed = battles::format_elapsed_short(world, now.saturating_sub(battle.start_tick));
    let head = widgets::full_width_rect(ui, theme::STRIP_H);
    ui.painter().rect_filled(head, theme::CORNER_RADIUS, theme::DANGER_BG);
    let title = match mode {
        UiMode::Developer => format!("{}（{elapsed}）", battles::battle_title(battle.id, mode)),
        UiMode::Player => format!("戦闘（{elapsed}）"),
    };
    widgets::paint_text_left(ui.painter(), head, head.left() + theme::SPACE_SM, &title, &theme::small(), theme::DANGER_FG);
    let atk = battles::total_strength(world, &battle.attackers);
    let def = battles::total_strength(world, &battle.defenders);
    widgets::paint_text_right(
        ui.painter(),
        head,
        head.right() - theme::SPACE_SM,
        &format!("{} vs {}", format_fixed1(atk), format_fixed1(def)),
        &theme::mono_small(),
        theme::DANGER_FG,
    );
    let sides = [(BattleSide::Attacker, "攻撃側", &battle.attackers), (BattleSide::Defender, "防御側", &battle.defenders)];
    let groups: Vec<Vec<(RealmId, usize, Fixed)>> = sides.iter().map(|(_, _, ids)| battles::group_by_realm(world, ids)).collect();
    let rows = groups.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let h = theme::STRIP_H + rows as f32 * 5.0 * theme::U;
    let body = widgets::full_width_rect(ui, h);
    ui.painter().rect_filled(body, theme::CORNER_RADIUS, theme::DANGER_SOFT_BG);
    let half = body.width() / 2.0;
    for (i, ((_, title, ids), group)) in sides.iter().zip(&groups).enumerate() {
        let col = Rect::from_min_size(Pos2::new(body.left() + half * i as f32, body.top()), egui::vec2(half, body.height()));
        let head_row = Rect::from_min_size(col.min, egui::vec2(col.width(), theme::STRIP_H));
        widgets::paint_text_left(ui.painter(), head_row, col.left() + theme::SPACE_SM, &format!("{title} ({})", ids.len()), &theme::small(), theme::TEXT_SECONDARY);
        for (j, (realm, _, strength)) in group.iter().enumerate() {
            let row = Rect::from_min_size(col.min + egui::vec2(0.0, theme::STRIP_H + j as f32 * 5.0 * theme::U), egui::vec2(col.width(), 5.0 * theme::U));
            let mut x = col.left() + theme::SPACE_SM;
            widgets::paint_swatch(ui.painter(), widgets::swatch_rect(row, x), realm_color(world, *realm), theme::BORDER);
            x += theme::SWATCH + theme::SPACE_XS;
            let name = world.realm(*realm).map_or("?", |r| r.name.as_str());
            let value = format_fixed1(*strength);
            let value_w = widgets::text_width(ui.painter(), &value, &theme::mono_small());
            let name_max = (col.right() - theme::SPACE_SM - value_w - theme::SPACE_SM - x).max(1.0);
            let name_galley = widgets::layout_truncated(ui.painter(), name, &theme::small(), theme::TEXT_PRIMARY, name_max);
            let y = row.center().y - name_galley.size().y / 2.0;
            ui.painter().galley(widgets::snap_pos(Pos2::new(x, y)), name_galley, theme::TEXT_PRIMARY);
            widgets::paint_text_right(ui.painter(), row, col.right() - theme::SPACE_SM, &value, &theme::mono_small(), theme::TEXT_PRIMARY);
        }
    }
    let mid = body.left() + half;
    ui.painter().line_segment([Pos2::new(widgets::snap(mid) + 0.5, body.top()), Pos2::new(widgets::snap(mid) + 0.5, body.bottom())], theme::BORDER_STROKE);
    widgets::paint_frame(ui.painter(), Rect::from_min_max(head.min, body.max));
}

/// プロヴィンスタブの最下部: 文脈に合う操作 1 つ、または押せない理由 1 行。
fn province_footer(ui: &mut egui::Ui, c: &InspectorCtx<'_>, prov: ProvinceId, actions: &mut Vec<InspectorAction>) {
    let world = c.world;
    let name = |r: RealmId| realm_display(world, r, c.mode);
    match province_action(world, c.player, prov) {
        ProvinceAction::None => {}
        ProvinceAction::Recruit { owner, cost, blocked: None } => {
            let rect = footer_rect(ui);
            let label = format!("部隊編成（コスト {}）", format_fixed1(cost));
            if widgets::button(ui, rect, "recruit", &label, ButtonStyle::PRIMARY).clicked() {
                actions.push(InspectorAction::Recruit { owner, province: prov });
            }
        }
        ProvinceAction::Recruit { blocked: Some(reason), .. } => {
            footer_note(ui, &reason, theme::BAR_BG, theme::TEXT_SECONDARY);
        }
        ProvinceAction::DeclareWar { target } => {
            let rect = footer_rect(ui);
            if widgets::button(ui, rect, "declare", "宣戦布告", ButtonStyle::DANGER).clicked() {
                actions.push(InspectorAction::DeclareWar(target));
            }
        }
        ProvinceAction::AtWar { with } => {
            footer_note(ui, &format!("{}と交戦中", name(with)), theme::DANGER_SOFT_BG, theme::DANGER_TEXT);
        }
    }
}

/// 操作欄の矩形 (高さ 32 px)。
fn footer_rect(ui: &mut egui::Ui) -> Rect {
    widgets::full_width_rect(ui, theme::BAR_H)
}

/// 操作欄の 1 行の注記 (押せない理由・交戦中の表示)。
fn footer_note(ui: &mut egui::Ui, text: &str, fill: Color32, fg: Color32) {
    let rect = footer_rect(ui);
    ui.painter().rect_filled(rect, theme::CORNER_RADIUS, fill);
    widgets::paint_edges(ui.painter(), rect, [true, false, false, false], theme::BORDER);
    widgets::paint_text_center(ui.painter(), rect, text, &theme::small(), fg);
}

/// 選択ユニットタブの本文。
fn unit_body(ui: &mut egui::Ui, c: &InspectorCtx<'_>, id: UnitId) {
    let world = c.world;
    let Some(u) = world.unit(id) else {
        return;
    };
    let title = units::unit_title(world, id, c.mode);
    let rect = widgets::full_width_rect(ui, theme::ROW_H);
    let x = rect.left();
    widgets::paint_swatch(ui.painter(), widgets::swatch_rect(rect, x), realm_color(world, u.owner), theme::BORDER);
    widgets::paint_text_left(ui.painter(), rect, x + theme::SWATCH + theme::SPACE_SM, &title, &theme::large(), theme::TEXT_PRIMARY);
    let rows = units::unit_value_rows(world, id, c.mode).unwrap_or_default();
    let n = rows.len();
    for (i, (label, value)) in rows.iter().enumerate() {
        widgets::kv_row(ui, label, value, i + 1 == n);
    }
}

/// 複数選択の本文: 合計兵力の行と、1 部隊 1 行の一覧 (行を押すとその部隊だけの選択に絞る)。
///
/// 行の高さは 32 px (タッチ対象)。6 行を超えたらスクロールする。
fn units_list_body(ui: &mut egui::Ui, c: &InspectorCtx<'_>, ids: &[UnitId], actions: &mut Vec<InspectorAction>) {
    let world = c.world;
    let total: Fixed = ids.iter().filter_map(|&id| world.unit(id)).map(|u| u.strength).sum();
    let head = widgets::full_width_rect(ui, theme::ROW_H);
    widgets::paint_text_left(ui.painter(), head, head.left(), &format!("合計兵力（{} 部隊）", ids.len()), &theme::small(), theme::TEXT_SECONDARY);
    widgets::paint_text_right(ui.painter(), head, head.right(), &format_fixed1(total), &theme::mono(), theme::TEXT_PRIMARY);
    let list_h = (ids.len().min(LIST_VISIBLE_ROWS) as f32) * theme::BAR_H;
    egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        for &id in ids {
            let Some(u) = world.unit(id) else {
                continue;
            };
            let row = widgets::full_width_rect(ui, theme::BAR_H);
            let resp = ui.interact(row, ui.scope_id().with(("unit_row", id)), Sense::click());
            let name = units::unit_row_name(world, id, c.mode);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.hovered() {
                ui.painter().rect_filled(row, theme::CORNER_RADIUS, theme::BAR_BG);
            }
            let painter = ui.painter();
            let (sw, sh) = (6.0 * theme::U, 4.0 * theme::U);
            let symbol = Rect::from_center_size(widgets::snap_pos(Pos2::new(row.left() + sw / 2.0, row.center().y)), egui::vec2(sw, sh));
            units::paint_unit_symbol(painter, symbol, realm_color(world, u.owner));
            let strength = format_fixed1(u.strength);
            widgets::paint_text_right(painter, row, row.right(), &strength, &theme::mono_small(), theme::TEXT_PRIMARY);
            let status = units::unit_status_label(world, id);
            let status_right = row.right() - LIST_STRENGTH_W;
            widgets::paint_text_right(painter, row, status_right, status, &theme::small(), status_color(status));
            let name_x = row.left() + sw + theme::SPACE_SM;
            let name_max = (status_right - LIST_STATUS_W - name_x).max(1.0);
            let galley = widgets::layout_truncated(painter, &name, &theme::small(), theme::TEXT_PRIMARY, name_max);
            let y = row.center().y - galley.size().y / 2.0;
            painter.galley(widgets::snap_pos(Pos2::new(name_x, y)), galley, theme::TEXT_PRIMARY);
            painter.line_segment(
                [Pos2::new(row.left(), widgets::snap(row.bottom()) - 0.5), Pos2::new(row.right(), widgets::snap(row.bottom()) - 0.5)],
                theme::DIVIDER_STROKE,
            );
            if resp.clicked() {
                actions.push(InspectorAction::NarrowTo(id));
            }
        }
    });
}

/// 一覧に同時に出す行数 (これを超えたらスクロール)。
const LIST_VISIBLE_ROWS: usize = 6;
/// 一覧の兵力列・状態列の幅 (4U の倍数)。
const LIST_STRENGTH_W: f32 = 14.0 * theme::U;
const LIST_STATUS_W: f32 = 16.0 * theme::U;

/// 一覧の状態の文字色 (戦闘中だけ危険色)。
fn status_color(status: &str) -> Color32 {
    if status == "戦闘中" {
        theme::DANGER_TEXT
    } else {
        theme::TEXT_SECONDARY
    }
}

/// 選択ユニットタブの最下部: 「移動先を選ぶ」(命令できるユニットがあるときのみ) と、移動中なら「移動を中止」。
/// 命令できるユニットが無いときは、押せないボタンではなく理由を 1 行で出す。
fn unit_footer(ui: &mut egui::Ui, c: &InspectorCtx<'_>, actions: &mut Vec<InspectorAction>) {
    if c.commandable.is_empty() {
        footer_note(ui, "他国のユニットです (情報のみ)", theme::BAR_BG, theme::TEXT_SECONDARY);
        return;
    }
    let moving: Vec<UnitId> = c.commandable.iter().copied().filter(|&id| c.world.unit(id).is_some_and(|u| u.movement.is_some())).collect();
    let rect = footer_rect(ui);
    let (pick_rect, stop_rect) = if moving.is_empty() {
        (rect, None)
    } else {
        let half = widgets::snap(rect.width() / 2.0);
        (
            Rect::from_min_size(rect.min, egui::vec2(half, rect.height())),
            Some(Rect::from_min_max(Pos2::new(rect.left() + half, rect.top()), rect.max)),
        )
    };
    let multi = c.commandable.len() > 1;
    if c.move_pick {
        if widgets::button(ui, pick_rect, "pick", "移動先を選択中 (取消)", ButtonStyle::PRIMARY).clicked() {
            actions.push(InspectorAction::CancelMovePick);
        }
    } else {
        let label = if multi { format!("移動先を選ぶ（{}）", c.commandable.len()) } else { "移動先を選ぶ".to_string() };
        if widgets::button(ui, pick_rect, "pick", &label, ButtonStyle::NORMAL).clicked() {
            actions.push(InspectorAction::PickMoveTarget);
        }
    }
    if let Some(r) = stop_rect {
        if widgets::button(ui, r, "stop", "移動を中止", ButtonStyle::SUBTLE).clicked() {
            match moving.as_slice() {
                [only] if !multi => actions.push(InspectorAction::StopUnit(*only)),
                _ => actions.push(InspectorAction::StopSelected),
            }
        }
    }
    if c.move_pick {
        // 地図のタップを待っていることを 1 行で伝える。
        let hint = widgets::full_width_rect(ui, theme::STRIP_H);
        ui.painter().rect_filled(hint, theme::CORNER_RADIUS, theme::PAUSE_BG);
        widgets::paint_text_center(ui.painter(), hint, "地図で行き先をタップ / クリック (Esc で取消)", &theme::small(), theme::PAUSE_FG);
    }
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

/// 経路・隣接線の端点マーカー (正方形)。
fn marker(painter: &egui::Painter, p: Pos2, radius: f32, fill: Color32) {
    let r = Rect::from_center_size(p, egui::vec2(radius * 2.0, radius * 2.0));
    painter.rect_filled(r, theme::CORNER_RADIUS, fill);
    painter.rect_stroke(r, theme::CORNER_RADIUS, Stroke::new(1.5, MARKER_OUTLINE), egui::StrokeKind::Inside);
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
            marker(painter, p, 2.5, color);
        }
    }
    for p in view.points(from) {
        marker(painter, p, 4.0, LAND_COLOR);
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
    // 経由点の小さな四角で折れ線の継ぎ目も埋める。
    for &uv in &uvs[1..uvs.len().saturating_sub(1)] {
        for p in view.points(uv) {
            marker(painter, p, 2.0, PATH_COLOR);
        }
    }
    for p in view.points(uvs[0]) {
        marker(painter, p, 5.0, START_COLOR);
    }
    if let Some(&last) = uvs.last().filter(|_| uvs.len() > 1) {
        for p in view.points(last) {
            marker(painter, p, 6.0, GOAL_COLOR);
        }
    }
    segs.len()
}
