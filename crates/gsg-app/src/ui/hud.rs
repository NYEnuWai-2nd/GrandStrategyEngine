//! UI Rev3 HUD: 全画面マップの四隅・左中へ隙間ゼロで配置される 5 クラスタ構成 (減算リファインメント)。
//!
//! 1. **左上**: 国旗枠 (`72×72`) + 2 段 (`36 px`): `[物資] [勝利進捗] [部隊] [戦闘]` / `[国名] [交戦チップ] [外交] [履歴]`
//! 2. **左中**: 軍・選択部隊ウィンドウ (`280 px`, `top: 76`)
//! 3. **左下**: 県ウィンドウ (`280 px`, `bottom: 0`、県の事実だけ)
//! 4. **右上**: 時刻・速度クラスタ (`216×72`、2 段)
//! 5. **右下**: ピクトグラム + ラベルのマップモード 4 タイル (`48×44`)
//!
//! 追加で上中央に一時通知トースト (`4 s` / エラー `6 s`) を出す。すべての操作部品は `32×32 px` 以上、
//! タップ / 長押し / ホバーの統一規則 (`widgets::touch`) に従い、ホバーに依存しない。
//! 圧縮レイアウト (`compact = w < 960 || h < 540`) では左上の国旗枠を畳み、左パネルを軍 / 県の排他表示にする。

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Vec2};
use gsg_core::{
    Battle, EdgeKind, Fixed, Labels, MapMode, PathResult, ProvinceId, ProvinceKind, RealmId, ResourceId, UnitId, UnitTypeId, World,
};

use super::breakdown::{BreakdownState, BreakdownTarget};
use super::inspect::InspectPage;
use super::diplomacy_map::MapView;
use super::gfx;
use super::icons::{self, Icon as Picto, PictogramAtlas};
use super::landmarks::{self, LandmarkEntry};
use super::theme::{
    self, EDGE_CANAL as CANAL_COLOR, EDGE_LAND as LAND_COLOR, EDGE_STRAIT as STRAIT_COLOR, HALO, MARKER_OUTLINE,
    PATH_GOAL as GOAL_COLOR, PATH_LINE as PATH_COLOR, PATH_START as START_COLOR,
};
use super::widgets::{self, Glyph, HoiTooltip, TouchKind};
use super::{
    battles, format_fixed1, loc, is_occupied, province_display, province_kind_label, realm_color, realm_display, short_hash,
    suzerain_of, units, UiMode,
};
use crate::camera::Camera2D;
use crate::render::GpuStats;

/// HUD クラスタおよび開発者帯から要求された操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HudAction {
    SetMapMode(MapView),
    /// M7b: 外交マップの凡例の開閉。
    ToggleDiplomacyLegend,
    /// M7b: 外交マップの中心を自国に戻す。
    ResetDiplomacyCenter,
    ToggleConsole,
    Reload,
    ResetCamera,
    TogglePause,
    SetSpeed(u8),
    ToggleAdjacencyOverlay,
    ToggleDevMode,
    ToggleMenu,
    ToggleArmyPanel,
    ToggleDiplomacy,
    /// 上端の「交戦」: 相手が 1 国ならその国、2 国以上なら一覧を開く (開いていれば切り替える)。
    OpenEnemies,
    /// M4b-2: 政策と出来事のポップアップ。
    ToggleDecisions,
    ToggleProjects,
    ToggleLog,
    FocusBattle,
    FocusCapital,
    /// UI Rev4 Step 2: インスペクトカードを固定する (開いているものと同じ入口なら閉じる)。
    Inspect(InspectPage),
    /// UI Rev4 Step 2: 入口にホバーしている (PC では即プレビュー)。
    Hover(InspectPage),
}

// ---------------------------------------------------------------------------
// 状態データ
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct ResourceBar {
    pub id: String,
    pub label: String,
    pub stockpile: String,
    /// `+14.0` (日次収支の数値)。
    pub income: String,
    pub recruit_cost: String,
    /// M5a: 修正値のあるシナリオか (あれば収入のセルをタップして内訳カードを開ける)。
    pub breakdown: bool,
    /// M4d: 既定以外の資源 (名前・備蓄・`+日収`)。資源が 1 つなら空。
    pub extras: Vec<ExtraResource>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExtraResource {
    pub id: String,
    pub resource: ResourceId,
    pub label: String,
    pub stockpile: String,
    pub income: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LandBar {
    /// シナリオの `labels.province` (`県` / `州` など)。
    pub province_label: String,
    /// 支配県数 / 全県数 (`22/47`)。
    pub counts: String,
    /// `46.8%`。
    pub ratio: String,
    pub target: Option<String>,
    pub progress: Option<f32>,
    pub days_left: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerBar {
    pub realm: RealmId,
    pub tag: String,
    pub name: String,
    pub color: Color32,
    pub resource: Option<ResourceBar>,
    pub land: LandBar,
    pub unit_count: usize,
    pub battle_count: usize,
    pub avg_strength_pct: u8,
    pub enemies: Vec<EnemyFlag>,
}

/// 交戦中の相手 1 国 (上端の国旗と、ツールチップの名前)。
#[derive(Clone, Debug, PartialEq)]
pub struct EnemyFlag {
    pub realm: RealmId,
    pub tag: String,
    pub name: String,
    pub color: Color32,
}

#[derive(Clone, Debug)]
pub struct DevBar {
    pub console_open: bool,
    pub show_adjacency: bool,
    pub zoom: f32,
    pub stats: GpuStats,
    pub state_hash: Option<u64>,
}

/// HUD 全体の上部・コーナー表示状態 (`TopBarState` 名をテスト互換のため維持)。
pub struct TopBarState {
    pub player: Option<PlayerBar>,
    pub no_player_label: String,
    pub datetime_text: String,
    pub paused: bool,
    pub speed: u8,
    pub menu_open: bool,
    pub mode: UiMode,
    pub dev: DevBar,
    pub army_visible: bool,
    pub diplomacy_open: bool,
    /// M4b-2: 政策ポップアップを開いているか。
    pub decisions_open: bool,
    /// M4b-2: `events.json` があるシナリオなら自陣営の決めていない出来事の数 (無ければ `None` でボタンを出さない)。
    pub decisions: Option<usize>,
    /// M7d-1: 日数のかかる仕事の定義があるシナリオなら (画面に出す名前, 進行中の数)。無ければ `None` でボタンを出さない。
    pub projects: Option<(String, usize)>,
    pub projects_open: bool,
    pub log_open: bool,
    pub total_battles: usize,
    /// 圧縮レイアウト (`w < 960 || h < 540`)。
    pub compact: bool,
    /// M5a: 開いている修正値の内訳カード (収入のセルの押下表示に使う)。
    pub breakdown: Option<BreakdownState>,
}

pub struct MapStripState {
    pub map_mode: MapView,
    pub labels: Labels,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub stamp: String,
    pub text: String,
    pub error: bool,
    pub tick: u64,
    pub minor: bool,
}

pub const LOG_HISTORY_ROWS: usize = 10;

pub fn tl_flag_id() -> egui::Id {
    egui::Id::unique("gsg_tl_flag")
}

pub fn tl_row1_id() -> egui::Id {
    egui::Id::unique("gsg_tl_row1")
}

pub fn tl_row2_id() -> egui::Id {
    egui::Id::unique("gsg_tl_row2")
}

pub fn tr_row1_id() -> egui::Id {
    egui::Id::unique("gsg_tr_row1")
}

pub fn tr_row2_id() -> egui::Id {
    egui::Id::unique("gsg_tr_row2")
}

pub fn army_panel_id() -> egui::Id {
    egui::Id::unique("gsg_army_panel")
}

pub fn province_panel_id() -> egui::Id {
    egui::Id::unique("gsg_province_panel")
}

pub fn map_mode_strip_id() -> egui::Id {
    egui::Id::unique("gsg_map_mode_strip")
}

pub fn log_popup_id() -> egui::Id {
    egui::Id::unique("gsg_log_history")
}

pub fn diplomacy_popup_id() -> egui::Id {
    egui::Id::unique("gsg_diplomacy_popup")
}

pub fn dev_strip_id() -> egui::Id {
    egui::Id::unique("gsg_dev_strip")
}

pub fn toast_id() -> egui::Id {
    egui::Id::unique("gsg_toast")
}

/// 追加資源 (`res.extras`) のピクトグラム。操作 UI のアイコンは単色ピクトグラムのみで、
/// シナリオの色付き PNG (`gfx/icons/res_*.png`) では置き換えない。主資源 (物資) は常に [`Picto::Supply`]。
fn extra_resource_picto(res_id: &str) -> Picto {
    match res_id {
        "iron" => Picto::Iron,
        _ => Picto::Supply,
    }
}

/// 兵科 ID に対応するピクトグラム (編成ボタンなど。`gfx/icons/unit_*.png` では置き換えない)。
fn unit_type_picto(ut_id: &str) -> Picto {
    match ut_id {
        "cavalry" => Picto::Cavalry,
        "artillery" => Picto::Artillery,
        _ => Picto::Helmet,
    }
}

/// 恒常 HUD の Area ID 一覧 (重なり検査用。トースト・ポップアップ・モーダルは含まない)。
#[cfg(test)]
pub fn persistent_area_ids() -> [(&'static str, egui::Id); 8] {
    [
        ("tl_flag", tl_flag_id()),
        ("tl_row1", tl_row1_id()),
        ("tl_row2", tl_row2_id()),
        ("tr_row1", tr_row1_id()),
        ("tr_row2", tr_row2_id()),
        ("army_panel", army_panel_id()),
        ("province_panel", province_panel_id()),
        ("map_mode_strip", map_mode_strip_id()),
    ]
}

/// 恒常クラスタ共通: 隙間ゼロ (スマホ安全領域分だけ内側) に張り付く `Area` (`Order::Middle`)。
fn hud_area(ctx: &egui::Context, id: egui::Id, anchor: egui::Align2, offset: Vec2) -> egui::Area {
    egui::Area::new(id)
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Middle)
        .anchor(anchor, offset + theme::safe_insets(ctx).offset_for(anchor))
}

/// 行クラスタの枠: 外枠 `2 px` + 内寸 `32 px` = `36 px`。
fn row_frame() -> egui::Frame {
    widgets::bw_panel_frame().inner_margin(egui::Margin::ZERO)
}

// ---------------------------------------------------------------------------
// 1. 左上: 階段状コマンドクラスタ
// ---------------------------------------------------------------------------

/// セル内に並べる 1 区間の文字。
struct Seg {
    text: String,
    font: egui::FontId,
    color: Color32,
}

impl Seg {
    fn new(text: impl Into<String>, font: egui::FontId, color: Color32) -> Self {
        Self { text: text.into(), font, color }
    }
}

/// 行クラスタ内の 1 セル (隙間なしの帯状セグメント。右端に 1 px の区切り線)。
struct StatusCell {
    glyph: Option<(Glyph, Color32)>,
    /// 国旗の並び (アイコンと文字の間)。旗の画像が無い国には名前を添える。
    flags: Vec<(EnemyFlag, bool)>,
    segs: Vec<Seg>,
    active: bool,
    danger: bool,
    /// 達成率バー (`0.0..=1.0`)。`Some` のとき下端 `3 px` に描く。
    bar: Option<f32>,
    kind: TouchKind,
    tip: HoiTooltip,
    /// 幅を固定する (`None` なら内容から `4 px` 刻みで決める)。
    fixed_w: Option<f32>,
    divider: bool,
}

impl StatusCell {
    fn new(kind: TouchKind, tip: HoiTooltip) -> Self {
        Self {
            glyph: None,
            flags: Vec::new(),
            segs: Vec::new(),
            active: false,
            danger: false,
            bar: None,
            kind,
            tip,
            fixed_w: None,
            divider: true,
        }
    }
    fn glyph(mut self, g: Glyph, tint: Color32) -> Self {
        self.glyph = Some((g, tint));
        self
    }
    fn seg(mut self, s: Seg) -> Self {
        self.segs.push(s);
        self
    }
}

fn cell_content_width(painter: &egui::Painter, c: &StatusCell) -> f32 {
    let mut w = 2.0 * theme::SPACE_SM;
    if c.glyph.is_some() {
        w += widgets::GLYPH_PX + theme::SPACE_XS;
    }
    for (i, (f, has_image)) in c.flags.iter().enumerate() {
        if i > 0 {
            w += theme::SPACE_XS;
        }
        w += CELL_FLAG.x;
        if !has_image {
            w += theme::SPACE_XS + flag_name(painter, f).size().x;
        }
    }
    if !c.flags.is_empty() && !c.segs.is_empty() {
        w += theme::SPACE_XS;
    }
    for (i, s) in c.segs.iter().enumerate() {
        if i > 0 {
            w += theme::SPACE_XS;
        }
        w += widgets::text_width(painter, &s.text, &s.font);
    }
    w
}

/// セルの幅 (`4 px` 刻み)。
fn cell_width(painter: &egui::Painter, c: &StatusCell) -> f32 {
    c.fixed_w.unwrap_or_else(|| widgets::ceil4(cell_content_width(painter, c)).max(theme::MIN_TOUCH))
}

/// セルの中の国旗の大きさ。
const CELL_FLAG: Vec2 = Vec2::new(24.0, 16.0);
/// 旗の画像が無い国に添える名前の、最大の幅。
const FLAG_NAME_MAX: f32 = 64.0;
/// 上端の「交戦」に並べる国旗の数 (残りは `+N`)。
const MAX_ENEMY_FLAGS: usize = 3;

fn flag_name(painter: &egui::Painter, f: &EnemyFlag) -> std::sync::Arc<egui::Galley> {
    widgets::layout_truncated(painter, &f.name, &theme::small(), theme::DANGER, FLAG_NAME_MAX)
}

/// 行クラスタ内のセルを配置して描く。タップ (`Action`) されたら `true`。
fn cell_rect_id(salt: &str) -> egui::Id {
    egui::Id::unique(("gsg_hud_cell_rect", salt))
}

/// 直近 (このフレームか直前のフレーム) に描いた左上 HUD のセル (`tl_supply`・`tl_units`・`tl_dip` など) の矩形。
/// しばらく描いていなければ `None` (M5c の操作ガイドが枠を重ねる位置に使う)。
pub fn hud_cell_rect(ctx: &egui::Context, salt: &str) -> Option<Rect> {
    let frame = ctx.cumulative_frame_nr();
    ctx.data(|d| d.get_temp::<(u64, Rect)>(cell_rect_id(salt)))
        .filter(|(f, _)| f + 1 >= frame)
        .map(|(_, r)| r)
}

fn status_cell(ui: &mut egui::Ui, atlas: &PictogramAtlas, salt: &str, c: StatusCell) -> bool {
    status_cell_touch(ui, atlas, salt, c).fired
}

/// [`status_cell`] の、ホバーなども返す版 (インスペクトカードの入口が使う)。
fn status_cell_touch(ui: &mut egui::Ui, atlas: &PictogramAtlas, salt: &str, c: StatusCell) -> widgets::Touch {
    let w = cell_width(ui.painter(), &c);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, theme::MIN_TOUCH), Sense::hover());
    let r = widgets::snap_rect(rect);
    let frame = ui.ctx().cumulative_frame_nr();
    ui.ctx().data_mut(|d| d.insert_temp(cell_rect_id(salt), (frame, r)));
    let t = widgets::touch(ui, r, salt, c.tip.clone(), c.kind);
    let look = widgets::cell_look(c.active, c.danger, t.hovered || t.pressed);
    let painter = ui.painter();
    painter.rect_filled(r, CornerRadius::ZERO, look.fill);
    if c.danger || ((t.hovered || t.pressed) && !c.active) {
        painter.rect_stroke(r, CornerRadius::ZERO, look.stroke, StrokeKind::Inside);
    }
    if c.divider {
        painter.line_segment(
            [Pos2::new(r.right() - 0.5, r.top()), Pos2::new(r.right() - 0.5, r.bottom())],
            theme::DIVIDER_STROKE,
        );
    }
    let mut x = r.left() + theme::SPACE_SM;
    if let Some((g, tint)) = c.glyph {
        let ic = Rect::from_center_size(
            Pos2::new(x + widgets::GLYPH_PX * 0.5, r.center().y),
            Vec2::splat(widgets::GLYPH_PX),
        );
        let tint = if c.active { look.fg } else { tint };
        widgets::paint_glyph(painter, atlas, g, ic, tint);
        x += widgets::GLYPH_PX + theme::SPACE_XS;
    }
    let text_rect = if c.bar.is_some() {
        Rect::from_min_max(r.min, Pos2::new(r.right(), r.bottom() - 4.0))
    } else {
        r
    };
    if !c.flags.is_empty() {
        let gfx = gfx::current(ui.ctx());
        for (f, has_image) in &c.flags {
            let flag = Rect::from_min_size(Pos2::new(x, r.center().y - CELL_FLAG.y * 0.5), CELL_FLAG);
            widgets::paint_realm_flag_tex(painter, widgets::snap_rect(flag), f.color, f.realm.0, gfx.flag(&f.tag));
            x += CELL_FLAG.x + theme::SPACE_XS;
            if !has_image {
                let g = flag_name(painter, f);
                let w = g.size().x;
                painter.galley(widgets::snap_pos(Pos2::new(x, r.center().y - g.size().y * 0.5)), g, theme::DANGER);
                x += w + theme::SPACE_XS;
            }
        }
    }
    for (i, s) in c.segs.iter().enumerate() {
        if i > 0 {
            x += theme::SPACE_XS;
        }
        let color = if c.active { look.fg } else { s.color };
        x += widgets::paint_text_left(painter, text_rect, x, &s.text, &s.font, color);
    }
    if let Some(progress) = c.bar {
        let track = Rect::from_min_max(
            Pos2::new(r.left() + 1.0, r.bottom() - 4.0),
            Pos2::new(r.right() - 1.0, r.bottom() - 1.0),
        );
        painter.rect_filled(track, CornerRadius::ZERO, theme::SURFACE_BG);
        let fill_w = widgets::snap(track.width() * progress.clamp(0.0, 1.0));
        painter.rect_filled(
            Rect::from_min_size(track.min, Vec2::new(fill_w, track.height())),
            CornerRadius::ZERO,
            theme::HEADER_BG,
        );
        painter.line_segment(
            [Pos2::new(track.left(), track.top() - 0.5), Pos2::new(track.right(), track.top() - 0.5)],
            theme::DIVIDER_STROKE,
        );
    }
    t
}

/// 入口のタッチの結果をアクションにする (タップ = 固定、ホバー = プレビュー)。
fn push_inspect(actions: &mut Vec<HudAction>, t: &widgets::Touch, page: InspectPage) {
    if t.fired {
        actions.push(HudAction::Inspect(page));
    } else if t.hovered && !t.pressed {
        actions.push(HudAction::Hover(page));
    }
}

/// 名前を並べるときの区切り (`・` / `, `)。
fn list_sep() -> String {
    loc::t("hud.list_sep", "・")
}

fn enemy_names(enemies: &[EnemyFlag]) -> String {
    enemies.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(&list_sep())
}

/// 「交戦」のセル: 剣と、相手の国旗を `shown` 国まで。残りは `+N`。全部の名前はツールチップに出す。
fn enemy_cell(gfx: &gfx::ScenarioGfx, enemies: &[EnemyFlag], shown: usize) -> StatusCell {
    let names = enemy_names(enemies);
    let tip = HoiTooltip::new(loc::t("hud.tip.enemies_title", "交戦中の陣営"))
        .icon(Picto::Swords, theme::DANGER)
        .summary(names, theme::DANGER)
        .line(loc::t("hud.tip.enemies_line", "現在戦争状態にある陣営です（「外交 → 相手の国」から講和できます）"))
        .hint(loc::t("hud.tip.open_diplomacy", "タップで相手の国を開く（2 国以上は一覧）"));
    let mut cell = StatusCell::new(TouchKind::Action, tip).glyph(Glyph::Picto(Picto::Swords), theme::DANGER);
    cell.danger = true;
    cell.flags = enemies.iter().take(shown).map(|e| (e.clone(), gfx.flag(&e.tag).is_some())).collect();
    let rest = enemies.len().saturating_sub(shown);
    if rest > 0 {
        cell = cell.seg(Seg::new(format!("+{rest}"), theme::mono_small(), theme::DANGER));
    }
    cell
}

/// 仕事の窓を開くセル。`narrow` ならアイコンと進行中の数だけ。
fn projects_cell(title: &str, running: usize, open: bool, narrow: bool) -> StatusCell {
    let tip = HoiTooltip::new(title.to_string())
        .icon(Picto::Progress, theme::TEXT_PRIMARY)
        .summary(loc::tf("projects.tip_running", "進行中 {n} 件", &[("n", &running.to_string())]), theme::TEXT_PRIMARY)
        .hint(loc::t("hud.tip.toggle_list", "タップで一覧を開閉"));
    let mut cell = StatusCell::new(TouchKind::Action, tip).glyph(Glyph::Picto(Picto::Progress), theme::TEXT_PRIMARY);
    let label = match (narrow, running) {
        (true, 0) => String::new(),
        (true, n) => n.to_string(),
        (false, 0) => title.to_string(),
        (false, n) => format!("{title} {n}"),
    };
    if !label.is_empty() {
        cell = cell.seg(Seg::new(label, theme::body(), theme::TEXT_PRIMARY));
    }
    cell.active = open;
    cell
}

/// 左上の 2 段目が使える右端 (直前のフレームの右上の段の左端。まだ無ければ画面の端)。
fn row2_right_limit(ctx: &egui::Context) -> f32 {
    ctx.memory(|m| m.area_rect(tr_row2_id()))
        .map_or_else(|| ctx.content_rect().right() - theme::safe_insets(ctx).right, |r| r.left())
}

/// 左上クラスタを描く (`Flag` / `Row1` / `Row2`。戦闘アラートは Row1 の `[戦闘 N]` に統合)。
pub fn top_left_cluster(ctx: &egui::Context, state: &TopBarState) -> Vec<HudAction> {
    let mut actions = Vec::new();
    let atlas = icons::atlas(ctx);
    let gfx = gfx::current(ctx);
    let active_battles = state.player.as_ref().map_or(state.total_battles, |p| p.battle_count);
    let compact = state.compact;
    let left = if compact { theme::TL_ROW_LEFT_COMPACT } else { theme::TL_ROW_LEFT };
    let body = theme::mono();
    let small_mono = theme::mono_small();

    // Row 2: 国名 + 交戦チップ + [外交] [履歴]
    hud_area(ctx, tl_row2_id(), egui::Align2::LEFT_TOP, egui::vec2(left, theme::TL_ROW2_TOP)).show(ctx, |ui| {
        row_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.set_height(theme::MIN_TOUCH);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let realm_name = state.player.as_ref().map_or(state.no_player_label.as_str(), |p| p.name.as_str());
                let name_tip = match &state.player {
                    Some(p) => {
                        let mut t = HoiTooltip::new(&p.name)
                            .icon(Picto::Crown, theme::TEXT_PRIMARY)
                            .summary(
                                loc::tf("hud.tip.realm_summary", "支配 {counts} ({ratio}) / {units} 部隊", &[("counts", &p.land.counts), ("ratio", &p.land.ratio), ("units", &p.unit_count.to_string())]),
                                theme::TEXT_PRIMARY,
                            );
                        if !p.enemies.is_empty() {
                            t = t.colored(loc::tf("hud.tip.at_war_with", "交戦中: {enemies}", &[("enemies", &enemy_names(&p.enemies))]), theme::DANGER);
                        }
                        t.line(loc::t("hud.tip.you_control", "現在操作している陣営です"))
                    }
                    None => HoiTooltip::new(realm_name).line(loc::t("hud.tip.no_realm", "現在操作中の陣営はありません")),
                };
                if compact {
                    // 旗枠を畳んだぶん、国旗または色見本を国名の左へ移す。
                    let player_flag = state.player.as_ref().and_then(|p| gfx.flag(&p.tag));
                    let box_w = if player_flag.is_some() { 28.0 } else { theme::SPACE_LG };
                    let (sw_rect, _) = ui.allocate_exact_size(Vec2::new(box_w, theme::MIN_TOUCH), Sense::hover());
                    let color = state.player.as_ref().map_or(theme::TEXT_SECONDARY, |p| p.color);
                    let rid = state.player.as_ref().map_or(0, |p| p.realm.0);
                    let sw = if player_flag.is_some() {
                        Rect::from_center_size(sw_rect.center(), Vec2::new(24.0, 16.0))
                    } else {
                        Rect::from_center_size(sw_rect.center(), Vec2::splat(theme::SPACE_MD))
                    };
                    widgets::paint_realm_flag_tex(ui.painter(), sw, color, rid, player_flag);
                }
                let mut cells = vec![(
                    "tl_name",
                    StatusCell::new(TouchKind::Reference, name_tip).seg(Seg::new(realm_name, theme::body(), theme::TEXT_PRIMARY)),
                    None,
                )];
                let enemies = state.player.as_ref().map_or(&[][..], |p| &p.enemies);
                if !enemies.is_empty() {
                    cells.push(("tl_enemy", enemy_cell(&gfx, enemies, MAX_ENEMY_FLAGS), Some(HudAction::OpenEnemies)));
                }
                let mut dip = StatusCell::new(
                    TouchKind::Action,
                    HoiTooltip::new(loc::t("hud.tip.dip_title", "外交・勢力一覧"))
                        .icon(Picto::Globe, theme::TEXT_PRIMARY)
                        .line(loc::t("hud.tip.dip_line", "国を選んで、外交関係の確認と講和・宣戦布告を行います"))
                        .hint(loc::t("hud.tip.toggle_list", "タップで一覧を開閉")),
                )
                .glyph(Glyph::Picto(Picto::Globe), theme::TEXT_PRIMARY)
                .seg(Seg::new(loc::t("hud.btn.diplomacy", "外交"), theme::body(), theme::TEXT_PRIMARY));
                dip.active = state.diplomacy_open;
                cells.push(("tl_dip", dip, Some(HudAction::ToggleDiplomacy)));
                if let Some(waiting) = state.decisions {
                    let mut tip = HoiTooltip::new(loc::t("decisions.title", "政策と出来事"))
                        .icon(Picto::Policy, theme::TEXT_PRIMARY)
                        .line(loc::t("hud.tip.decisions_line", "政策 (決定) の実行と、決めていない出来事の確認を行います"))
                        .hint(loc::t("hud.tip.toggle_list", "タップで一覧を開閉"));
                    if waiting > 0 {
                        tip = tip.summary(loc::tf("hud.tip.pending_events", "決めていない出来事 {n} 件", &[("n", &waiting.to_string())]), theme::DANGER);
                    }
                    let label = if waiting > 0 { loc::tf("hud.btn.decisions_n", "政策 ({n})", &[("n", &waiting.to_string())]) } else { loc::t("hud.btn.decisions", "政策") };
                    let color = if waiting > 0 { theme::DANGER } else { theme::TEXT_PRIMARY };
                    let mut cell = StatusCell::new(TouchKind::Action, tip)
                        .glyph(Glyph::Picto(Picto::Policy), color)
                        .seg(Seg::new(label, theme::body(), color));
                    cell.active = state.decisions_open;
                    cell.danger = waiting > 0;
                    cells.push(("tl_decisions", cell, Some(HudAction::ToggleDecisions)));
                }
                if let Some((title, running)) = &state.projects {
                    cells.push(("tl_projects", projects_cell(title, *running, state.projects_open, false), Some(HudAction::ToggleProjects)));
                }
                let mut log = StatusCell::new(
                    TouchKind::Action,
                    HoiTooltip::new(loc::t("hud.tip.log_title", "出来事の履歴"))
                        .icon(Picto::Ledger, theme::TEXT_PRIMARY)
                        .line(loc::t("hud.tip.log_line", "戦闘の開始・決着や編成などの最近の出来事一覧を開閉します"))
                        .hint(loc::t("hud.tip.toggle_log", "タップで履歴を開閉")),
                )
                .glyph(Glyph::Picto(Picto::Ledger), theme::TEXT_PRIMARY)
                .seg(Seg::new(loc::t("hud.btn.log", "履歴"), theme::body(), theme::TEXT_PRIMARY));
                log.active = state.log_open;
                log.divider = false;
                cells.push(("tl_log", log, Some(HudAction::ToggleLog)));

                // 右上の段に届くときは、仕事のセルをアイコンと数だけにし、それでも足りなければ国旗、自国の名前の順に減らす。
                let room = row2_right_limit(ctx) - ui.cursor().left() - theme::PANEL_BORDER_WIDTH;
                let fits = |cells: &[(&str, StatusCell, Option<HudAction>)]| {
                    cells.iter().map(|(_, c, _)| cell_width(ui.painter(), c)).sum::<f32>() <= room
                };
                if !fits(&cells) {
                    if let (Some((title, running)), Some(c)) = (&state.projects, cells.iter_mut().find(|c| c.0 == "tl_projects")) {
                        c.1 = projects_cell(title, *running, state.projects_open, true);
                    }
                }
                for shown in (1..MAX_ENEMY_FLAGS.min(enemies.len())).rev() {
                    if fits(&cells) {
                        break;
                    }
                    if let Some(c) = cells.iter_mut().find(|c| c.0 == "tl_enemy") {
                        c.1 = enemy_cell(&gfx, enemies, shown);
                    }
                }
                // 最後の手段: 自国の名前を省略する (全部の名前はツールチップに出る)。
                let mut name = realm_name.to_string();
                while !fits(&cells) && name.pop().is_some() {
                    cells[0].1.segs[0].text = format!("{}…", name.trim_end());
                }
                for (salt, cell, action) in cells {
                    if status_cell(ui, &atlas, salt, cell) {
                        actions.extend(action);
                    }
                }
            });
        });
    });

    // Row 1: 物資 / 勝利進捗 / 部隊 / 戦闘
    hud_area(ctx, tl_row1_id(), egui::Align2::LEFT_TOP, egui::vec2(left, theme::TL_ROW1_TOP)).show(ctx, |ui| {
        row_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.set_height(theme::MIN_TOUCH);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                if let Some(p) = &state.player {
                    if let Some(res) = &p.resource {
                        let mut tip = HoiTooltip::new(&res.label)
                            .icon(Picto::Supply, theme::POSITIVE)
                            .summary(loc::tf("hud.tip.stock_income", "現在 {stock}（{income}/日）", &[("stock", &res.stockpile), ("income", &res.income)]), theme::POSITIVE)
                            .line(loc::t("hud.tip.income_line", "支配中の陸地プロヴィンスから毎日収入を得ます"))
                            .note(loc::tf("hud.tip.recruit_cost", "部隊編成 1 部隊あたり {cost} を消費します", &[("cost", &res.recruit_cost)]));
                        let income = BreakdownState::new(BreakdownTarget::income(p.realm, ResourceId::MAIN));
                        let kind = if res.breakdown {
                            tip = tip.hint(loc::t("hud.tip.open_income_breakdown", "タップで収入・編成費などの内訳を開く"));
                            TouchKind::Inspect
                        } else {
                            TouchKind::Reference
                        };
                        let mut cell = StatusCell::new(kind, tip)
                            .glyph(Glyph::Picto(Picto::Supply), theme::POSITIVE)
                            .seg(Seg::new(&res.stockpile, body.clone(), theme::TEXT_PRIMARY))
                            .seg(Seg::new(&res.income, small_mono.clone(), theme::POSITIVE));
                        cell.active = res.breakdown && state.breakdown.is_some_and(|b| b.target == income.target);
                        let t = status_cell_touch(ui, &atlas, "tl_supply", cell);
                        if res.breakdown {
                            push_inspect(&mut actions, &t, InspectPage::Breakdown(income));
                        }
                        for (i, ex) in res.extras.iter().enumerate() {
                            let picto = extra_resource_picto(&ex.id);
                            let mut tip = HoiTooltip::new(&ex.label)
                                .icon(picto, theme::TEXT_SECONDARY)
                                .summary(loc::tf("hud.tip.stock_income", "現在 {stock}（{income}/日）", &[("stock", &ex.stockpile), ("income", &ex.income)]), theme::POSITIVE)
                                .line(loc::t("hud.tip.extra_line", "部隊の種類によっては編成と補充にこの資源も使います"));
                            let ex_income = BreakdownState::new(BreakdownTarget::income(p.realm, ex.resource));
                            let kind = if res.breakdown {
                                tip = tip.hint(loc::t("hud.tip.open_income", "タップで収入の内訳を開く"));
                                TouchKind::Inspect
                            } else {
                                TouchKind::Reference
                            };
                            let mut cell = StatusCell::new(kind, tip)
                                .glyph(Glyph::Picto(picto), theme::TEXT_SECONDARY)
                                .seg(Seg::new(&ex.label, small_mono.clone(), theme::TEXT_SECONDARY))
                                .seg(Seg::new(&ex.stockpile, body.clone(), theme::TEXT_PRIMARY))
                                .seg(Seg::new(&ex.income, small_mono.clone(), theme::POSITIVE));
                            cell.active = res.breakdown && state.breakdown.is_some_and(|b| b.target == ex_income.target);
                            let t = status_cell_touch(ui, &atlas, &format!("tl_res_{i}"), cell);
                            if res.breakdown {
                                push_inspect(&mut actions, &t, InspectPage::Breakdown(ex_income));
                            }
                        }
                    }
                    // 勝利進捗セル (勝利条件があれば `29.7%/70%` + 残日数、なければ県数のフォールバック)
                    match &p.land.target {
                        Some(target) => {
                            let mut tip = HoiTooltip::new(loc::t("hud.tip.victory_title", "勝利条件"))
                                .icon(Picto::Crown, theme::TEXT_PRIMARY)
                                .summary(loc::tf("hud.tip.victory_summary", "支配率 {ratio} / 目標 {target}", &[("ratio", &p.land.ratio), ("target", target)]), theme::TEXT_PRIMARY)
                                .line(loc::tf("hud.tip.victory_line", "支配 {counts} {pl}（占領中の{pl}を含む）", &[("counts", &p.land.counts), ("pl", &p.land.province_label)]))
                                .note(loc::t("hud.tip.victory_note", "支配率が勝利条件に達すると勝利になります"));
                            if let Some(d) = p.land.days_left {
                                tip = tip.colored(loc::tf("hud.tip.days_left", "期限まで残り {d} 日", &[("d", &d.to_string())]), theme::TEXT_PRIMARY);
                            }
                            let mut cell = StatusCell::new(TouchKind::Reference, tip)
                                .glyph(Glyph::Picto(Picto::Crown), theme::TEXT_PRIMARY)
                                .seg(Seg::new(format!("{}/{target}", p.land.ratio), body.clone(), theme::TEXT_PRIMARY));
                            if let (false, Some(d)) = (compact, p.land.days_left) {
                                cell = cell.seg(Seg::new(loc::tf("hud.cell.days_left", "残{d}日", &[("d", &d.to_string())]), theme::small(), theme::TEXT_SECONDARY));
                            }
                            cell.bar = Some(p.land.progress.unwrap_or(0.0));
                            status_cell(ui, &atlas, "tl_victory", cell);
                        }
                        None => {
                            let pl = &p.land.province_label;
                            let tip = HoiTooltip::new(loc::tf("hud.tip.land_title", "支配{pl}数", &[("pl", pl)]))
                                .icon(Picto::Flag, theme::TEXT_PRIMARY)
                                .summary(loc::tf("hud.tip.land_summary", "{counts}（{ratio}）", &[("counts", &p.land.counts), ("ratio", &p.land.ratio)]), theme::TEXT_PRIMARY)
                                .line(loc::tf("hud.tip.land_line", "現在実効支配している陸地の{pl}数です", &[("pl", pl)]))
                                .note(loc::tf("hud.tip.land_note", "占領中の{pl}も支配数に含まれます", &[("pl", pl)]));
                            status_cell(
                                ui,
                                &atlas,
                                "tl_land",
                                StatusCell::new(TouchKind::Reference, tip)
                                    .glyph(Glyph::Picto(Picto::Flag), theme::TEXT_PRIMARY)
                                    .seg(Seg::new(
                                        format!("{} ({})", p.land.counts, p.land.ratio),
                                        body.clone(),
                                        theme::TEXT_PRIMARY,
                                    )),
                            );
                        }
                    }
                    let unit_label = if compact { p.unit_count.to_string() } else { loc::tf("hud.cell.units", "部隊 {n}", &[("n", &p.unit_count.to_string())]) };
                    let mut units_cell = StatusCell::new(
                        TouchKind::Action,
                        HoiTooltip::new(loc::t("hud.tip.units_title", "自軍の部隊"))
                            .icon(Picto::Helmet, theme::TEXT_PRIMARY)
                            .summary(
                                loc::tf("hud.tip.units_summary", "{n} 部隊（平均兵力 {pct}%）", &[("n", &p.unit_count.to_string()), ("pct", &p.avg_strength_pct.to_string())]),
                                theme::TEXT_PRIMARY,
                            )
                            .line(super::loc::t("hud.units.line", "現在展開している自陣営の部隊数です"))
                            .hint(loc::t("hud.tip.toggle_army", "タップで左の部隊一覧を開閉")),
                    )
                    .glyph(Glyph::Picto(Picto::Helmet), theme::TEXT_PRIMARY)
                    .seg(Seg::new(unit_label, theme::body(), theme::TEXT_PRIMARY));
                    units_cell.active = state.army_visible;
                    if status_cell(ui, &atlas, "tl_units", units_cell) {
                        actions.push(HudAction::ToggleArmyPanel);
                    }
                }
                let b_col = if active_battles > 0 { theme::DANGER } else { theme::TEXT_PRIMARY };
                let mut b_tip = HoiTooltip::new(loc::t("hud.tip.battles_title", "進行中の戦闘"))
                    .icon(Picto::Swords, b_col)
                    .summary(loc::tf("hud.tip.battles_summary", "{n} 件", &[("n", &active_battles.to_string())]), b_col)
                    .line(loc::t("hud.tip.battles_line", "自軍が攻撃または防御している戦場の件数です"));
                if let Some(p) = &state.player {
                    if !p.enemies.is_empty() {
                        b_tip = b_tip.colored(loc::tf("hud.tip.at_war_with_n", "交戦中の陣営: {enemies}", &[("enemies", &enemy_names(&p.enemies))]), theme::DANGER);
                    }
                }
                let kind = if active_battles > 0 {
                    b_tip = b_tip.hint(loc::t("hud.tip.focus_battle", "タップで戦場へカメラ移動"));
                    TouchKind::Action
                } else {
                    TouchKind::Reference
                };
                let b_label = if compact { active_battles.to_string() } else { loc::tf("hud.cell.battles", "戦闘 {n}", &[("n", &active_battles.to_string())]) };
                let mut b_cell = StatusCell::new(kind, b_tip)
                    .glyph(Glyph::Picto(Picto::Swords), b_col)
                    .seg(Seg::new(b_label, theme::body(), b_col));
                b_cell.danger = active_battles > 0;
                b_cell.divider = false;
                if status_cell(ui, &atlas, "tl_battles", b_cell) {
                    actions.push(HudAction::FocusBattle);
                }
            });
        });
    });

    // 国旗枠 (72×72。圧縮レイアウトでは出さない)
    if !compact {
        hud_area(ctx, tl_flag_id(), egui::Align2::LEFT_TOP, egui::vec2(0.0, 0.0)).show(ctx, |ui| {
            widgets::bw_panel_frame().inner_margin(egui::Margin::same(2)).show(ui, |ui| {
                let size = theme::FLAG_BOX - 8.0;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
                let (color, rid, tip) = match &state.player {
                    Some(p) => (
                        p.color,
                        p.realm.0,
                        HoiTooltip::new(&p.name)
                            .icon(Picto::Crown, theme::TEXT_PRIMARY)
                            .summary(loc::tf("hud.tip.flag_summary", "支配 {counts} ({ratio})", &[("counts", &p.land.counts), ("ratio", &p.land.ratio)]), theme::TEXT_PRIMARY)
                            .line(loc::t("hud.tip.you_playing", "現在操作中の陣営です"))
                            .hint(loc::t("hud.tip.focus_base", "タップで自軍の拠点へカメラ移動")),
                    ),
                    None => (
                        theme::TEXT_SECONDARY,
                        0,
                        HoiTooltip::new(loc::t("hud.tip.spectating_title", "観戦中")).line(loc::t("hud.tip.spectating_line", "全陣営を AI が操作しています")),
                    ),
                };
                let flag = state.player.as_ref().and_then(|p| gfx.flag(&p.tag));
                widgets::paint_realm_flag_tex(ui.painter(), rect, color, rid, flag);
                if widgets::touch(ui, rect, "tl_flag", tip, TouchKind::Action).fired {
                    actions.push(HudAction::FocusCapital);
                }
            });
        });
    }

    actions
}

// ---------------------------------------------------------------------------
// 4. 右上: 時刻・速度クラスタ (216×72)
// ---------------------------------------------------------------------------

pub fn top_right_cluster(ctx: &egui::Context, state: &TopBarState) -> Vec<HudAction> {
    let mut actions = Vec::new();
    let inner_w = theme::TR_W - 2.0 * theme::PANEL_BORDER_WIDTH;

    // Row 2: [再生 / 一時停止] + 速度 1..5
    hud_area(ctx, tr_row2_id(), egui::Align2::RIGHT_TOP, egui::vec2(0.0, theme::TR_ROW2_TOP)).show(ctx, |ui| {
        row_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.set_width(inner_w);
            ui.set_height(theme::MIN_TOUCH);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let pause_title = if state.paused {
                    loc::t("hud.tip.play", "再生する")
                } else {
                    loc::t("hud.tip.pause", "一時停止する")
                };
                let pause_sum = if state.paused {
                    loc::t("hud.tip.now_paused", "現在: 一時停止中")
                } else {
                    loc::tf("hud.tip.now_playing", "現在: 進行中（速度 {speed}）", &[("speed", &state.speed.to_string())])
                };
                let pause_w = inner_w - 5.0 * theme::SPEED_BTN;
                let (rect, _) = ui.allocate_exact_size(Vec2::new(pause_w, theme::MIN_TOUCH), Sense::hover());
                let r = widgets::snap_rect(rect);
                let tip = HoiTooltip::new(pause_title)
                    .summary(pause_sum, theme::TEXT_PRIMARY)
                    .line(loc::t("hud.tip.pause_line", "ゲーム内時間の進行と停止を切り替えます"))
                    .hint(loc::t("hud.tip.shortcut_space", "ショートカット: Space"));
                let t = widgets::touch(ui, r, "tr_pause", tip, TouchKind::Action);
                let playing = !state.paused;
                // 再生ボタンは再生中だけ黒反転 (一時停止中は白地 + ▶ で「押すと再生」を示す)。
                let look = widgets::speed_cell_look(playing, t.hovered || t.pressed, false);
                ui.painter().rect_filled(r, CornerRadius::ZERO, look.fill);
                if t.hovered || t.pressed {
                    ui.painter().rect_stroke(r, CornerRadius::ZERO, look.stroke, StrokeKind::Inside);
                }
                ui.painter()
                    .line_segment([Pos2::new(r.right() - 0.5, r.top()), Pos2::new(r.right() - 0.5, r.bottom())], theme::DIVIDER_STROKE);
                let icon = if state.paused { theme::Icon::Play } else { theme::Icon::Pause };
                theme::paint_icon(ui.painter(), r, icon, look.fg);
                if t.fired {
                    actions.push(HudAction::TogglePause);
                }
                for s in 1..=5u8 {
                    let on = s <= state.speed;
                    let pace = match s {
                        1 => loc::t("hud.tip.speed1", "速度 1: 最低速（精密操作向け）"),
                        2 => loc::t("hud.tip.speed2", "速度 2: 低速"),
                        3 => loc::t("hud.tip.speed3", "速度 3: 標準速度"),
                        4 => loc::t("hud.tip.speed4", "速度 4: 高速"),
                        _ => loc::t("hud.tip.speed5", "速度 5: 最速"),
                    };
                    let tip = HoiTooltip::new(loc::tf("hud.tip.speed_title", "ゲーム速度 {s} / 5", &[("s", &s.to_string())]))
                        .summary(
                            if state.speed == s {
                                loc::t("hud.tip.speed_current", "現在の速度")
                            } else {
                                loc::t("hud.tip.speed_switch", "この速度へ切替")
                            },
                            theme::TEXT_PRIMARY,
                        )
                        .line(pace)
                        .hint(loc::t("hud.tip.speed_hint", "タップまたは + / - キーで切替"));
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(theme::SPEED_BTN, theme::MIN_TOUCH), Sense::hover());
                    let r = widgets::snap_rect(rect);
                    let t = widgets::touch(ui, r, ("tr_speed", s), tip, TouchKind::Action);
                    // 一時停止中は選択済みの段を黒く点灯させず (SURFACE_SUNK)、いまの速度だけ下線で示す。
                    let look = widgets::speed_cell_look(on, t.hovered || t.pressed, state.paused);
                    ui.painter().rect_filled(r, CornerRadius::ZERO, look.fill);
                    if t.hovered || t.pressed {
                        ui.painter().rect_stroke(r, CornerRadius::ZERO, look.stroke, StrokeKind::Inside);
                    }
                    if state.paused && state.speed == s {
                        let underline = Rect::from_min_max(
                            Pos2::new(r.left() + theme::SPACE_SM, r.bottom() - theme::SPACE_SM),
                            Pos2::new(r.right() - theme::SPACE_SM, r.bottom() - theme::SPACE_SM + 2.0),
                        );
                        ui.painter().rect_filled(underline, CornerRadius::ZERO, theme::TEXT_PRIMARY);
                    }
                    if s < 5 {
                        ui.painter().line_segment(
                            [Pos2::new(r.right() - 0.5, r.top()), Pos2::new(r.right() - 0.5, r.bottom())],
                            theme::DIVIDER_STROKE,
                        );
                    }
                    widgets::paint_text_center(ui.painter(), r, &s.to_string(), &theme::mono(), look.fg);
                    if t.fired && state.speed != s {
                        actions.push(HudAction::SetSpeed(s));
                    }
                }
            });
        });
    });

    // Row 1: [日時] [☰]
    hud_area(ctx, tr_row1_id(), egui::Align2::RIGHT_TOP, egui::vec2(0.0, 0.0)).show(ctx, |ui| {
        row_frame().show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.set_width(inner_w);
            ui.set_height(theme::MIN_TOUCH);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let clock_w = inner_w - theme::MIN_TOUCH;
                let (rect, _) = ui.allocate_exact_size(Vec2::new(clock_w, theme::MIN_TOUCH), Sense::hover());
                let r = widgets::snap_rect(rect);
                let tip = HoiTooltip::new(loc::t("hud.tip.clock_title", "現在日時"))
                    .summary(
                        loc::tf(
                            "hud.tip.clock_summary",
                            "{date}（{state}・速度 {speed}）",
                            &[
                                ("date", state.datetime_text.as_str()),
                                (
                                    "state",
                                    &if state.paused {
                                        loc::t("hud.tip.state_paused", "一時停止中")
                                    } else {
                                        loc::t("hud.tip.state_running", "進行中")
                                    },
                                ),
                                ("speed", &state.speed.to_string()),
                            ],
                        ),
                        theme::TEXT_PRIMARY,
                    )
                    .line(loc::t("hud.tip.clock_line", "現在のゲーム内日付と時刻です"))
                    .hint(loc::t("hud.tip.clock_hint", "タップまたは Space で再生／一時停止"));
                let t = widgets::touch(ui, r, "tr_clock", tip, TouchKind::Action);
                let look = if state.paused {
                    widgets::CellLook {
                        fill: theme::HEADER_BG,
                        stroke: theme::PANEL_STROKE,
                        fg: theme::HEADER_FG,
                    }
                } else {
                    widgets::cell_look(false, false, t.hovered || t.pressed)
                };
                ui.painter().rect_filled(r, CornerRadius::ZERO, look.fill);
                if state.paused {
                    // 一時停止中は黒反転＋⏸アイコンのみで示す（左端の色付き縦装飾バーは UI ブラックリスト）。
                    let icon_r = Rect::from_min_size(Pos2::new(r.left() + theme::SPACE_XS, r.top()), Vec2::new(18.0, r.height()));
                    theme::paint_icon(ui.painter(), icon_r, theme::Icon::Pause, theme::HEADER_FG);
                }
                if t.hovered {
                    ui.painter().rect_stroke(r, CornerRadius::ZERO, look.stroke, StrokeKind::Inside);
                }
                ui.painter()
                    .line_segment([Pos2::new(r.right() - 0.5, r.top()), Pos2::new(r.right() - 0.5, r.bottom())], theme::DIVIDER_STROKE);
                let text_r = if state.paused {
                    Rect::from_min_max(Pos2::new(r.left() + 20.0, r.top()), r.max)
                } else {
                    r
                };
                widgets::paint_text_center(ui.painter(), text_r, &state.datetime_text, &theme::mono(), look.fg);
                if t.fired {
                    actions.push(HudAction::TogglePause);
                }
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(theme::MIN_TOUCH), Sense::hover());
                if widgets::symbol_button(
                    ui,
                    "tr_menu",
                    rect,
                    state.menu_open,
                    HoiTooltip::new(loc::t("hud.tip.menu_title", "メニュー"))
                        .line(if cfg!(target_arch = "wasm32") {
                            loc::t("hud.tip.menu_web", "セーブ／ロード・表示倍率・シナリオ切替・やり直しを開きます")
                        } else {
                            loc::t("hud.tip.menu_native", "セーブ／ロード・表示倍率・対局のやり直し・終了を開きます")
                        })
                        .hint(loc::t("hud.tip.close_esc", "Esc で閉じる")),
                    widgets::paint_menu_icon,
                ) {
                    actions.push(HudAction::ToggleMenu);
                }
            });
        });
    });

    actions
}

// ---------------------------------------------------------------------------
// 5. 右下: マップモード 5 タイル (ピクトグラム + ラベル)
// ---------------------------------------------------------------------------

const MAP_MODES: [(MapView, Picto); 4] = [
    (MapView::Core(MapMode::Country), Picto::MapPol),
    (MapView::Core(MapMode::State), Picto::MapReg),
    (MapView::Core(MapMode::Province), Picto::MapTer),
    (MapView::Diplomacy, Picto::Globe),
];

/// 右下クラスタ (`Area`) の幅 (マップモード + 視点のタイル)。
pub fn map_strip_width(tile_w: f32) -> f32 {
    let n = MAP_MODES.len() as f32 + 1.0;
    n * tile_w + (n - 1.0) * theme::SPACE_XS + 2.0 * (theme::PANEL_BORDER_WIDTH + theme::SPACE_XS)
}

/// タイル 1 枚の幅。
fn map_tile_width(ctx: &egui::Context, labels: &Labels) -> f32 {
    // ラベル幅に応じて `4 px` 刻みでタイル幅を伸ばす (最小 48)。
    let mp = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::unique("gsg_measure")));
    let measure = |t: &str| widgets::ceil4(widgets::text_width(&mp, t, &theme::small()) + 8.0);
    let (diplomacy, fit) = (diplomacy_tile_label(), fit_tile_label());
    [labels.realm.as_str(), labels.state.as_str(), labels.province.as_str(), &diplomacy, &fit]
        .iter()
        .map(|l| measure(l))
        .fold(theme::MM_TILE_W, f32::max)
}

fn diplomacy_tile_label() -> String {
    loc::t("hud.map.diplomacy", "外交")
}

fn fit_tile_label() -> String {
    loc::t("hud.map.fit", "全体")
}

/// 右下の帯の、今の文言での外寸の幅 (外交マップの凡例を同じ幅にする)。
pub fn map_strip_outer_width(ctx: &egui::Context, labels: &Labels) -> f32 {
    map_strip_width(map_tile_width(ctx, labels))
}

pub fn map_mode_strip(ctx: &egui::Context, state: &MapStripState) -> Vec<HudAction> {
    let mut actions = Vec::new();
    let atlas = icons::atlas(ctx);
    let fit_label = fit_tile_label();
    let tile_w = map_tile_width(ctx, &state.labels);

    hud_area(ctx, map_mode_strip_id(), egui::Align2::RIGHT_BOTTOM, egui::vec2(0.0, 0.0)).show(ctx, |ui| {
        widgets::bw_panel_frame()
            .inner_margin(egui::Margin::symmetric(theme::SPACE_XS as i8, 2))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(theme::SPACE_XS, 0.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(theme::SPACE_XS, 0.0);
                    for (mode, icon) in MAP_MODES {
                        let (title, line, note, shortcut, label) = match mode {
                            MapView::Core(MapMode::Country) => (
                                loc::tf("hud.map.country.title", "{label}マップ（政治）", &[("label", &state.labels.realm)]),
                                loc::t("hud.map.country.line", "各県を所有国・占領国の陣営色で色分けします"),
                                Some(loc::t("hud.map.country.note", "占領地は斜線で表示されます")),
                                loc::t("hud.map.shortcut1", "ショートカット: 1"),
                                state.labels.realm.clone(),
                            ),
                            MapView::Core(MapMode::State) => (
                                loc::tf("hud.map.state.title", "{label}マップ（地方）", &[("label", &state.labels.state)]),
                                loc::t("hud.map.state.line", "県を束ねる地方（ステート）単位で色分けします"),
                                Some(loc::t("hud.map.state.note", "割譲された県は、新しい所有国の色の斜線で表示されます")),
                                loc::t("hud.map.shortcut2", "ショートカット: 2"),
                                state.labels.state.clone(),
                            ),
                            MapView::Core(MapMode::Province) => (
                                loc::tf("hud.map.province.title", "{label}マップ（県）", &[("label", &state.labels.province)]),
                                loc::t("hud.map.province.line", "個々の県（プロヴィンス）境界を見やすく色分けします"),
                                None,
                                loc::t("hud.map.shortcut3", "ショートカット: 3"),
                                state.labels.province.clone(),
                            ),
                            MapView::Diplomacy => (
                                loc::t("hud.map.diplomacy.title", "外交マップ"),
                                loc::t("hud.map.diplomacy.line", "選んだ国から見た同盟・戦争・停戦を色で塗り、戦争と同盟の相手を線で結びます"),
                                Some(loc::t("hud.map.diplomacy.note", "地図の国をタップすると、その国が中心になります")),
                                loc::t("hud.map.shortcut4", "ショートカット: 4"),
                                diplomacy_tile_label(),
                            ),
                        };
                        let mut tip = HoiTooltip::new(title).icon(icon, theme::TEXT_PRIMARY).line(line);
                        if let Some(n) = note {
                            tip = tip.note(n);
                        }
                        tip = tip.hint(shortcut);
                        let active = state.map_mode == mode;
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(tile_w, theme::MM_TILE_H), Sense::hover());
                        if map_tile(ui, &atlas, ("mm", label.as_str()), rect, Glyph::Picto(icon), &label, active, tip) && !active
                        {
                            actions.push(HudAction::SetMapMode(mode));
                        }
                    }
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(tile_w, theme::MM_TILE_H), Sense::hover());
                    if map_tile(
                        ui,
                        &atlas,
                        "mm_reset",
                        rect,
                        Glyph::Picto(Picto::Compass),
                        &fit_label,
                        false,
                        HoiTooltip::new(loc::t("hud.map.reset.title", "視点を初期化"))
                            .icon(Picto::Compass, theme::TEXT_PRIMARY)
                            .line(loc::t("hud.map.reset.line", "マップ全体が見える初期位置・倍率へ戻します"))
                            .hint(loc::t("hud.map.reset.hint", "ショートカット: Home / R")),
                    ) {
                        actions.push(HudAction::ResetCamera);
                    }
                });
            });
    });
    actions
}

/// マップモードのタイル: 上段に `18 px` ピクトグラム、下段に `12 px` ラベル。
#[allow(clippy::too_many_arguments)]
fn map_tile(
    ui: &mut egui::Ui,
    atlas: &PictogramAtlas,
    salt: impl std::hash::Hash + std::fmt::Debug,
    rect: Rect,
    glyph: Glyph,
    label: &str,
    active: bool,
    tip: HoiTooltip,
) -> bool {
    let r = widgets::snap_rect(rect);
    let t = widgets::touch(ui, r, salt, tip, TouchKind::Action);
    let look = widgets::cell_look(active, false, t.hovered || t.pressed);
    widgets::paint_cell(ui.painter(), r, look);
    let ic = Rect::from_center_size(Pos2::new(r.center().x, r.top() + 4.0 + theme::MM_ICON * 0.5), Vec2::splat(theme::MM_ICON));
    widgets::paint_glyph(ui.painter(), atlas, glyph, ic, look.fg);
    let lab = Rect::from_min_max(Pos2::new(r.left(), ic.bottom()), r.max);
    widgets::paint_text_center(ui.painter(), lab, label, &theme::small(), look.fg);
    t.fired
}

// ---------------------------------------------------------------------------
// 上中央: 一時通知トースト
// ---------------------------------------------------------------------------

/// トーストの表示内容。
pub struct ToastView<'a> {
    pub text: &'a str,
    pub error: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastAction {
    None,
    /// `×` で即時に消す。
    Dismiss,
    /// 本文タップで `出来事の履歴` を開く。
    OpenLog,
}

/// 上中央 (圧縮レイアウトでは上部バー直下) の一時通知。待機中は呼ばない (常時占有ゼロ)。
pub fn toast(ctx: &egui::Context, view: &ToastView<'_>, compact: bool) -> ToastAction {
    let mut action = ToastAction::None;
    let screen = ctx.content_rect();
    let safe = theme::safe_insets(ctx);
    let (max_w, base_top) = if compact {
        (theme::TOAST_W_COMPACT, theme::TOAST_TOP_COMPACT)
    } else {
        (theme::TOAST_W, theme::TOAST_TOP)
    };
    let top = base_top + safe.top;
    let mut w = widgets::ceil4(max_w.min(screen.width() - safe.left - safe.right - theme::MODAL_SCREEN_PAD));
    // 上部バーの左右クラスタ (と圧縮時の左パネル) を避ける: 中央寄せで重なるときだけ右へずらし、足りなければ幅を縮める。
    let rect_of = |id: egui::Id| widgets::visible_rect(ctx, egui::Order::Middle, id);
    let gap = theme::SPACE_XS;
    let mut left_limit = if compact {
        // 左パネルが出ているときだけ、その右へ寄せる (出ていなければ中央のまま)。
        [army_panel_id(), province_panel_id()].into_iter().filter_map(rect_of).map(|r| r.right() + gap).fold(safe.left + gap, f32::max)
    } else {
        [tl_row1_id(), tl_row2_id()].into_iter().filter_map(rect_of).map(|r| r.right() + gap).fold(safe.left + gap, f32::max)
    };
    let mut right_limit = if compact {
        screen.width() - safe.right - gap
    } else {
        [tr_row1_id(), tr_row2_id()].into_iter().filter_map(rect_of).map(|r| r.left() - gap).fold(screen.width() - safe.right - gap, f32::min)
    };
    // UI Rev4 Step 2: 開いているポップアップ (外交・決定・メニュー・履歴) も避ける。トーストの帯と縦に重なるものだけ、
    // 画面の左半分にあれば右へ寄せ、右半分にあれば右端を縮める。
    let band = Rect::from_min_size(Pos2::new(0.0, top), Vec2::new(screen.width(), theme::MIN_TOUCH + 2.0 * theme::PANEL_BORDER_WIDTH));
    let popups = [
        diplomacy_popup_id(),
        super::screens::decisions_popup_id(),
        super::projects::popup_id(),
        super::screens::menu_area_id(),
        log_popup_id(),
    ];
    for id in popups {
        let Some(r) = widgets::visible_rect(ctx, egui::Order::Foreground, id).filter(|r| r.intersects(band)) else {
            continue;
        };
        if r.center().x < screen.center().x {
            left_limit = left_limit.max(r.right() + gap);
        } else {
            right_limit = right_limit.min(r.left() - gap);
        }
    }
    let left = ((screen.width() - w) * 0.5).max(left_limit);
    w = widgets::ceil4(w.min(right_limit - left)).max(theme::MIN_TOUCH * 4.0);
    let (anchor, offset) = (egui::Align2::LEFT_TOP, egui::vec2(widgets::snap(left), top));
    let stroke = if view.error { theme::DANGER_PANEL_STROKE } else { theme::PANEL_STROKE };
    let fg = if view.error { theme::DANGER_TEXT } else { theme::TEXT_PRIMARY };
    egui::Area::new(toast_id())
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Foreground)
        .anchor(anchor, offset)
        .show(ctx, |ui| {
            widgets::bw_panel_frame().stroke(stroke).inner_margin(egui::Margin::ZERO).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let inner = w - 2.0 * theme::PANEL_BORDER_WIDTH;
                let (rect, _) = ui.allocate_exact_size(Vec2::new(inner, theme::MIN_TOUCH), Sense::hover());
                let r = widgets::snap_rect(rect);
                let close = Rect::from_min_size(Pos2::new(r.right() - theme::CLOSE_BTN, r.top()), Vec2::splat(theme::CLOSE_BTN));
                let body_r = Rect::from_min_max(r.min, Pos2::new(close.left(), r.bottom()));
                let tip = HoiTooltip::new(loc::t("hud.tip.toast_title", "通知")).line(loc::t("hud.tip.toast_line", "タップで出来事の履歴を開きます"));
                let t = widgets::touch(ui, body_r, "toast_body", tip, TouchKind::Action);
                let g = widgets::layout_truncated(
                    ui.painter(),
                    view.text,
                    &theme::body(),
                    fg,
                    body_r.width() - 2.0 * theme::SPACE_SM,
                );
                let pos = Pos2::new(body_r.left() + theme::SPACE_SM, body_r.center().y - g.size().y * 0.5);
                ui.painter().galley(widgets::snap_pos(pos), g, fg);
                if t.fired {
                    action = ToastAction::OpenLog;
                }
                let tipx = HoiTooltip::new(loc::t("hud.tip.toast_close", "通知を閉じる"));
                let tc = widgets::touch(ui, close, "toast_close", tipx, TouchKind::Action);
                let look = widgets::cell_look(false, false, tc.hovered);
                ui.painter().line_segment(
                    [Pos2::new(close.left() + 0.5, close.top()), Pos2::new(close.left() + 0.5, close.bottom())],
                    theme::DIVIDER_STROKE,
                );
                theme::paint_icon(ui.painter(), close, theme::Icon::Close, look.fg);
                if tc.fired {
                    action = ToastAction::Dismiss;
                }
            });
        });
    action
}

// ---------------------------------------------------------------------------
// 開発者帯 (開発者モードのみ画面下中央に表示)
// ---------------------------------------------------------------------------

pub fn dev_strip(ctx: &egui::Context, state: &TopBarState) -> Vec<HudAction> {
    let mut actions = Vec::new();
    if !state.mode.is_developer() {
        return actions;
    }
    let dev = &state.dev;
    egui::Area::new(dev_strip_id())
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Middle)
        .anchor(egui::Align2::CENTER_BOTTOM, theme::safe_insets(ctx).offset_for(egui::Align2::CENTER_BOTTOM))
        .show(ctx, |ui| {
            widgets::bw_panel_frame().inner_margin(egui::Margin::same(2)).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(theme::SPACE_XS, 0.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(theme::SPACE_XS, 0.0);
                    let f = theme::small();
                    let pill = |ui: &mut egui::Ui, text: &str, active: bool, tip: &str| -> bool {
                        let w = widgets::ceil4(widgets::text_width(ui.painter(), text, &f) + 2.0 * theme::SPACE_SM);
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, theme::MIN_TOUCH), Sense::hover());
                        let r = widgets::snap_rect(r);
                        let t = widgets::touch(ui, r, text.to_owned(), HoiTooltip::new(text).line(tip), TouchKind::Action);
                        let look = widgets::cell_look(active, false, t.hovered);
                        widgets::paint_cell(ui.painter(), r, look);
                        widgets::paint_text_center(ui.painter(), r, text, &f, look.fg);
                        t.fired
                    };
                    if pill(ui, &UiMode::Developer.label(), true, "タップまたは F12 でプレイヤーモードに戻る") {
                        actions.push(HudAction::ToggleDevMode);
                    }
                    if pill(ui, "コンソール (F1)", dev.console_open, "F1 または ` で開閉") {
                        actions.push(HudAction::ToggleConsole);
                    }
                    if pill(ui, "リロード", false, "assets/ を再読み込み") {
                        actions.push(HudAction::Reload);
                    }
                    if pill(ui, "隣接線", dev.show_adjacency, "選択中プロヴィンスの隣接先を表示") {
                        actions.push(HudAction::ToggleAdjacencyOverlay);
                    }
                    let mut stats = format!(
                        "ズーム ×{:.2}  LUT転送 {}  ID転送 {}",
                        dev.zoom, dev.stats.lut_upload_count, dev.stats.id_upload_count
                    );
                    if let Some(h) = dev.state_hash {
                        stats.push_str(&format!("  状態ハッシュ {}", short_hash(h)));
                    }
                    ui.label(RichText::new(stats).font(theme::mono_small()).color(theme::TEXT_SECONDARY));
                });
            });
        });
    actions
}

// ---------------------------------------------------------------------------
// 履歴・外交ポップアップ
// ---------------------------------------------------------------------------

/// `[履歴]` ボタンで開く出来事履歴ポップアップ (`open == true` のときのみ表示)。
pub fn log_popup(ctx: &egui::Context, history: &[&Notice], open: bool, compact: bool) -> bool {
    if !open {
        return false;
    }
    let atlas = icons::atlas(ctx);
    let screen = ctx.content_rect();
    let safe = theme::safe_insets(ctx);
    let mut close = false;
    let width = widgets::ceil4((screen.width() - safe.left - safe.right - theme::MODAL_SCREEN_PAD).min(96.0 * theme::U));
    let (anchor, offset) = if compact {
        // 圧縮レイアウトでは右下クラスタの上に出す。
        (
            egui::Align2::RIGHT_BOTTOM,
            egui::vec2(0.0, -(theme::MM_TILE_H + 4.0 * theme::U + theme::SPACE_XS)),
        )
    } else {
        (
            egui::Align2::RIGHT_BOTTOM,
            egui::vec2(-(map_strip_width(theme::MM_TILE_W) + theme::SPACE_XS), 0.0),
        )
    };
    let max_h = (screen.height() - safe.top - safe.bottom - theme::WIN_HEAD_H - 2.0 * theme::SPACE_LG).max(theme::STRIP_H * 3.0);
    egui::Area::new(log_popup_id())
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Foreground)
        .anchor(anchor, offset + safe.offset_for(anchor))
        .show(ctx, |ui| {
            widgets::bw_panel_frame().show(ui, |ui| {
                ui.set_width(width - 2.0 * theme::PANEL_BORDER_WIDTH);
                // Area は前フレームの大きさを引き継ぐので、窓を広げ直したときも高さを制限しない。
                ui.set_max_height(screen.height());
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                if widgets::window_header(ui, &atlas, Some(Picto::Ledger), &loc::t("hud.tip.log_title", "出来事の履歴"), None, "log_close", &loc::t("hud.log.close", "履歴を閉じる (Esc)")) {
                    close = true;
                }
                egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    if history.is_empty() {
                        let row = widgets::full_width_rect(ui, theme::STRIP_H);
                        widgets::paint_text_left(
                            ui.painter(),
                            row,
                            row.left() + theme::SPACE_SM,
                            &loc::t("hud.log.empty", "まだ出来事はありません"),
                            &theme::small(),
                            theme::TEXT_SECONDARY,
                        );
                    } else {
                        for (i, n) in history.iter().enumerate() {
                            let row = widgets::full_width_rect(ui, theme::STRIP_H);
                            paint_notice_row(ui.painter(), row, n);
                            if i + 1 < history.len() {
                                let y = row.bottom() - 0.5;
                                ui.painter().line_segment([Pos2::new(row.left(), y), Pos2::new(row.right(), y)], theme::DIVIDER_STROKE);
                            }
                        }
                    }
                });
            });
        });
    close
}

fn paint_notice_row(painter: &egui::Painter, row: Rect, n: &Notice) {
    let color = if n.error { theme::DANGER_TEXT } else { theme::TEXT_PRIMARY };
    let x = row.left() + theme::SPACE_SM;
    let stamp = format!("[{}]", n.stamp);
    let used = widgets::paint_text_left(painter, row, x, &stamp, &theme::mono_small(), theme::TEXT_SECONDARY);
    let text_x = x + used + theme::SPACE_SM;
    let galley = widgets::layout_truncated(painter, &n.text, &theme::small(), color, (row.right() - theme::SPACE_SM - text_x).max(1.0));
    let y = row.center().y - galley.size().y * 0.5;
    painter.galley(widgets::snap_pos(Pos2::new(text_x, y)), galley, color);
}

// ---------------------------------------------------------------------------
// ホバーツールチップ
// ---------------------------------------------------------------------------

fn unit_display_name(world: &World, id: UnitId, mode: UiMode) -> String {
    match mode {
        UiMode::Developer => format!("ユニット #{id}"),
        UiMode::Player => {
            let ordinal = world
                .unit(id)
                .and_then(|target| {
                    world
                        .units()
                        .iter()
                        .filter(|u| world.same_top_realm(u.owner, target.owner))
                        .position(|u| u.id == id)
                        .map(|i| i + 1)
                })
                .unwrap_or(1);
            let n = ordinal.to_string();
            match world.unit(id) {
                // M4d: 部隊の種類が 2 つ以上なら種類の名前を入れる (`第3騎兵`)。
                Some(u) if world.catalog.unit_types.len() >= 2 => {
                    let ty = super::loc::unit_type_name(world.catalog.unit_type(u.unit_type));
                    super::loc::tf("unit.name_typed", "第{n}{type}", &[("n", &n), ("type", &ty)])
                }
                _ => super::loc::tf("unit.name", "第{n}歩兵師団", &[("n", &n)]),
            }
        }
    }
}

/// 攻撃予測 (選択中の自軍で敵のいる土地を攻めたときの見通し)。`required` と `outlook` はコアの
/// [`gsg_core::required_attack_strength`] / [`gsg_core::attack_outlook`] の結果 (AI と同じ式)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttackPreview {
    pub own_strength: Fixed,
    pub enemy_strength: Fixed,
    /// 攻め勝つのに要る兵力 (乱数の振れ幅を 0 とみなしたとき)。
    pub required: Fixed,
    pub outlook: gsg_core::AttackOutlook,
    pub defender_bonus: Fixed,
    /// M5a: 攻め側の陣営 (選択中の部隊の持ち主) と、守り側の陣営 (その県にいる敵の持ち主)。内訳カードの対象。
    pub attacker: RealmId,
    pub defender: Option<RealmId>,
    /// M7c-2: 攻める先の県 (守り側の防御の内訳に、その県の修正値を含める)。
    pub province: ProvinceId,
}

/// 攻撃見通しの表示 (見立て・色・防御補正の %)。
fn attack_preview_parts(preview: AttackPreview) -> (String, Color32, i64) {
    use gsg_core::AttackOutlook;
    let pct = ((preview.defender_bonus.raw() - Fixed::ONE.raw()) * 100 / Fixed::SCALE).max(0);
    let (verdict, color) = match preview.outlook {
        AttackOutlook::Favorable => (loc::t("hud.outlook.favorable", "有利"), theme::POSITIVE),
        AttackOutlook::Close => (loc::t("hud.outlook.close", "拮抗"), theme::TEXT_PRIMARY),
        AttackOutlook::Unfavorable => (loc::t("hud.outlook.unfavorable", "不利"), theme::DANGER),
    };
    (verdict, color, pct)
}

fn paint_attack_preview(ui: &mut egui::Ui, preview: AttackPreview) {
    let (verdict, color, pct) = attack_preview_parts(preview);
    ui.separator();
    ui.label(RichText::new(loc::tf("hud.outlook.line", "攻撃見通し: {verdict}", &[("verdict", &verdict)])).strong().color(color));
    ui.label(
        RichText::new(loc::tf("hud.outlook.detail", "自軍選択 {own} / 必要兵力 {required} (敵兵力 {enemy} / 防御 +{pct}%)", &[("own", &format_fixed1(preview.own_strength)), ("required", &format_fixed1(preview.required)), ("enemy", &format_fixed1(preview.enemy_strength)), ("pct", &pct.to_string())]))
        .font(theme::small())
        .color(theme::TEXT_SECONDARY),
    );
}

pub fn hover_tooltip(
    ctx: &egui::Context,
    world: &World,
    prov: ProvinceId,
    pointer: egui::Pos2,
    mode: UiMode,
    preview: Option<AttackPreview>,
) {
    if prov.0 == 0 {
        return;
    }
    let Some(p) = world.province(prov) else {
        return;
    };
    let owner = world.province_owner(prov);
    let state_name = p.state_id.and_then(|sid| world.state(sid)).map(loc::state_name_of);
    let has_details = (!p.kind.is_water() && (p.kind == ProvinceKind::Land || owner.0 != 0))
        || p.kind == ProvinceKind::Impassable
        || is_occupied(world, p);
    let show_details = widgets::tooltip_details_ready(
        ctx,
        egui::Id::unique("gsg_prov_hover").with(prov.0),
        has_details,
    );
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
                    ui.label(RichText::new(loc::province_name_of(p)).strong().size(theme::TEXT_LARGE));
                    let kind_label = province_kind_label(p.kind);
                    let sub = match (p.kind, state_name) {
                        (ProvinceKind::Land, Some(s)) => s,
                        (ProvinceKind::Land, None) => "?".to_string(),
                        (_, Some(s)) => s,
                        (_, None) => kind_label.clone(),
                    };
                    ui.label(RichText::new(sub).color(theme::TEXT_SECONDARY));
                });
                if show_details {
                    if !p.kind.is_water() && (p.kind == ProvinceKind::Land || owner.0 != 0) {
                        ui.horizontal(|ui| {
                            super::color_swatch(ui, realm_color(world, owner));
                            ui.label(loc::tf("hud.tip.owner", "所有: {realm}", &[("realm", &realm_display(world, owner, mode))]));
                        });
                        if let Some(top) = suzerain_of(world, owner) {
                            ui.horizontal(|ui| {
                                super::color_swatch(ui, realm_color(world, top));
                                ui.label(loc::tf("hud.tip.suzerain", "宗主: {realm}", &[("realm", &realm_display(world, top, mode))]));
                            });
                        }
                    }
                    if p.kind == ProvinceKind::Land && world.resources_enabled() {
                        ui.label(RichText::new(loc::tf("hud.tip.terrain", "地形: {terrain}", &[("terrain", &terrain_text(world, p.id, p.kind))])).color(theme::TEXT_SECONDARY));
                    }
                    if p.kind == ProvinceKind::Impassable {
                        ui.label(RichText::new(loc::tf("hud.tip.kind", "種別: {kind}", &[("kind", &province_kind_label(p.kind))])).color(theme::TEXT_SECONDARY));
                    }
                    if is_occupied(world, p) {
                        if let Some(ctl) = p.controller {
                            ui.horizontal(|ui| {
                                super::color_swatch(ui, realm_color(world, ctl));
                                ui.label(loc::tf("hud.tip.occupier", "占領: {realm}", &[("realm", &realm_display(world, ctl, mode))]));
                                super::occupied_badge(ui);
                            });
                        }
                    }
                }
                if let Some(ap) = preview {
                    paint_attack_preview(ui, ap);
                }
            });
        });
}

/// マップ上のユニットカウンターにカーソルを重ねたときのツールチップ (部隊名のみ即座に表示)。
pub fn unit_hover_tooltip(
    ctx: &egui::Context,
    world: &World,
    marker: &units::UnitMarker,
    pointer: egui::Pos2,
    mode: UiMode,
    preview: Option<AttackPreview>,
) {
    if marker.units.is_empty() {
        return;
    }
    let atlas = icons::atlas(ctx);
    egui::Area::new(egui::Id::unique("gsg_unit_tooltip"))
        .fade_in(false)
        .order(egui::Order::Tooltip)
        .fixed_pos(pointer + egui::vec2(theme::SPACE_MD, theme::SPACE_MD))
        .constrain(true)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(240.0);
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);
                for &id in marker.units.iter().take(4) {
                    let name = unit_display_name(world, id, mode);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(5.0, 0.0);
                        let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                        icons::paint_icon(ui.painter(), &atlas, Picto::Helmet, ic_r, theme::TEXT_PRIMARY);
                        ui.label(
                            RichText::new(name)
                                .font(theme::body())
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                    });
                }
                if marker.units.len() > 4 {
                    ui.label(
                        RichText::new(loc::tf("hud.tip.more_units", "ほか {n} 師団", &[("n", &(marker.units.len() - 4).to_string())]))
                            .font(theme::small())
                            .color(theme::TEXT_SECONDARY),
                    );
                }
                if let Some(ap) = preview {
                    paint_attack_preview(ui, ap);
                }
            });
        });
}

/// マップ上の赤リング戦闘バブルにカーソルを重ねたときの HoI 風 2 段階ツールチップ。
pub fn battle_hover_tooltip(
    ctx: &egui::Context,
    world: &World,
    battle_id: gsg_core::BattleId,
    pointer: egui::Pos2,
    mode: UiMode,
) {
    let Some(b) = world.battles().iter().find(|b| b.id == battle_id) else {
        return;
    };
    let atlas = icons::atlas(ctx);
    let pct = battles::battle_progress_pct(world, b);
    let def_pct = 100u8.saturating_sub(pct);
    let atk_str = format_fixed1(battles::total_strength(world, &b.attackers));
    let def_str = format_fixed1(battles::total_strength(world, &b.defenders));
    let place = province_display(world, b.province, mode);
    let title = match mode {
        UiMode::Developer => format!("{place}（{}）", battles::battle_title(b.id, mode)),
        UiMode::Player => loc::tf("hud.battle.title", "{place}の戦闘", &[("place", &place)]),
    };
    let realms_of = |ids: &[UnitId]| -> String {
        let mut set = std::collections::BTreeSet::new();
        for &id in ids {
            if let Some(u) = world.unit(id) {
                set.insert(u.owner);
            }
        }
        let names: Vec<String> = set.into_iter().map(|r| realm_display(world, r, mode)).collect();
        if names.is_empty() {
            loc::t("hud.battle.none", "なし")
        } else {
            names.join(&list_sep())
        }
    };
    let elapsed_ticks = world.clock().tick.saturating_sub(b.start_tick);
    let elapsed = match mode {
        UiMode::Developer => battles::format_elapsed(world, elapsed_ticks),
        UiMode::Player => battles::format_elapsed_short(world, elapsed_ticks),
    };
    let tip = HoiTooltip::new(title)
        .icon(Picto::Swords, theme::DANGER)
        .summary(loc::tf("hud.battle.summary", "戦況（バブル数値）: 攻撃側 {pct}% / 防御側 {def_pct}%", &[("pct", &pct.to_string()), ("def_pct", &def_pct.to_string())]), theme::DANGER)
        .colored(
            loc::tf("hud.battle.attackers", "攻撃側 ({realms}): {n} 部隊 / 兵力 {strength}", &[("realms", &realms_of(&b.attackers)), ("n", &b.attackers.len().to_string()), ("strength", &atk_str)]),
            theme::ACCENT,
        )
        .colored(
            loc::tf("hud.battle.defenders", "防御側 ({realms}): {n} 部隊 / 兵力 {strength}", &[("realms", &realms_of(&b.defenders)), ("n", &b.defenders.len().to_string()), ("strength", &def_str)]),
            theme::DANGER,
        )
        .line(loc::tf("hud.battle.elapsed", "経過時間: {elapsed}", &[("elapsed", &elapsed)]))
        .hint(loc::t("hud.battle.select_hint", "クリックで戦場プロヴィンスを選択"));
    let show_details = widgets::tooltip_details_ready(
        ctx,
        egui::Id::unique("gsg_battle_hover").with(battle_id),
        true,
    );
    egui::Area::new(egui::Id::unique("gsg_battle_tooltip"))
        .fade_in(false)
        .order(egui::Order::Tooltip)
        .fixed_pos(pointer + egui::vec2(theme::SPACE_MD, theme::SPACE_MD))
        .constrain(true)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                widgets::paint_hoi_tooltip_ui(ui, Some(&atlas), &tip, show_details);
            });
        });
}

// ---------------------------------------------------------------------------
// 文脈操作判定 + 分離された 2 つの左下ウィンドウ (軍 / プロヴィンス)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum ProvinceAction {
    None,
    /// `cost` と `blocked` は既定の種類 (先頭) の値。`options` は種類が 2 つ以上のときだけ並ぶ (M4d)。
    Recruit { owner: RealmId, cost: Fixed, blocked: Option<String>, options: Vec<RecruitOption> },
    DeclareWar { target: RealmId },
    AtWar { with: RealmId },
    /// M6: 同盟国の領土 (宣戦できない)。
    Allied { with: RealmId },
    /// M5b: 講和したばかりで宣戦できない (停戦の残り日数)。
    Truce { with: RealmId, days: u64 },
}

/// 部隊の種類ごとの編成の選択肢 (M4d。種類が 2 つ以上のシナリオ)。
#[derive(Clone, Debug, PartialEq)]
pub struct RecruitOption {
    pub unit_type: UnitTypeId,
    pub id: String,
    pub name: String,
    /// 費用の表示 (`10 物資 + 5 燃料`)。
    pub cost_text: String,
    pub blocked: Option<String>,
}

/// 資源ごとの量を `10 物資 + 5 燃料` の形にする (0 の資源は省く。全部 0 なら `0`)。
pub fn amounts_text(world: &World, amounts: &[Fixed]) -> String {
    let parts: Vec<String> = amounts
        .iter()
        .enumerate()
        .filter(|(_, a)| **a != Fixed::ZERO)
        .map(|(i, a)| {
            let name = loc::resource_name_of(world, i).unwrap_or_else(|| loc::label_resource(world));
            format!("{} {name}", format_fixed1(*a))
        })
        .collect();
    if parts.is_empty() {
        "0".to_string()
    } else {
        parts.join(" + ")
    }
}

fn recruit_blocked_text(world: &World, err: gsg_core::CommandError) -> Option<String> {
    use gsg_core::CommandError;
    match err {
        CommandError::InsufficientStockpile { .. }
        | CommandError::InsufficientResource { .. }
        | CommandError::BattleInProgress(_)
        | CommandError::ProvinceNotOwned { .. } => Some(super::errors::command_error_text(world, &err)),
        _ => Some(loc::t("hud.recruit.blocked_here", "ここでは編成できません").to_string()),
    }
}

pub fn province_action(world: &World, player: Option<RealmId>, prov: ProvinceId) -> ProvinceAction {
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
        let first = UnitTypeId(0);
        // M5a: 編成費は修正値込み (基礎値は内訳カードで見る)。
        let cost = world.recruit_costs(holder, first).first().copied().unwrap_or(Fixed::ZERO);
        let blocked = world.check_recruit_of(holder, prov, first).err().and_then(|e| recruit_blocked_text(world, e));
        let options = if world.catalog.unit_types.len() >= 2 {
            (0..world.catalog.unit_types.len())
                .map(|i| {
                    let t = UnitTypeId(i as u16);
                    let ut = world.catalog.unit_type(t);
                    RecruitOption {
                        unit_type: t,
                        id: ut.id.clone(),
                        name: loc::unit_type_name(ut),
                        cost_text: amounts_text(world, &world.recruit_costs(holder, t)),
                        blocked: world.check_recruit_of(holder, prov, t).err().and_then(|e| recruit_blocked_text(world, e)),
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        return ProvinceAction::Recruit { owner: holder, cost, blocked, options };
    }
    let target = world.top_realm(holder);
    if world.at_war(player, target) {
        ProvinceAction::AtWar { with: target }
    } else if world.is_allied(player, target) {
        ProvinceAction::Allied { with: target }
    } else if let Some(days) = super::peace::truce_days_left(world, player, target) {
        ProvinceAction::Truce { with: target, days }
    } else {
        ProvinceAction::DeclareWar { target }
    }
}


/// 圧縮レイアウトで左パネルに出す側 (直近にタップした方)。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LeftFocus {
    #[default]
    Army,
    Province,
}

/// 県パネルの最大高 (開発者行・折り返した不可理由を含む上限)。軍パネルの最大高の計算に使う。
pub const PROVINCE_RESERVE_H: f32 = 60.0 * theme::U;

pub struct InspectorCtx<'a> {
    pub world: &'a World,
    pub selected: ProvinceId,
    pub selected_units: &'a [UnitId],
    pub army_panel_open: bool,
    pub mode: UiMode,
    pub player: Option<RealmId>,
    pub commandable: &'a [UnitId],
    pub move_pick: bool,
    /// 画面サイズ (論理 pt)。軍リストの最大高の計算に使う。
    pub screen: Vec2,
    pub compact: bool,
    pub left_focus: LeftFocus,
    /// M5a: 選択中の部隊で `selected` の県を攻めたときの見通し (軍パネルに出す。タップで内訳)。
    pub attack_preview: Option<AttackPreview>,
    /// M5a: 開いている内訳カード (県パネルの行の押下表示に使う)。
    pub breakdown: Option<BreakdownState>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InspectorAction {
    CloseProvince,
    CloseArmy,
    /// `unit_type` が `None` なら既定の種類 (M4d)。
    Recruit { owner: RealmId, province: ProvinceId, unit_type: Option<UnitTypeId> },
    DeclareWar(RealmId),
    /// 国家ビューを開く (県パネルの国名の行)。
    OpenNation(RealmId),
    /// M7d-1: 仕事の窓を場所で絞って開く (県パネルの行・国家ビューの操作の行)。
    OpenProjects(super::projects::Place),
    /// M5b: 戦争中の相手へ講和を提案する (白紙 / 占領地の割譲)。相手が AI なら答えはその場で返る。
    ProposePeace { target: RealmId, terms: gsg_core::PeaceTerms },
    /// M5b: 相手 (`from`) からの講和の提案に答える (提案カードの受諾 / 拒否)。
    RespondPeace { from: RealmId, accept: bool },
    /// M6: 相手へ同盟を提案する (相手が AI ならその場で答えが返る)。
    ProposeAlliance(RealmId),
    /// M6: 相手 (`from`) からの同盟の提案に答える (提案カード・国家ビューの受諾 / 拒否)。
    RespondAlliance { from: RealmId, accept: bool },
    /// M6: 同盟を破棄する (確認ダイアログを開く)。
    BreakAlliance(RealmId),
    /// M6: `target` への包囲網に参加 / 離脱する。
    JoinCoalition(RealmId),
    LeaveCoalition(RealmId),
    PickMoveTarget,
    CancelMovePick,
    StopUnit(UnitId),
    StopSelected,
    NarrowTo(UnitId),
    SelectAllUnits(Vec<UnitId>),
    SelectHalf,
    ToggleUnit(UnitId),
    SelectProvinceUnits(ProvinceId),
    /// UI Rev4 Step 2: インスペクトカードを固定する (開いているものと同じ入口なら閉じる)。
    Inspect(InspectPage),
    /// UI Rev4 Step 2: 入口にホバーしている (PC では即プレビュー)。
    Hover(InspectPage),
}

/// 軍パネルに出す内容 (一覧のユニットと見出し)。
struct ArmyView {
    selected: Vec<UnitId>,
    list_units: Vec<UnitId>,
    title: String,
    sub: String,
}

fn army_view(c: &InspectorCtx<'_>) -> Option<ArmyView> {
    let world = c.world;
    let selected: Vec<UnitId> = c.selected_units.iter().copied().filter(|&id| world.unit(id).is_some()).collect();
    if selected.is_empty() && !c.army_panel_open {
        return None;
    }
    // 選択がない or すべて自陣営ユニットなら、自軍の第1軍一覧を表示し選択行を強調する
    let all_player_sel = c.player.is_some_and(|p| {
        selected.iter().all(|&id| world.unit(id).is_some_and(|u| world.same_top_realm(p, u.owner)))
    });
    let list_units: Vec<UnitId> = match c.player {
        Some(p) if selected.is_empty() || all_player_sel => {
            world.units().iter().filter(|u| world.same_top_realm(p, u.owner)).map(|u| u.id).collect()
        }
        _ => selected.clone(),
    };
    if list_units.is_empty() {
        return None;
    }
    let (title, sub) = if selected.is_empty() || all_player_sel {
        (loc::t("hud.army.first", "第1軍"), list_units.len().to_string())
    } else {
        let owners: std::collections::BTreeSet<RealmId> =
            list_units.iter().filter_map(|&id| world.unit(id)).map(|u| u.owner).collect();
        let t = match owners.iter().next() {
            Some(&o) if owners.len() == 1 => realm_display(world, o, c.mode),
            _ => loc::t("hud.army.selected", "選択部隊"),
        };
        (t, list_units.len().to_string())
    };
    Some(ArmyView { selected, list_units, title, sub })
}

/// 左パネルの幅 (`280 px`、圧縮時は `264 px`)。
pub fn left_panel_width(compact: bool) -> f32 {
    if compact { theme::COMPACT_PANEL_W } else { theme::LEFT_PANEL_W }
}

/// 軍パネルと県パネルを描く。圧縮レイアウトでは直近にタップした一方だけを `y = 76` に出す。
pub fn inspector(ctx: &egui::Context, c: &InspectorCtx<'_>) -> Vec<InspectorAction> {
    let army = army_view(c);
    let prov_visible = c.selected.0 != 0 && c.world.province(c.selected).is_some();
    let (show_army, show_prov) = match (army.is_some(), prov_visible) {
        (true, true) if c.compact => match c.left_focus {
            LeftFocus::Army => (true, false),
            LeftFocus::Province => (false, true),
        },
        (a, p) => (a, p),
    };
    let mut actions = Vec::new();
    if let (true, Some(view)) = (show_army, army.as_ref()) {
        actions.extend(army_panel(ctx, c, view, show_prov));
    }
    if show_prov {
        actions.extend(province_panel(ctx, c));
    }
    actions
}

// ---- 2. 左中: 軍・選択部隊ビュー (`top: 76, left: 0, width: 280`) ----

fn army_row_tip(world: &World, c: &InspectorCtx<'_>, id: UnitId, name: &str) -> HoiTooltip {
    let Some(u) = world.unit(id) else {
        return HoiTooltip::new(name);
    };
    let max = world.catalog.unit_type(u.unit_type).max_strength;
    let mut tip = HoiTooltip::new(name)
        .icon(Picto::Helmet, theme::TEXT_PRIMARY)
        .summary(
            loc::tf("hud.army.tip.strength", "兵力 {cur} / {max}", &[("cur", &format_fixed1(u.strength)), ("max", &format_fixed1(max))]),
            theme::TEXT_PRIMARY,
        )
        .line(loc::tf("hud.army.tip.location", "現在地: {place}", &[("place", &province_display(world, u.location, c.mode))]));
    if world.catalog.unit_types.len() >= 2 {
        let ut = world.catalog.unit_type(u.unit_type);
        tip = tip.line(loc::tf("hud.army.tip.type", "兵科: {name} (攻撃 ×{atk} / 防御 ×{def} / 速度 {spd})", &[("name", &loc::unit_type_name(ut)), ("atk", &format_fixed1(ut.attack)), ("def", &format_fixed1(ut.defense)), ("spd", &format_fixed1(ut.speed))]));
    }
    tip = match u.movement.as_ref().and_then(|mv| mv.path.last()) {
        Some(&to) => tip.line(loc::tf("hud.army.tip.destination", "目的地: {place}", &[("place", &province_display(world, to, c.mode))])),
        None => tip.note(loc::t("hud.army.tip.idle", "待機中")),
    };
    if let Some(b) = world.attacking_battle(id) {
        tip = tip.colored(loc::tf("hud.army.tip.attacking", "攻撃中（攻撃側 {pct}%）", &[("pct", &battles::battle_progress_pct(world, b).to_string())]), theme::DANGER);
    } else if let Some(b) = world.defending_battle(id) {
        tip = tip.colored(
            loc::tf("hud.army.tip.defending", "防御中（防御側 {pct}%）", &[("pct", &100u8.saturating_sub(battles::battle_progress_pct(world, b)).to_string())]),
            theme::DANGER,
        );
    }
    tip.hint(loc::t("hud.army.tip.select_hint", "タップでこの部隊だけを選択（Ctrl/Shift で複数切替）"))
}

fn army_panel(ctx: &egui::Context, c: &InspectorCtx<'_>, view: &ArmyView, province_below: bool) -> Vec<InspectorAction> {
    let mut actions = Vec::new();
    let world = c.world;
    let selected = &view.selected;
    let list_units = &view.list_units;
    let atlas = icons::atlas(ctx);
    let panel_w = left_panel_width(c.compact);

    let active_battle: Option<&Battle> =
        selected.iter().find_map(|&id| world.attacking_battle(id).or_else(|| world.defending_battle(id)));
    let show_sel_bar = list_units.len() > 1;
    let has_buttons = !c.commandable.is_empty() || !selected.is_empty();

    // 軍リストの最大行数: 画面高から県パネル・固定部分を引く (圧縮時は 3 行)。
    // 師団の行は箱を積まず、極薄の区切り線で隙間なく並べる。
    let row_step = theme::DIV_ROW_H;
    let mut overhead = theme::WIN_HEAD_H + 2.0 * theme::PANEL_BORDER_WIDTH + 2.0 * theme::SPACE_XS;
    if show_sel_bar {
        overhead += theme::MIN_TOUCH + theme::SPACE_XS;
    }
    if active_battle.is_some() {
        overhead += theme::COMBAT_STRIP_H + theme::SPACE_XS;
    }
    if c.attack_preview.is_some() {
        overhead += theme::INFO_ROW_H + theme::SPACE_XS;
    }
    if has_buttons {
        overhead += theme::ACTION_H + theme::SPACE_XS;
        if c.move_pick {
            overhead += theme::SPACE_XS + theme::PICK_HINT_H;
        }
    }
    let safe = theme::safe_insets(ctx);
    let rows_in = |avail: f32| ((avail / row_step).floor() as usize).max(1);
    let max_rows = if c.compact {
        // 圧縮時: 最大 3 行、かつパネル全体が安全領域内と `COMPACT_PANEL_MAX_H` (312) に収まる行数。
        let compact_max_h = (c.screen.y - safe.top - safe.bottom - theme::LEFT_TOP - theme::SPACE_XS).min(theme::COMPACT_PANEL_MAX_H);
        theme::COMPACT_LIST_ROWS.min(rows_in(compact_max_h - overhead - theme::SPACE_XS))
    } else {
        // 県パネルの最大高 (要所の行が付くときはその 1 行ぶん)。
        let reserve = if province_below {
            PROVINCE_RESERVE_H + theme::SPACE_XS
                + (landmarks::panel_extra_rows(world, c.selected, c.mode)
                    + usize::from(super::buildings::panel_row(world, c.selected).is_some())) as f32
                    * theme::INFO_ROW_H
        } else {
            0.0
        };
        rows_in(c.screen.y - safe.top - safe.bottom - theme::LEFT_TOP - reserve - overhead - theme::SPACE_XS)
    };
    let shown_rows = list_units.len().min(max_rows).max(1);
    let list_h = shown_rows as f32 * row_step;

    hud_area(ctx, army_panel_id(), egui::Align2::LEFT_TOP, egui::vec2(0.0, theme::LEFT_TOP)).show(ctx, |ui| {
        widgets::bw_panel_frame().show(ui, |ui| {
            ui.set_width(panel_w - 2.0 * theme::PANEL_BORDER_WIDTH);
            // Area は前フレームの大きさを引き継ぐので、窓を広げ直したときも高さを制限しない。
            ui.set_max_height(c.screen.y);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            if widgets::window_header(ui, &atlas, Some(Picto::Helmet), &view.title, Some(&view.sub), "army_close", &loc::t("hud.army.close", "部隊パネルを閉じる (Esc)")) {
                actions.push(InspectorAction::CloseArmy);
            }

            // 師団リスト
            egui::Frame::NONE.inner_margin(egui::Margin::same(theme::SPACE_XS as i8)).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for &id in list_units.iter() {
                        let Some(u) = world.unit(id) else {
                            continue;
                        };
                        let is_sel = selected.contains(&id);
                        let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::DIV_ROW_H));
                        let div_name = unit_display_name(world, id, c.mode);
                        let tip = army_row_tip(world, c, id, &div_name);
                        let t = widgets::touch(ui, row, ("army_div", id), tip, TouchKind::Action);
                        // 選択中: 白地 + 左端の黒バー + 上下の極薄線。それ以外: ホバーで白地 + 下端の極薄線。
                        if is_sel {
                            widgets::paint_selected_row_frame(ui.painter(), row);
                        } else {
                            if t.hovered {
                                widgets::paint_row_hover(ui.painter(), row);
                            }
                            widgets::paint_row_divider(ui.painter(), row);
                        }
                        let painter = ui.painter();
                        let left_x = row.left() + theme::SPACE_SM;

                        // 兵力バー 1 本 (4 px 幅、GAUGE_* で色分け)
                        let sr = battles::strength_ratio(world, u);
                        let bar = Rect::from_center_size(Pos2::new(left_x + 2.0, row.center().y), Vec2::new(4.0, 28.0));
                        widgets::paint_strength_bar(painter, bar, sr, battles::strength_color(world, sr));
                        let ic_r = Rect::from_center_size(Pos2::new(bar.right() + theme::SPACE_SM + 8.0, row.center().y), Vec2::splat(16.0));
                        icons::paint_icon(painter, &atlas, Picto::Helmet, ic_r, theme::TEXT_PRIMARY);

                        // 右側: 戦闘中なら剣 + 攻防の優勢 % (兵力 `100` と区別するため `%` を付ける)、通常は盾 + 兵力
                        let (r_ic, r_col, r_txt) = if let Some(b) = world.attacking_battle(id) {
                            (Picto::Swords, theme::DANGER, format!("{}%", battles::battle_progress_pct(world, b)))
                        } else if let Some(b) = world.defending_battle(id) {
                            let p = 100u8.saturating_sub(battles::battle_progress_pct(world, b));
                            (Picto::Swords, theme::DANGER, format!("{p}%"))
                        } else {
                            let s = (u.strength.raw() as f32 / Fixed::SCALE as f32).round();
                            (Picto::Shield, theme::TEXT_PRIMARY, format!("{s:.0}"))
                        };
                        let rf = theme::mono();
                        let rw = widgets::text_width(painter, &r_txt, &rf);
                        let r_right = row.right() - theme::SPACE_SM;
                        widgets::paint_text_right(painter, row, r_right, &r_txt, &rf, r_col);
                        let ric_r = Rect::from_center_size(Pos2::new(r_right - rw - theme::SPACE_XS - 8.0, row.center().y), Vec2::splat(16.0));
                        icons::paint_icon(painter, &atlas, r_ic, ric_r, r_col);

                        // 名前と現在地 -> 移動先
                        let name_x = ic_r.right() + theme::SPACE_SM;
                        let name_max = (ric_r.left() - theme::SPACE_XS - name_x).max(20.0);
                        let loc_text = {
                            let here = province_display(world, u.location, c.mode);
                            match u.movement.as_ref().and_then(|mv| mv.path.last()) {
                                Some(&to) => format!("{here} → {}", province_display(world, to, c.mode)),
                                None => here,
                            }
                        };
                        let g1 = widgets::layout_truncated(painter, &div_name, &theme::body(), theme::TEXT_PRIMARY, name_max);
                        let g2 = widgets::layout_truncated(painter, &loc_text, &theme::small(), theme::TEXT_SECONDARY, name_max);
                        painter.galley(widgets::snap_pos(Pos2::new(name_x, row.top() + 4.0)), g1, theme::TEXT_PRIMARY);
                        painter.galley(widgets::snap_pos(Pos2::new(name_x, row.top() + 24.0)), g2, theme::TEXT_SECONDARY);
                        if t.fired {
                            if ui.input(|i| i.modifiers.ctrl || i.modifiers.shift) {
                                actions.push(InspectorAction::ToggleUnit(id));
                            } else {
                                actions.push(InspectorAction::NarrowTo(id));
                            }
                        }
                    }
                });
            });

            // 選択切替バー (部隊が 2 つ以上のとき: 全員選択 / 半分選択)
            if show_sel_bar {
                let sel_margin = egui::Margin { left: 4, right: 4, top: 0, bottom: 4 };
                egui::Frame::NONE.inner_margin(sel_margin).show(ui, |ui| {
                    let total = ui.available_width();
                    let half_w = ((total - theme::SPACE_XS) * 0.5).floor();
                    let rem_w = total - theme::SPACE_XS - half_w;
                    let y = ui.cursor().top();
                    let x = ui.cursor().left();
                    let all_r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(half_w, theme::MIN_TOUCH));
                    let half_r = Rect::from_min_size(Pos2::new(all_r.right() + theme::SPACE_XS, y), Vec2::new(rem_w, theme::MIN_TOUCH));

                    let all_enabled = selected.len() < list_units.len();
                    let all_tip = HoiTooltip::new(loc::t("hud.army.select_all", "全員選択"))
                        .summary(loc::tf("hud.army.tip.select_all", "表示中の {n} 部隊をすべて選択します", &[("n", &list_units.len().to_string())]), theme::TEXT_PRIMARY);
                    if all_enabled {
                        if widgets::label_button(ui, "army_sel_all", &atlas, all_r, None, &loc::t("hud.army.select_all", "全員選択"), false, false, all_tip) {
                            actions.push(InspectorAction::SelectAllUnits(list_units.clone()));
                        }
                    } else {
                        let r = widgets::snap_rect(all_r);
                        let _ = widgets::touch(ui, r, "army_sel_all", all_tip, TouchKind::Reference);
                        widgets::paint_disabled_cell(ui.painter(), r, &loc::t("hud.army.select_all", "全員選択"), &theme::body());
                    }

                    let half_enabled = selected.len() >= 2;
                    let half_tip = if half_enabled {
                        HoiTooltip::new(loc::t("hud.army.select_half", "半分選択"))
                            .summary(loc::tf("hud.army.tip.select_half", "選択中の {n} 部隊から {half} 部隊に絞ります", &[("n", &selected.len().to_string()), ("half", &(selected.len() / 2).to_string())]), theme::TEXT_PRIMARY)
                            .hint(loc::t("hud.army.tip.shortcut_h", "ショートカット: H"))
                    } else {
                        HoiTooltip::new(loc::t("hud.army.select_half", "半分選択"))
                            .summary(loc::t("hud.army.tip.select_half_disabled", "2 部隊以上選択すると半分に絞れます"), theme::TEXT_SECONDARY)
                            .hint(loc::t("hud.army.tip.shortcut_h", "ショートカット: H"))
                    };
                    if half_enabled {
                        if widgets::label_button(ui, "army_sel_half", &atlas, half_r, None, &loc::t("hud.army.select_half", "半分選択"), false, false, half_tip) {
                            actions.push(InspectorAction::SelectHalf);
                        }
                    } else {
                        let r = widgets::snap_rect(half_r);
                        let _ = widgets::touch(ui, r, "army_sel_half", half_tip, TouchKind::Reference);
                        widgets::paint_disabled_cell(ui.painter(), r, &loc::t("hud.army.select_half", "半分選択"), &theme::body());
                    }
                    ui.allocate_space(Vec2::new(total, theme::MIN_TOUCH));
                });
            }

            // 戦闘ストリップ (選択ユニットが交戦中のときのみ)
            if let Some(b) = active_battle {
                paint_combat_strip(ui, &atlas, world, b, c.mode, &mut actions);
            }

            // 攻撃見通し (M5a: ホバーが無くても読める。タップで攻め側・守り側の修正値の内訳)
            if let Some(pv) = c.attack_preview {
                outlook_row(ui, world, pv, &mut actions);
            }

            // 下段のコマンドボタン (高さ 36)
            let body_margin = egui::Margin { left: 4, right: 4, top: 0, bottom: 4 };
            if !c.commandable.is_empty() {
                let moving: Vec<UnitId> = c
                    .commandable
                    .iter()
                    .copied()
                    .filter(|&id| world.unit(id).is_some_and(|u| u.movement.is_some()))
                    .collect();
                egui::Frame::NONE.inner_margin(body_margin).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(theme::SPACE_XS, theme::SPACE_XS);
                    let total = ui.available_width();
                    let (pick_w, stop_w) = if moving.is_empty() {
                        (total, 0.0)
                    } else {
                        let half = ((total - theme::SPACE_XS) * 0.5).floor();
                        (half, total - theme::SPACE_XS - half)
                    };
                    let y = ui.cursor().top();
                    let x = ui.cursor().left();
                    let pick_r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(pick_w, theme::ACTION_H));
                    let (pick_label, pick_glyph, pick_tip) = if c.move_pick {
                        (
                            loc::t("hud.army.pick_cancel", "選択を取消"),
                            Glyph::Geo(theme::paint_cancel_icon),
                            HoiTooltip::new(loc::t("hud.army.tip.pick_cancel", "移動先の選択を取り消す"))
                                .line(loc::t("hud.army.tip.pick_cancel_line", "移動先を選ぶ操作をやめます"))
                                .hint(loc::t("hud.army.tip.esc_cancel", "Esc でも取り消せます")),
                        )
                    } else {
                        (
                            loc::t("hud.army.pick", "移動先を選ぶ"),
                            Glyph::Geo(widgets::paint_arrow_right_icon),
                            HoiTooltip::new(loc::t("hud.army.pick", "移動先を選ぶ"))
                                .line(loc::t("hud.army.tip.pick_line", "押したあと、地図上の県をタップして進軍させます"))
                                .hint(loc::t("hud.army.tip.pick_hint", "地図の右クリックでも直接移動を命令できます")),
                        )
                    };
                    if widgets::label_button(ui, "army_pick", &atlas, pick_r, Some(pick_glyph), &pick_label, c.move_pick, false, pick_tip) {
                        actions.push(if c.move_pick { InspectorAction::CancelMovePick } else { InspectorAction::PickMoveTarget });
                    }
                    if !moving.is_empty() {
                        let stop_r = Rect::from_min_size(Pos2::new(pick_r.right() + theme::SPACE_XS, y), Vec2::new(stop_w, theme::ACTION_H));
                        let tip = HoiTooltip::new(loc::t("hud.army.tip.stop_title", "移動を中止"))
                            .summary(loc::tf("hud.army.tip.marching", "{n} 部隊が進軍中", &[("n", &moving.len().to_string())]), theme::DANGER)
                            .line(loc::t("hud.army.tip.stop_line", "選択中の部隊の進軍計画を取り消してその場に停止させます"));
                        if widgets::label_button(ui, "army_stop", &atlas, stop_r, Some(Glyph::Geo(widgets::paint_stop_icon)), &loc::t("hud.army.stop", "停止"), false, true, tip) {
                            match moving.as_slice() {
                                [only] if c.commandable.len() == 1 => actions.push(InspectorAction::StopUnit(*only)),
                                _ => actions.push(InspectorAction::StopSelected),
                            }
                        }
                    }
                    ui.allocate_space(Vec2::new(total, theme::ACTION_H));
                    if c.move_pick {
                        let hint = widgets::snap_rect(widgets::full_width_rect(ui, theme::PICK_HINT_H));
                        ui.painter().rect_filled(hint, CornerRadius::ZERO, theme::SURFACE_SUNK);
                        widgets::paint_text_center(
                            ui.painter(),
                            hint,
                            &loc::t("hud.army.pick_hint", "地図で行き先をタップ（Esc で取消）"),
                            &theme::small(),
                            theme::TEXT_PRIMARY,
                        );
                    }
                });
            } else if !selected.is_empty() {
                egui::Frame::NONE.inner_margin(body_margin).show(ui, |ui| {
                    let note = widgets::snap_rect(widgets::full_width_rect(ui, theme::MIN_TOUCH));
                    ui.painter().rect_filled(note, CornerRadius::ZERO, theme::SURFACE_SUNK);
                    widgets::paint_text_center(ui.painter(), note, &loc::t("hud.army.foreign", "他国の部隊です（閲覧のみ）"), &theme::small(), theme::TEXT_SECONDARY);
                });
            } else {
                // ボタンが無いときの下余白だけ詰める (リストの下マージンで足りる)
            }
        });
    });

    actions
}

/// 入口のタッチの結果をパネルのアクションにする (タップ = 固定、ホバー = プレビュー)。
fn push_inspector_inspect(actions: &mut Vec<InspectorAction>, t: &widgets::Touch, page: InspectPage) {
    if t.fired {
        actions.push(InspectorAction::Inspect(page));
    } else if t.hovered && !t.pressed {
        actions.push(InspectorAction::Hover(page));
    }
}

/// 軍パネルの攻撃見通し 1 行 (`攻撃見通し … 必要 55.0 / 自軍 100.0 有利`)。修正値のあるシナリオではタップで内訳カード。
fn outlook_row(ui: &mut egui::Ui, world: &World, pv: AttackPreview, actions: &mut Vec<InspectorAction>) {
    let (verdict, color, pct) = attack_preview_parts(pv);
    let detail = loc::tf("hud.outlook.row_detail", "必要 {required} / 自軍 {own}", &[("required", &format_fixed1(pv.required)), ("own", &format_fixed1(pv.own_strength))]);
    let mut tip = HoiTooltip::new(loc::t("hud.outlook.title", "攻撃見通し"))
        .summary(verdict.clone(), color)
        .line(loc::tf("hud.outlook.tip_line1", "自軍選択 {own} / 必要兵力 {required}", &[("own", &format_fixed1(pv.own_strength)), ("required", &format_fixed1(pv.required))]))
        .line(loc::tf("hud.outlook.tip_line2", "敵兵力 {enemy} / 防御 +{pct}%", &[("enemy", &format_fixed1(pv.enemy_strength)), ("pct", &pct.to_string())]))
        .note(loc::t("hud.outlook.tip_note", "必要兵力は乱数の振れ幅を 0 とみなした、攻め勝つのに要る兵力です"));
    let kind = if super::has_breakdowns(world) {
        tip = tip.hint(loc::t("hud.outlook.tip_hint", "タップで攻撃・防御の修正値の内訳を開く"));
        TouchKind::Inspect
    } else {
        TouchKind::Reference
    };
    egui::Frame::NONE.inner_margin(egui::Margin { left: 4, right: 4, top: 0, bottom: 4 }).show(ui, |ui| {
        let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
        let t = widgets::touch(ui, rect, "army_outlook", tip, kind);
        // 内訳を開ける (修正値のある) シナリオだけ「押せる行」(②): ホバーで白地 + 右端に `›`。それ以外は静かな 1 行。
        let interactive = kind == TouchKind::Inspect;
        let painter = ui.painter();
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme::SURFACE_SUNK);
        if interactive && (t.hovered || t.pressed) {
            widgets::paint_row_hover(painter, rect);
        }
        let value_right = paint_row_chevron(painter, rect, interactive, t.hovered || t.pressed);
        let label_w = widgets::paint_text_left(painter, rect, rect.left() + theme::SPACE_SM, &loc::t("hud.outlook.title", "攻撃見通し"), &theme::body(), theme::TEXT_SECONDARY);
        let mono = theme::mono();
        let verdict_w = widgets::text_width(painter, &verdict, &mono);
        widgets::paint_text_right(painter, rect, value_right, &verdict, &mono, color);
        let (x0, x1) = (rect.left() + 2.0 * theme::SPACE_SM + label_w, value_right - theme::SPACE_SM - verdict_w);
        if x1 - x0 > theme::MIN_TOUCH {
            let g = widgets::layout_truncated(painter, &detail, &theme::small(), theme::TEXT_SECONDARY, x1 - x0);
            let pos = Pos2::new(x1 - g.size().x, rect.center().y - g.size().y * 0.5);
            painter.galley(widgets::snap_pos(pos), g, theme::TEXT_SECONDARY);
        }
        if interactive {
            let page = InspectPage::Breakdown(super::breakdown::outlook_state(world, pv.attacker, pv.defender, pv.province));
            push_inspector_inspect(actions, &t, page);
        }
    });
}

fn paint_combat_strip(
    ui: &mut egui::Ui,
    atlas: &PictogramAtlas,
    world: &World,
    battle: &Battle,
    mode: UiMode,
    actions: &mut Vec<InspectorAction>,
) {
    let atk = battles::total_strength(world, &battle.attackers);
    let def = battles::total_strength(world, &battle.defenders);
    let elapsed = battles::format_elapsed_short(world, world.clock().tick.saturating_sub(battle.start_tick));
    let pct = battles::battle_progress_pct(world, battle);
    egui::Frame::NONE.inner_margin(egui::Margin { left: 4, right: 4, top: 0, bottom: 4 }).show(ui, |ui| {
        let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::COMBAT_STRIP_H));
        widgets::paint_bw_cell(ui.painter(), rect, theme::DANGER, 1.5);
        let top = Rect::from_min_size(rect.min + Vec2::new(theme::SPACE_SM, theme::SPACE_XS), Vec2::new(rect.width() - 2.0 * theme::SPACE_SM, 24.0));
        let f = theme::mono();
        let painter = ui.painter();

        // 左: 攻撃側 (青)
        let ic_l = Rect::from_center_size(Pos2::new(top.left() + 8.0, top.center().y), Vec2::splat(16.0));
        icons::paint_icon(painter, atlas, Picto::Swords, ic_l, theme::ACCENT);
        widgets::paint_text_left(painter, top, ic_l.right() + theme::SPACE_XS, &format_fixed1(atk), &f, theme::ACCENT);

        // 中央: 時計 + 経過
        let f_t = theme::mono_small();
        let tw = widgets::text_width(painter, &elapsed, &f_t);
        let clk_x = top.center().x - (12.0 + theme::SPACE_XS + tw) * 0.5;
        let clk_r = Rect::from_center_size(Pos2::new(clk_x + 6.0, top.center().y), Vec2::splat(12.0));
        widgets::paint_clock_icon(painter, clk_r, theme::TEXT_PRIMARY);
        widgets::paint_text_left(painter, top, clk_r.right() + theme::SPACE_XS, &elapsed, &f_t, theme::TEXT_PRIMARY);

        // 右: 防御側 (赤)
        let ic_r = Rect::from_center_size(Pos2::new(top.right() - 8.0, top.center().y), Vec2::splat(16.0));
        icons::paint_icon(painter, atlas, Picto::Shield, ic_r, theme::DANGER);
        widgets::paint_text_right(painter, top, ic_r.left() - theme::SPACE_XS, &format_fixed1(def), &f, theme::DANGER);

        // 綱引きバー (青 / 赤 + 中央 50% ティック)
        let bar = Rect::from_min_max(
            Pos2::new(top.left(), rect.bottom() - 16.0),
            Pos2::new(top.right(), rect.bottom() - theme::SPACE_SM),
        );
        let ratio = (pct as f32 / 100.0).clamp(0.05, 0.95);
        let split_x = widgets::snap(bar.left() + bar.width() * ratio);
        painter.rect_filled(Rect::from_min_max(bar.min, Pos2::new(split_x, bar.max.y)), CornerRadius::ZERO, theme::ACCENT);
        painter.rect_filled(Rect::from_min_max(Pos2::new(split_x, bar.min.y), bar.max), CornerRadius::ZERO, theme::DANGER);
        painter.rect_stroke(bar, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
        let mid_bar = Rect::from_center_size(bar.center(), Vec2::new(2.0, bar.height() + 2.0));
        painter.rect_filled(mid_bar, CornerRadius::ZERO, theme::BORDER);

        // 3 領域のホバー / タップ領域 (攻撃側・戦況・防御側)
        let x1 = rect.left() + rect.width() * 0.34;
        let x2 = rect.left() + rect.width() * 0.66;
        let z_atk = Rect::from_min_max(rect.min, Pos2::new(x1, rect.bottom()));
        let z_mid = Rect::from_min_max(Pos2::new(x1, rect.top()), Pos2::new(x2, rect.bottom()));
        let z_def = Rect::from_min_max(Pos2::new(x2, rect.top()), rect.max);
        // M5a: 修正値のあるシナリオでは、攻撃側・防御側の欄をタップして攻防の内訳カードを開ける。
        let owner_of = |ids: &[UnitId]| ids.first().and_then(|&id| world.unit(id)).map(|u| u.owner);
        let (atk_realm, def_realm) = (owner_of(&battle.attackers), owner_of(&battle.defenders));
        let breakdown_kind = |realm: Option<RealmId>| if super::has_breakdowns(world) && realm.is_some() { TouchKind::Inspect } else { TouchKind::Reference };
        let mut atk_tip = HoiTooltip::new(loc::t("hud.strip.atk_title", "攻撃側総戦力"))
            .icon(Picto::Swords, theme::ACCENT)
            .summary(loc::tf("hud.strip.total", "{strength}（{n} 部隊）", &[("strength", &format_fixed1(atk)), ("n", &battle.attackers.len().to_string())]), theme::ACCENT)
            .line(loc::t("hud.strip.atk_line", "この戦場に突入している攻撃側部隊の合計兵力です"));
        let atk_kind = breakdown_kind(atk_realm);
        if atk_kind == TouchKind::Inspect {
            atk_tip = atk_tip.hint(loc::t("hud.outlook.tip_hint", "タップで攻撃・防御の修正値の内訳を開く"));
        }
        let t_atk = widgets::touch(ui, z_atk, "cstrip_atk", atk_tip, atk_kind);
        if let (Some(r), true) = (atk_realm, atk_kind == TouchKind::Inspect) {
            let state = BreakdownState::new(BreakdownTarget::of(r, gsg_core::ModifierKind::UnitAttack)).with_peer(def_realm).at_site(battle.province, def_realm);
            push_inspector_inspect(actions, &t_atk, InspectPage::Breakdown(state));
        }
        widgets::touch(
            ui,
            z_mid,
            "cstrip_mid",
            HoiTooltip::new(loc::t("hud.strip.status_title", "戦況"))
                .summary(loc::tf("hud.strip.status_summary", "攻撃側 {pct}% / 防御側 {def}%", &[("pct", &pct.to_string()), ("def", &100u8.saturating_sub(pct).to_string())]), theme::TEXT_PRIMARY)
                .line(loc::tf("hud.strip.battlefield", "戦場: {place}", &[("place", &province_display(world, battle.province, mode))]))
                .line(loc::tf("hud.battle.elapsed", "経過時間: {elapsed}", &[("elapsed", &elapsed)]))
                .note(loc::t("hud.strip.status_note", "青い範囲が攻撃側、赤い範囲が防御側の戦力比を表します")),
            TouchKind::Reference,
        );
        let mut def_tip = HoiTooltip::new(loc::t("hud.strip.def_title", "防御側総戦力"))
            .icon(Picto::Shield, theme::DANGER)
            .summary(loc::tf("hud.strip.total", "{strength}（{n} 部隊）", &[("strength", &format_fixed1(def)), ("n", &battle.defenders.len().to_string())]), theme::DANGER)
            .line(loc::tf("hud.strip.def_line", "この{pl}を守っている防御側部隊の合計兵力です（地形防御補正が適用されます）", &[("pl", &loc::label_province(world))]));
        let def_kind = breakdown_kind(def_realm);
        if def_kind == TouchKind::Inspect {
            def_tip = def_tip.hint(loc::t("hud.outlook.tip_hint", "タップで攻撃・防御の修正値の内訳を開く"));
        }
        let t_def = widgets::touch(ui, z_def, "cstrip_def", def_tip, def_kind);
        if let (Some(r), true) = (def_realm, def_kind == TouchKind::Inspect) {
            let state = BreakdownState::new(BreakdownTarget::of(r, gsg_core::ModifierKind::UnitDefense)).with_peer(atk_realm).at_site(battle.province, def_realm);
            push_inspector_inspect(actions, &t_def, InspectPage::Breakdown(state));
        }
    });
}

/// 編成ボタン 1 行 (アイコン + ラベル + 右端に費用)。押されたら `true`。
fn recruit_button(
    ui: &mut egui::Ui,
    atlas: &PictogramAtlas,
    salt: impl std::hash::Hash + std::fmt::Debug,
    picto: Picto,
    label: &str,
    cost_txt: &str,
    tip: HoiTooltip,
) -> bool {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::ACTION_H));
    let t = widgets::touch(ui, rect, salt, tip, TouchKind::Action);
    let look = widgets::cell_look(false, false, t.hovered || t.pressed);
    let painter = ui.painter();
    widgets::paint_cell(painter, rect, look);
    let ic_sz = widgets::GLYPH_PX;
    let ic = Rect::from_center_size(Pos2::new(rect.left() + theme::SPACE_SM + ic_sz * 0.5, rect.center().y), Vec2::splat(ic_sz));
    icons::paint_icon(painter, atlas, picto, ic, look.fg);
    widgets::paint_text_left(painter, rect, ic.right() + theme::SPACE_SM, label, &theme::body(), look.fg);
    let cost_w = widgets::text_width(painter, cost_txt, &theme::mono());
    widgets::paint_text_right(painter, rect, rect.right() - theme::SPACE_SM, cost_txt, &theme::mono(), look.fg);
    let sup = Rect::from_center_size(
        Pos2::new(rect.right() - theme::SPACE_SM - cost_w - theme::SPACE_XS - 8.0, rect.center().y),
        Vec2::splat(16.0),
    );
    icons::paint_icon(painter, atlas, Picto::Supply, sup, theme::POSITIVE);
    t.fired
}

/// 静かな非活性行 (④): `SURFACE_SUNK` 塗り + `TEXT_SECONDARY` 文字。枠は付けない (赤枠・黒枠にしない)。
/// 折り返して途切れさせず、最小 32 px。
fn quiet_note(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, text: &str, tip: HoiTooltip) {
    let width = ui.available_width();
    let g = ui.painter().layout(text.to_string(), theme::small(), theme::TEXT_SECONDARY, width - 2.0 * theme::SPACE_SM);
    let h = widgets::ceil4(g.size().y + 2.0 * theme::SPACE_SM).max(theme::MIN_TOUCH);
    let note = widgets::snap_rect(widgets::full_width_rect(ui, h));
    widgets::touch(ui, note, salt, tip, TouchKind::Reference);
    ui.painter().rect_filled(note, CornerRadius::ZERO, theme::SURFACE_SUNK);
    let pos = Pos2::new(note.left() + theme::SPACE_SM, note.center().y - g.size().y * 0.5);
    ui.painter().galley(widgets::snap_pos(pos), g, theme::TEXT_SECONDARY);
}

/// 編成できない理由の注記 (`部隊編成: 物資が足りません (必要 60.0 / 現在 13.2)`)。
fn recruit_blocked_note(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, reason: &str) {
    let tip = HoiTooltip::new(loc::t("hud.recruit.cant", "編成不可"))
        .icon(Picto::Helmet, theme::TEXT_SECONDARY)
        .note(reason.to_string())
        .line(loc::t("hud.recruit.cant_line", "条件を満たすと部隊を編成できます"));
    quiet_note(ui, salt, reason, tip);
}

/// 停戦中の相手の県を選んだときの行 (宣戦ボタンの代わり。押せない理由を残り日数つきで常に見せる)。
fn truce_note(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, text: &str, tip: HoiTooltip) {
    quiet_note(ui, salt, text, tip);
}

// ---- 3. 左下: 県ビュー (`bottom: 0, left: 0, width: 280`。この県の事実だけ) ----

/// 県パネルの仕事の行 (アイコン・画面に出す名前・進行中の数か始められる数・`›`)。タップされたら `true`。
fn projects_row(ui: &mut egui::Ui, atlas: &PictogramAtlas, title: &str, running: usize, startable: usize) -> bool {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
    let value = super::projects::row_value(running, startable);
    let tip = HoiTooltip::new(title.to_string())
        .icon(Picto::Progress, theme::TEXT_PRIMARY)
        .summary(value.clone(), theme::TEXT_PRIMARY)
        .hint(loc::t("projects.open_hint", "タップで詳細を開く"));
    let t = widgets::touch(ui, rect, "prov_projects", tip, TouchKind::Action);
    let painter = ui.painter();
    paint_row_base(painter, rect, true, t.hovered || t.pressed, false);
    let right = paint_row_chevron(painter, rect, true, t.hovered || t.pressed);
    let x = widgets::paint_row_icon(painter, atlas, rect, Picto::Progress, theme::TEXT_PRIMARY);
    let value_w = widgets::text_width(painter, &value, &theme::mono_small());
    widgets::paint_text_right(painter, rect, right, &value, &theme::mono_small(), theme::TEXT_PRIMARY);
    let g = widgets::layout_truncated(painter, title, &theme::body(), theme::TEXT_PRIMARY, (right - value_w - theme::SPACE_SM - x).max(20.0));
    painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - g.size().y * 0.5)), g, theme::TEXT_PRIMARY);
    t.fired
}

/// 県の日収 (`物資/日`。M4d では資源ごと)。資源が無効なら `None`。
pub fn province_income_text(world: &World, prov: ProvinceId) -> Option<String> {
    world.resources_enabled().then(|| loc::tf("hud.income_per_day", "+{amounts}/日", &[("amounts", &amounts_text(world, &world.province_daily_yield(prov)))]))
}

/// 地形行の値 (`陸地（防御 +25%）`。M4d で地形が付いた県は `山地（防御 +50%）`。海域・進入不可は補正を省く)。
pub fn terrain_text(world: &World, prov: ProvinceId, kind: ProvinceKind) -> String {
    if kind == ProvinceKind::Land {
        let label = world.province_terrain(prov).map_or_else(|| province_kind_label(kind).to_string(), loc::terrain_name);
        let def_b = world.province_defender_bonus(prov);
        let pct = ((def_b.raw() - Fixed::ONE.raw()) * 100 / Fixed::SCALE).max(0);
        loc::tf("hud.terrain.defense", "{label}（防御 +{pct}%）", &[("label", &label), ("pct", &pct.to_string())])
    } else {
        province_kind_label(kind).to_string()
    }
}

/// 押せる行 (②) の背景: ホバーで `SURFACE_BG` に浮かせ、極薄の区切り線を引く。
/// 開いている内訳の行 (`active`) は選択行と同じ左端の黒バー付き。
fn paint_row_base(painter: &egui::Painter, rect: Rect, interactive: bool, hovered: bool, active: bool) {
    if interactive && active {
        widgets::paint_selected_row_frame(painter, rect);
    } else {
        if interactive && hovered {
            widgets::paint_row_hover(painter, rect);
        }
        widgets::paint_row_divider(painter, rect);
    }
}

/// 押せる行の右端のシェブロン `›` を描き、値を描ける右端 (`right`) を返す。押せない行は右端をそのまま返す。
fn paint_row_chevron(painter: &egui::Painter, rect: Rect, interactive: bool, hot: bool) -> f32 {
    let right = rect.right() - theme::SPACE_SM;
    if !interactive {
        return right;
    }
    let color = if hot { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY };
    widgets::paint_chevron_right(painter, rect, right, color);
    right - widgets::CHEVRON_SLOT
}

/// 県パネルの要所の行 (`要所 [★] 首都・大都市`、臨時首都なら `[☆] 臨時首都`)。`tappable` なら右端に `›` を添えてタップできる
/// (内訳カードを開く / ホバーでプレビュー)。
fn landmark_row(ui: &mut egui::Ui, atlas: &PictogramAtlas, entries: &[LandmarkEntry], tappable: bool, active: bool) -> widgets::Touch {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
    let names = entries.iter().map(|e| e.label.as_str()).collect::<Vec<_>>().join(&list_sep());
    let mut tip = HoiTooltip::new(loc::t("hud.landmark.title", "要所"))
        .summary(names.clone(), theme::TEXT_PRIMARY)
        .line(loc::t("hud.landmark.line", "この場所が持つ特別な役割です。支配している陣営の数値に修正値が加わります"));
    if entries.iter().any(|e| e.icon == Some(landmarks::TEMPORARY_CAPITAL_ICON)) {
        tip = tip.line(super::loc::t(
            "temporary_capital.rule",
            "首都を失うと、残った県で最も重要な県（勝利点が最大）が臨時首都になります。本来の首都を取り返すと戻ります",
        ));
    }
    let kind = if tappable {
        tip = tip.hint(loc::t("hud.landmark.hint", "タップで効果の内訳を開く"));
        TouchKind::Inspect
    } else {
        TouchKind::Reference
    };
    let t = widgets::touch(ui, rect, "prov_landmark", tip, kind);
    let painter = ui.painter();
    let hot = t.hovered || t.pressed || active;
    paint_row_base(painter, rect, tappable, t.hovered || t.pressed, active);
    let value_right = paint_row_chevron(painter, rect, tappable, hot);
    let fg = theme::TEXT_PRIMARY;
    let mut x = rect.left() + theme::SPACE_SM + if tappable && active { theme::SELECT_BAR_W } else { 0.0 };
    x += widgets::paint_text_left(painter, rect, x, &loc::t("hud.landmark.title", "要所"), &theme::body(), theme::TEXT_SECONDARY) + theme::SPACE_XS;
    for icon in entries.iter().filter_map(|e| e.icon) {
        let ic = Rect::from_center_size(Pos2::new(x + widgets::GLYPH_PX * 0.5, rect.center().y), Vec2::splat(widgets::GLYPH_PX));
        icons::paint_icon(painter, atlas, icon, ic, fg);
        x += widgets::GLYPH_PX + theme::SPACE_XS;
    }
    let g = widgets::layout_truncated(painter, &names, &theme::body(), fg, (value_right - x - theme::SPACE_XS).max(20.0));
    let pos = Pos2::new(value_right - g.size().x, rect.center().y - g.size().y * 0.5);
    painter.galley(widgets::snap_pos(pos), g, fg);
    t
}

/// `label … value` の 32 px 行。`interactive` なら (タップで内訳や選択が動く行) 右端に `›` を添え、
/// ホバーで `SURFACE_BG` に浮かせる。どの行も区切りは極薄の水平線だけ (黒い箱にしない)。タップされたら `true`。
#[allow(clippy::too_many_arguments)]
fn info_row(
    ui: &mut egui::Ui,
    salt: &str,
    label: &str,
    value: &str,
    value_color: Color32,
    kind: TouchKind,
    interactive: bool,
    tip: HoiTooltip,
) -> bool {
    let t = info_row_touch(ui, salt, label, value, value_color, kind, interactive, tip);
    t.fired && kind == TouchKind::Action
}

/// [`info_row`] の、タップ・ホバーの結果をそのまま返す版 (インスペクトカードの入口が使う)。
#[allow(clippy::too_many_arguments)]
fn info_row_touch(
    ui: &mut egui::Ui,
    salt: &str,
    label: &str,
    value: &str,
    value_color: Color32,
    kind: TouchKind,
    interactive: bool,
    tip: HoiTooltip,
) -> widgets::Touch {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
    let t = widgets::touch(ui, rect, salt, tip, kind);
    let painter = ui.painter();
    paint_row_base(painter, rect, interactive, t.hovered || t.pressed, false);
    let value_right = paint_row_chevron(painter, rect, interactive, t.hovered || t.pressed);
    widgets::paint_text_left(painter, rect, rect.left() + theme::SPACE_SM, label, &theme::body(), theme::TEXT_SECONDARY);
    let used = widgets::text_width(painter, label, &theme::body());
    let g = widgets::layout_truncated(
        painter,
        value,
        &theme::mono(),
        value_color,
        (value_right - rect.left() - 2.0 * theme::SPACE_SM - used).max(20.0),
    );
    let pos = Pos2::new(value_right - g.size().x, rect.center().y - g.size().y * 0.5);
    painter.galley(widgets::snap_pos(pos), g, value_color);
    t
}

pub fn province_panel(ctx: &egui::Context, c: &InspectorCtx<'_>) -> Vec<InspectorAction> {
    let mut actions = Vec::new();
    let world = c.world;
    let Some(p) = world.province(c.selected).filter(|_| c.selected.0 != 0) else {
        return actions;
    };

    let atlas = icons::atlas(ctx);
    let gfx = gfx::current(ctx);
    let title = province_display(world, p.id, c.mode);
    let state = p.state_id.and_then(|sid| world.state(sid));
    let sub = state.map_or_else(|| province_kind_label(p.kind), loc::state_name_of);
    let panel_w = left_panel_width(c.compact);
    let (anchor, offset) = if c.compact {
        (egui::Align2::LEFT_TOP, egui::vec2(0.0, theme::LEFT_TOP))
    } else {
        (egui::Align2::LEFT_BOTTOM, egui::vec2(0.0, 0.0))
    };

    hud_area(ctx, province_panel_id(), anchor, offset).show(ctx, |ui| {
        widgets::bw_panel_frame().show(ui, |ui| {
            ui.set_width(panel_w - 2.0 * theme::PANEL_BORDER_WIDTH);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            if widgets::window_header(ui, &atlas, None, &title, Some(&sub), "prov_close", &loc::t("hud.prov.close", "選択を解除 (Esc)")) {
                actions.push(InspectorAction::CloseProvince);
            }
            egui::Frame::NONE.inner_margin(egui::Margin { left: 4, right: 4, top: 0, bottom: 4 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let owner = world.province_owner(p.id);
                let holder = p.controller.unwrap_or(owner);
                let p_act = province_action(world, c.player, p.id);
                // M5a: 要所 (首都・大都市などの州タグ)。圧縮レイアウトでは行が増えるぶん地形の写真を省く。
                let tags = if p.kind == ProvinceKind::Land { landmarks::panel_landmarks(world, p.id) } else { Vec::new() };
                // M5a Step 4: 勝利点のあるシナリオでは、陸地の県に勝利点の行 (0 でも出す。選ぶたびに高さが変わらないように)。
                let show_vp = p.kind == ProvinceKind::Land && landmarks::has_victory_points(world);

                // 所有国の行から駐留部隊の行まで。圧縮レイアウトで画面に収まらないときは、ここだけをスクロールする
                // (見出しと行動の段は常に見える)。
                let rows = |ui: &mut egui::Ui, actions: &mut Vec<InspectorAction>| {
                    // 1. 所有国行 (32): 国旗 + 国名 (占領時は（占領）)、交戦中のみ右端に赤バッジ
                    if !p.kind.is_water() && (p.kind == ProvinceKind::Land || holder.0 != 0) {
                        let own_r = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
                        let holder_name = realm_display(world, holder, c.mode);
                        let mut own_tip = HoiTooltip::new(loc::tf("hud.prov.controller", "実効支配国: {name}", &[("name", &holder_name)]))
                            .icon(Picto::Flag, theme::TEXT_PRIMARY)
                            .line(loc::tf("hud.prov.controller_line", "この{pl}を現在支配している陣営です", &[("pl", &loc::label_province(world))]));
                        let mut own_name = holder_name.clone();
                        if is_occupied(world, p) {
                            own_name.push_str(&loc::t("hud.prov.occupied_suffix", "（占領）"));
                            own_tip = own_tip.note(loc::tf("hud.prov.original_owner", "本来の領有国: {realm}", &[("realm", &realm_display(world, owner, c.mode))]));
                        }
                        let nation = (holder.0 != 0).then(|| world.top_realm(holder));
                        let kind = if nation.is_some() {
                            own_tip = own_tip.hint(loc::t("nview.open_hint", "タップで国の情報を開く"));
                            TouchKind::Action
                        } else {
                            TouchKind::Reference
                        };
                        let row_touch = widgets::touch(ui, own_r, "prov_owner", own_tip, kind);
                        if let Some(r) = nation.filter(|_| row_touch.fired) {
                            actions.push(InspectorAction::OpenNation(r));
                        }
                        let painter = ui.painter();
                        if nation.is_some() && (row_touch.hovered || row_touch.pressed) {
                            widgets::paint_row_hover(painter, own_r);
                        }
                        widgets::paint_row_divider(painter, own_r);
                        // 押せる行は右端に `›`。状態のバッジはその左へ寄せる。
                        let badge_right = paint_row_chevron(painter, own_r, nation.is_some(), row_touch.hovered);
                        let flag_r = Rect::from_center_size(Pos2::new(own_r.left() + theme::SPACE_SM + 12.0, own_r.center().y), Vec2::new(24.0, 16.0));
                        let holder_flag = world.realm(holder).and_then(|r| gfx.flag(&r.tag));
                        widgets::paint_realm_flag_tex(painter, flag_r, realm_color(world, holder), holder.0, holder_flag);
                        let at_war = matches!(p_act, ProvinceAction::AtWar { .. });
                        let allied = matches!(p_act, ProvinceAction::Allied { .. });
                        let badge_w = if at_war || allied { 24.0 * theme::U } else { 0.0 };
                        let name_g = widgets::layout_truncated(
                            painter,
                            &own_name,
                            &theme::body(),
                            theme::TEXT_PRIMARY,
                            (badge_right - badge_w - (flag_r.right() + theme::SPACE_SM)).max(20.0),
                        );
                        painter.galley(
                            widgets::snap_pos(Pos2::new(flag_r.right() + theme::SPACE_SM, own_r.center().y - name_g.size().y * 0.5)),
                            name_g,
                            theme::TEXT_PRIMARY,
                        );
                        if let ProvinceAction::AtWar { with } = &p_act {
                            let badge_r = Rect::from_center_size(
                                Pos2::new(badge_right - 40.0, own_r.center().y),
                                Vec2::new(80.0, theme::BADGE_H),
                            );
                            let tip = HoiTooltip::new(loc::t("hud.dip.at_war", "交戦中"))
                                .icon(Picto::Swords, theme::DANGER)
                                .summary(loc::tf("hud.prov.at_war_with", "{realm}と戦争状態", &[("realm", &realm_display(world, *with, c.mode))]), theme::DANGER)
                                .line(loc::t("hud.prov.at_war_line", "自軍の部隊を進軍させて占領できます"));
                            widgets::touch(ui, badge_r, "prov_atwar", tip, TouchKind::Reference);
                            // 押せない状態タグ (③): 枠なし。赤いドット + 赤文字だけ。
                            widgets::paint_status_dot_tag(ui.painter(), badge_r, &loc::t("hud.dip.at_war", "交戦中"), theme::DANGER);
                        }
                        if let ProvinceAction::Allied { with } = &p_act {
                            let badge_r = Rect::from_center_size(
                                Pos2::new(badge_right - 40.0, own_r.center().y),
                                Vec2::new(80.0, theme::BADGE_H),
                            );
                            widgets::touch(ui, badge_r, "prov_allied", super::diplomacy::allied_tip(&realm_display(world, *with, c.mode)), TouchKind::Reference);
                            widgets::paint_status_dot_tag(ui.painter(), badge_r, &loc::t("hud.dip.allied", "同盟中"), theme::ACCENT);
                        }
                    }

                    // 1b. 要所 (M5a): タグの名前とピクトグラム。支配者がいればタップで効果の内訳を開く。
                    if !tags.is_empty() {
                        let state = (holder.0 != 0)
                            .then(|| landmarks::landmark_target(world, p.id, holder))
                            .flatten()
                            .map(BreakdownState::new);
                        let active = state.is_some_and(|s| c.breakdown.is_some_and(|b| b.target == s.target));
                        let t = landmark_row(ui, &atlas, &tags, state.is_some(), active);
                        if let Some(s) = state {
                            push_inspector_inspect(actions, &t, InspectPage::Breakdown(s));
                        }
                    }

                    // 1c. 勝利点 (M5a Step 4): 臨時首都を選ぶときの重要度。タップ先は無く、値はそのまま見える。
                    if show_vp {
                        let vp = world.province_victory_points(p.id);
                        let pl = &loc::label_province(world);
                        let tip = HoiTooltip::new(landmarks::victory_points_label())
                            .summary(vp.to_string(), theme::TEXT_PRIMARY)
                            .line(loc::tf("hud.prov.vp_line", "この{pl}の重要度です。首都を失った陣営は、残った{pl}で勝利点が最大のものが臨時首都になります", &[("pl", pl)]))
                            .line(loc::t("hud.prov.vp_tie", "同じ点なら番号の小さい方です"));
                        info_row(ui, "prov_vp", &landmarks::victory_points_label(), &vp.to_string(), theme::TEXT_PRIMARY, TouchKind::Reference, false, tip);
                    }

                    // 2. 県情報 3 行 (日収・地形・駐留)
                    if p.kind == ProvinceKind::Land && holder.0 != 0 {
                        if let Some(income) = province_income_text(world, p.id) {
                            // M5a: 収入に効く修正値があるシナリオでは、タップで支配国の収入の内訳カード。
                            let income_state = world
                                .modifiers()
                                .affects(gsg_core::ModifierKind::ResourceIncome)
                                .then(|| {
                                    // M7c-2: 県の産出に効く修正値があるシナリオでは、この県の産出の内訳 (支配国の収入へは
                                    // カードの中から進む)。
                                    BreakdownState::new(if world.modifiers().has_place_income() {
                                        BreakdownTarget::province_income(holder, p.id, ResourceId::MAIN)
                                    } else {
                                        BreakdownTarget::income(holder, ResourceId::MAIN)
                                    })
                                });
                            let mut income_tip = HoiTooltip::new(loc::tf("hud.prov.income_title", "この{pl}の日次収入", &[("pl", &loc::label_province(world))]))
                                .icon(Picto::Supply, theme::POSITIVE)
                                .summary(income.clone(), theme::POSITIVE)
                                .line(loc::tf("hud.prov.income_line", "この{pl} 1 つが生み出す 1 日あたりの資源収入です", &[("pl", &loc::label_province(world))]));
                            let kind = if income_state.is_some() {
                                income_tip = income_tip.hint(if world.modifiers().has_place_income() {
                                    loc::t("hud.prov.income_hint_local", "タップで産出の内訳を開く")
                                } else {
                                    loc::t("hud.prov.income_hint", "タップで支配国の収入の内訳を開く")
                                });
                                TouchKind::Inspect
                            } else {
                                TouchKind::Reference
                            };
                            let t = info_row_touch(ui, "prov_income", &loc::t("hud.prov.income_label", "日収"), &income, theme::POSITIVE, kind, income_state.is_some(), income_tip);
                            if let Some(s) = income_state {
                                push_inspector_inspect(actions, &t, InspectPage::Breakdown(s));
                            }
                        }
                    }
                    // 2b. M7c-2: シナリオが宣言した数値。1 つならその値、2 つ以上なら件数。タップで一覧。
                    let stats = super::breakdown::province_stats(world, p.id, c.mode);
                    if !stats.is_empty() {
                        let value = match stats[..] {
                            [(id, key)] => super::breakdown::stat_value_text(world, id, world.stat_value(id, key).unwrap_or(Fixed::ZERO)),
                            _ => loc::tf("hud.prov.stats_count", "{n} 項目", &[("n", &stats.len().to_string())]),
                        };
                        let label = match stats[..] {
                            [(id, _)] => world.modifiers().stat(id).map(super::breakdown::stat_name).unwrap_or_default(),
                            _ => super::breakdown::stats_label(),
                        };
                        let tip = HoiTooltip::new(super::breakdown::stats_label())
                            .line(loc::tf("hud.prov.stats_line", "この{pl}と、属する{state}・支配国の数値です", &[("pl", &loc::label_province(world)), ("state", &loc::label_state(world))]))
                            .hint(loc::t("hud.prov.stats_hint", "タップで一覧と内訳を開く"));
                        let t = info_row_touch(ui, "prov_stats", &label, &value, theme::TEXT_PRIMARY, TouchKind::Inspect, true, tip);
                        push_inspector_inspect(actions, &t, InspectPage::Stats { province: p.id });
                    }
                    // 2c. M7d-1: この県とそのステートが対象の仕事。始めるものも進んでいるものも無ければ出さない。
                    let works = super::projects::province_counts(world, c.player, p.id);
                    if let Some((running, startable)) = works {
                        let title = super::projects::title(world);
                        if projects_row(ui, &atlas, &title, running, startable) {
                            actions.push(InspectorAction::OpenProjects(super::projects::Place::Province(p.id)));
                        }
                    }
                    // 2d. M7d-2: この県とステートの施設。定義が無いか、レベルも枠も無ければ出さない。
                    let buildings = super::buildings::panel_row(world, p.id);
                    if let Some(row) = &buildings {
                        let t = super::buildings::paint_panel_row(ui, &atlas, row);
                        push_inspector_inspect(actions, &t, InspectPage::Buildings { province: p.id, player: c.player });
                    }
                    let crowded = !tags.is_empty() || show_vp || !stats.is_empty() || works.is_some() || buildings.is_some();
                    if let Some(t) = world.province_terrain(p.id).filter(|_| !(c.compact && crowded)) {
                        if let Some(tex) = gfx.terrain(&t.id) {
                            let h = if c.compact { 68.0 } else { 88.0 };
                            let row = widgets::full_width_rect(ui, h + 4.0);
                            let img_r = Rect::from_min_max(
                                Pos2::new(row.left(), row.top() + 2.0),
                                Pos2::new(row.right(), row.bottom() - 2.0),
                            );
                            gfx::paint_cover(ui.painter(), tex, img_r, Some(theme::CELL_STROKE));
                        }
                    }
                    let terrain = terrain_text(world, p.id, p.kind);
                    info_row(
                        ui,
                        "prov_terrain",
                        &loc::t("hud.prov.terrain_label", "地形"),
                        &terrain,
                        theme::TEXT_PRIMARY,
                        TouchKind::Reference,
                        false,
                        HoiTooltip::new(loc::t("hud.prov.terrain_title", "地形と防御補正"))
                            .icon(Picto::MapTer, theme::TEXT_PRIMARY)
                            .summary(terrain.clone(), theme::TEXT_PRIMARY)
                            .line(if p.kind == ProvinceKind::Land {
                                loc::tf("hud.prov.terrain_line", "この{pl}で防御側として戦う部隊に加算される戦闘力補正です", &[("pl", &loc::label_province(world))])
                            } else {
                                loc::t("hud.prov.terrain_none", "この地形には陸戦の防御補正がありません")
                            }),
                    );
                    if !p.kind.is_water() && holder.0 != 0 {
                        let battle = world.battle_at(p.id);
                        let garrison = world.units_at(p.id).count();
                        if let Some(b) = battle {
                            let pct = battles::battle_progress_pct(world, b);
                            let value = loc::tf("hud.prov.in_battle", "戦闘中 攻撃側 {pct}%", &[("pct", &pct.to_string())]);
                            if info_row(
                                ui,
                                "prov_garrison",
                                &loc::t("hud.prov.garrison_label", "駐留部隊"),
                                &value,
                                theme::DANGER,
                                TouchKind::Action,
                                true,
                                HoiTooltip::new(loc::t("hud.prov.balance_title", "戦闘の優劣"))
                                    .icon(Picto::Swords, theme::DANGER)
                                    .summary(loc::tf("hud.prov.balance_summary", "攻撃側 {pct}%", &[("pct", &pct.to_string())]), theme::DANGER)
                                    .line(loc::tf("hud.prov.balance_line", "この{pl}で進行中の戦闘の戦力比です", &[("pl", &loc::label_province(world))]))
                                    .hint(loc::tf("hud.prov.balance_hint", "タップでこの{pl}の部隊を選択", &[("pl", &loc::label_province(world))])),
                            ) {
                                actions.push(InspectorAction::SelectProvinceUnits(p.id));
                            }
                        } else {
                            let total_str: Fixed = world.units_at(p.id).map(|u| u.strength).sum();
                            let value = if garrison > 0 {
                                let s = (total_str.raw() as f32 / Fixed::SCALE as f32).round();
                                loc::tf("hud.prov.garrison_value", "{n} 部隊（兵力 {s}）", &[("n", &garrison.to_string()), ("s", &format!("{s:.0}"))])
                            } else {
                                loc::tf("hud.prov.garrison_count", "{n} 部隊", &[("n", &garrison.to_string())])
                            };
                            let mut tip = HoiTooltip::new(loc::t("hud.prov.garrison_title", "駐留部隊数"))
                                .icon(Picto::Helmet, theme::TEXT_PRIMARY)
                                .summary(value.clone(), theme::TEXT_PRIMARY)
                                .line(loc::tf("hud.prov.garrison_line", "現在この{pl}に駐留している部隊の数です", &[("pl", &loc::label_province(world))]));
                            let kind = if garrison > 0 {
                                tip = tip.hint(loc::t("hud.prov.garrison_hint", "タップで駐留部隊を選択"));
                                TouchKind::Action
                            } else {
                                TouchKind::Reference
                            };
                            if info_row(ui, "prov_garrison", &loc::t("hud.prov.garrison_label", "駐留部隊"), &value, theme::TEXT_PRIMARY, kind, garrison > 0, tip) {
                                actions.push(InspectorAction::SelectProvinceUnits(p.id));
                            }
                        }
                    }

                };
                // 圧縮レイアウトの高さ。前のフレームの (間の行, 下の段) の高さから、スクロールが要るかを決める。
                let heights_id = egui::Id::unique("gsg_province_heights");
                let prev = ui.ctx().data(|d| d.get_temp::<(f32, f32)>(heights_id)).unwrap_or_default();
                let safe = theme::safe_insets(ui.ctx());
                let room = ui.ctx().content_rect().height() - safe.top - safe.bottom - theme::LEFT_TOP
                    - theme::WIN_HEAD_H - 2.0 * theme::PANEL_BORDER_WIDTH - theme::SPACE_XS;
                let rows_h = if c.compact && prev.0 + prev.1 > room + 0.5 {
                    let out = egui::ScrollArea::vertical()
                        .id_salt(("prov_scroll", p.id))
                        .max_height((room - prev.1).max(theme::INFO_ROW_H))
                        .min_scrolled_height(theme::INFO_ROW_H)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing = Vec2::ZERO;
                            rows(ui, &mut actions);
                        });
                    out.content_size.y
                } else {
                    let top = ui.cursor().top();
                    rows(ui, &mut actions);
                    ui.cursor().top() - top
                };
                let bottom_top = ui.cursor().top();

                // 3. 行動枠 (36): 部隊編成 / 不可理由 / 宣戦布告
                match p_act {
                    ProvinceAction::Recruit { owner, options, .. } if !options.is_empty() => {
                        for (i, opt) in options.iter().enumerate() {
                            let picto = unit_type_picto(&opt.id);
                            match &opt.blocked {
                                None => {
                                    let tip = HoiTooltip::new(loc::tf("hud.recruit.title_typed", "{name}を編成", &[("name", &opt.name)]))
                                        .icon(picto, theme::TEXT_PRIMARY)
                                        .summary(loc::tf("hud.recruit.cost", "コスト: {cost}", &[("cost", &opt.cost_text)]), theme::POSITIVE)
                                        .line(super::loc::tf(
                                            "recruit.line_typed",
                                            "この{province}に{type}を 1 部隊編成します",
                                            &[("province", &loc::label_province(world)), ("type", &opt.name)],
                                        ))
                                        .hint(loc::t("hud.recruit.hint", "タップで即座に編成"));
                                    let label = loc::tf("hud.recruit.label_typed", "{name} 編成", &[("name", &opt.name)]);
                                    if recruit_button(ui, &atlas, ("prov_recruit", i), picto, &label, &opt.cost_text, tip) {
                                        actions.push(InspectorAction::Recruit { owner, province: p.id, unit_type: Some(opt.unit_type) });
                                    }
                                }
                                Some(reason) => {
                                    recruit_blocked_note(ui, ("prov_blocked", i), &format!("{}: {reason}", opt.name));
                                }
                            }
                        }
                    }
                    ProvinceAction::Recruit { owner, cost, blocked: None, .. } => {
                        let cost_txt = format_fixed1(cost);
                        let picto = unit_type_picto(&world.catalog.unit_type(UnitTypeId(0)).id);
                        let tip = HoiTooltip::new(loc::t("hud.recruit.title", "部隊編成"))
                            .icon(picto, theme::TEXT_PRIMARY)
                            .summary(loc::tf("hud.recruit.cost_res", "コスト: {res} {cost}", &[("res", &loc::label_resource(world)), ("cost", &cost_txt)]), theme::POSITIVE)
                            .line(super::loc::tf(
                                "recruit.line",
                                "この{province}に新しい部隊を 1 つ編成します",
                                &[("province", &loc::label_province(world))],
                            ))
                            .hint(loc::t("hud.recruit.hint", "タップで即座に編成"));
                        if recruit_button(ui, &atlas, "prov_recruit", picto, &loc::t("hud.recruit.title", "部隊編成"), &cost_txt, tip) {
                            actions.push(InspectorAction::Recruit { owner, province: p.id, unit_type: None });
                        }
                    }
                    ProvinceAction::Recruit { blocked: Some(reason), .. } => {
                        // 主語を補う: `部隊編成: 物資が足りません (必要 60.0 / 現在 13.2)` (理由に「編成」が入る文はそのまま)。
                        let text = if reason.contains("編成") || reason.to_lowercase().contains("recruit") {
                            reason
                        } else {
                            loc::tf("hud.recruit.blocked_prefix", "部隊編成: {reason}", &[("reason", &reason)])
                        };
                        recruit_blocked_note(ui, "prov_blocked", &text);
                    }
                    ProvinceAction::DeclareWar { target } => {
                        let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::ACTION_H));
                        let target_name = realm_display(world, target, c.mode);
                        let tip = HoiTooltip::new(loc::tf("hud.prov.declare_title", "{name}に宣戦布告", &[("name", &target_name)]))
                            .icon(Picto::Swords, theme::DANGER)
                            .line(loc::t("hud.prov.declare_line", "戦争状態に入り、この陣営の領土へ進軍できます"))
                            .note(loc::t("hud.prov.declare_note", "戦争は「外交 → 相手の国」の講和で終えられます"))
                            .hint(loc::t("hud.dip.confirm_hint", "タップで確認ダイアログを開きます"));
                        if widgets::label_button(
                            ui,
                            "prov_war_btn",
                            &atlas,
                            rect,
                            Some(Glyph::Picto(Picto::Swords)),
                            &loc::t("hud.dip.declare_war", "宣戦布告"),
                            false,
                            true,
                            tip,
                        ) {
                            actions.push(InspectorAction::DeclareWar(target));
                        }
                    }
                    ProvinceAction::Truce { with, days } => {
                        let name = realm_display(world, with, c.mode);
                        let text = loc::tf("hud.prov.truce_text", "{name}とは停戦中（あと {days} 日）", &[("name", &name), ("days", &days.to_string())]);
                        let tip = HoiTooltip::new(loc::t("hud.prov.truce_title", "停戦中"))
                            .icon(Picto::Swords, theme::TEXT_SECONDARY)
                            .summary(loc::tf("hud.dip.days_left", "あと {days} 日", &[("days", &days.to_string())]), theme::TEXT_PRIMARY)
                            .line(loc::t("hud.dip.truce_line", "講和したあとしばらくは、同じ相手へ宣戦布告できません"));
                        truce_note(ui, "prov_truce", &text, tip);
                    }
                    ProvinceAction::Allied { with } => {
                        let text = loc::t("hud.prov.allied_note", "同盟国の領土です（通行・補充できます）");
                        truce_note(ui, "prov_allied_note", &text, super::diplomacy::allied_tip(&realm_display(world, with, c.mode)));
                    }
                    ProvinceAction::AtWar { .. } | ProvinceAction::None => {}
                }

                // 4. 開発者モード専用行 (プレイヤーモードでは一切出さない)
                if c.mode.is_developer() {
                    let dev_r = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
                    let s_txt = match state {
                        Some(s) => format!("ID {} / {} / St {}", p.id, gsg_core::format_rgb_hex(&p.rgb), s.id),
                        None => format!("ID {} / {}", p.id, gsg_core::format_rgb_hex(&p.rgb)),
                    };
                    widgets::paint_text_left(ui.painter(), dev_r, dev_r.left() + theme::SPACE_SM, &s_txt, &theme::mono_small(), theme::TEXT_SECONDARY);
                }
                if c.compact {
                    let now = (rows_h, ui.cursor().top() - bottom_top);
                    if now != prev {
                        ui.ctx().data_mut(|d| d.insert_temp(heights_id, now));
                        ui.ctx().request_repaint();
                    }
                }
            });
        });
    });

    actions
}


// ---------------------------------------------------------------------------
// オーバーレイ線分 (隣接線・経路)
// ---------------------------------------------------------------------------

pub struct OverlayView<'a> {
    pub camera: &'a Camera2D,
    pub rect: Rect,
    pub map_size: (u32, u32),
}

impl OverlayView<'_> {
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
    super::anchors::anchor_uv(world, id)
}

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
    let r = Rect::from_center_size(p, egui::vec2(radius * 2.0, radius * 2.0));
    painter.rect_filled(r, theme::CORNER_RADIUS, fill);
    painter.rect_stroke(r, theme::CORNER_RADIUS, Stroke::new(1.5, MARKER_OUTLINE), StrokeKind::Inside);
}

pub fn edge_style(kind: EdgeKind) -> (Color32, f32, bool) {
    match kind {
        EdgeKind::Land => (LAND_COLOR, 2.2, false),
        EdgeKind::Strait => (STRAIT_COLOR, 2.4, true),
        EdgeKind::Canal => (CANAL_COLOR, 2.4, true),
        EdgeKind::Blocked => (LAND_COLOR, 2.2, false),
    }
}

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

/// 線分 `p0`–`p1` が `min_len` より短ければ、中点を保ったまま `min_len` に伸ばす (向きが決まらないときは横向き)。
fn extend_to_min_length(p0: Pos2, p1: Pos2, min_len: f32) -> (Pos2, Pos2) {
    let len = p0.distance(p1);
    if len >= min_len {
        return (p0, p1);
    }
    let mid = p0 + (p1 - p0) / 2.0;
    let dir = if len > 1e-3 { (p1 - p0) / len } else { egui::vec2(1.0, 0.0) };
    (mid - dir * (min_len / 2.0), mid + dir * (min_len / 2.0))
}

/// 海峡ごとの「両岸でいちばん近い海岸の画素」の組 (UV)。地図が変わったときだけ計算し直して `egui` の一時データに置く。
/// 海峡 (県の組) → 両岸の海岸点 (UV)。
type CoastMap = std::collections::BTreeMap<(ProvinceId, ProvinceId), ([f32; 2], [f32; 2])>;
type SharedCoasts = std::sync::Arc<CoastMap>;

#[derive(Clone)]
struct StraitCoasts {
    key: u64,
    links: SharedCoasts,
}

fn strait_coast_points(
    ctx: &egui::Context,
    world: &World,
) -> SharedCoasts {
    let id = egui::Id::unique("gsg_strait_coasts");
    let key = world.asset_data_hash();
    if let Some(c) = ctx.data(|d| d.get_temp::<StraitCoasts>(id)).filter(|c| c.key == key) {
        return c.links;
    }
    let links = std::sync::Arc::new(compute_strait_coasts(world));
    ctx.data_mut(|d| d.insert_temp(id, StraitCoasts { key, links: links.clone() }));
    links
}

/// 海峡でつながる 2 県について、互いにいちばん近い海岸の画素 (水に接する画素。無い県だけ隣県との境の画素) を総当たりで探す。
/// 海岸画素が多いときは間引いて計算量を抑える (線の端が数画素ずれるだけ)。
fn compute_strait_coasts(world: &World) -> CoastMap {
    use std::collections::{BTreeMap, BTreeSet};
    let graph = world.adjacency();
    let (w, h) = (world.map_width as usize, world.map_height as usize);
    let mut pairs = Vec::new();
    for from in 1..graph.centroids.len() {
        let from = ProvinceId(from as u16);
        for e in graph.neighbors(from).iter().filter(|e| e.kind == EdgeKind::Strait && e.to > from) {
            pairs.push((from, e.to));
        }
    }
    let mut out = BTreeMap::new();
    if pairs.is_empty() || w == 0 || h == 0 || world.id_grid.len() != w * h {
        return out;
    }
    let wanted: BTreeSet<u16> = pairs.iter().flat_map(|&(a, b)| [a.0, b.0]).collect();
    // 海 (id 0) や湖などの水の画素か。範囲外は水に数えない。
    let is_water = |id: u16| {
        id == 0 || world.province(ProvinceId(id)).is_some_and(|p| matches!(p.kind, ProvinceKind::Sea | ProvinceKind::Lake))
    };
    // 海岸画素 (水に 4 近傍で接する画素) を優先し、県境 (別の県に接する画素) はフォールバック用に分けて集める。
    let mut coast: BTreeMap<u16, Vec<(i32, i32)>> = BTreeMap::new();
    let mut border: BTreeMap<u16, Vec<(i32, i32)>> = BTreeMap::new();
    let grid = &world.id_grid;
    for y in 0..h {
        for x in 0..w {
            let id = grid[y * w + x];
            if !wanted.contains(&id) {
                continue;
            }
            let mut neighbors = [None; 4];
            if x > 0 {
                neighbors[0] = Some(grid[y * w + x - 1]);
            }
            if x + 1 < w {
                neighbors[1] = Some(grid[y * w + x + 1]);
            }
            if y > 0 {
                neighbors[2] = Some(grid[(y - 1) * w + x]);
            }
            if y + 1 < h {
                neighbors[3] = Some(grid[(y + 1) * w + x]);
            }
            if neighbors.iter().flatten().any(|&n| n != id && is_water(n)) {
                coast.entry(id).or_default().push((x as i32, y as i32));
            }
            let edge = x == 0 || y == 0 || x + 1 == w || y + 1 == h || neighbors.iter().flatten().any(|&n| n != id);
            if edge {
                border.entry(id).or_default().push((x as i32, y as i32));
            }
        }
    }
    // 海岸画素が 1 つも無い県 (陸封の合成テストなど) だけ、従来どおり県境の画素から選ぶ。
    for (id, pixels) in border {
        coast.entry(id).or_insert(pixels);
    }
    const MAX_PAIRS: usize = 2_000_000;
    for (a, b) in pairs {
        let (Some(pa), Some(pb)) = (coast.get(&a.0), coast.get(&b.0)) else {
            continue;
        };
        let step = ((pa.len() * pb.len()) as f64 / MAX_PAIRS as f64).sqrt().ceil().max(1.0) as usize;
        let mut best = (i64::MAX, pa[0], pb[0]);
        for &p in pa.iter().step_by(step) {
            for &q in pb.iter().step_by(step) {
                let (dx, dy) = (i64::from(p.0 - q.0), i64::from(p.1 - q.1));
                let d = dx * dx + dy * dy;
                if d < best.0 {
                    best = (d, p, q);
                }
            }
        }
        let uv = |p: (i32, i32)| [(p.0 as f32 + 0.5) / w as f32, (p.1 as f32 + 0.5) / h as f32];
        out.insert((a, b), (uv(best.1), uv(best.2)));
    }
    out
}

/// 点の並びは線分の端から決めるので、パン・ズームしても点が這わない。描いた点の数を返す。
/// 海峡の接続 (`adjacencies.json` の `strait`) を、すべてのモードで両岸のいちばん近い海岸どうしを結ぶ角ドット線で描く。
pub fn draw_strait_links(painter: &egui::Painter, view: &OverlayView<'_>, world: &World) -> usize {
    let graph = world.adjacency();
    let clip = view.clip_rect();
    let period = theme::STRAIT_DASH + theme::STRAIT_GAP;
    let coasts = strait_coast_points(painter.ctx(), world);
    let mut outlines = Vec::new();
    let mut fills = Vec::new();
    for from in 1..graph.centroids.len() {
        let from = ProvinceId(from as u16);
        for e in graph.neighbors(from).iter().filter(|e| e.kind == EdgeKind::Strait && e.to > from) {
            // 県の中心ではなく、両岸でいちばん近い海岸どうしを結ぶ (海峡を渡る短い線にする)。
            let Some(&(a, b)) = coasts.get(&(from, e.to)) else {
                continue;
            };
            for (p0, p1) in view.camera.project_uv_segment(a, b, view.rect, view.map_size) {
                // 関門・明石のように両岸がほぼ接している海峡でも見えるよう、中点から最低 3 周期ぶんへ伸ばす。
                let (p0, p1) = extend_to_min_length(p0, p1, 3.0 * period);
                let len = p0.distance(p1);
                let Some((q0, q1)) = crate::camera::clip_segment_to_rect(p0, p1, clip).filter(|_| len > period) else {
                    continue;
                };
                let dir = (p1 - p0) / len;
                let normal = egui::vec2(-dir.y, dir.x);
                // 端に半周期ずつ余白を取り、線分の中央に揃えた点だけを、見えている区間について描く。
                let count = ((len - theme::STRAIT_GAP) / period).floor().max(0.0) as i64;
                let margin = (len - count as f32 * period + theme::STRAIT_GAP) / 2.0;
                let (t0, t1) = (q0.distance(p0), q1.distance(p0));
                let first = (((t0.min(t1) - margin) / period).floor() as i64).max(0);
                let last = (((t0.max(t1) - margin) / period).ceil() as i64).min(count);
                for i in first..last {
                    let center = p0 + dir * (margin + i as f32 * period + theme::STRAIT_DASH / 2.0);
                    let quad = |half_len: f32, half_w: f32| {
                        let (l, w) = (dir * half_len, normal * half_w);
                        vec![center - l - w, center + l - w, center + l + w, center - l + w]
                    };
                    let o = theme::STRAIT_OUTLINE_WIDTH;
                    let (hl, hw) = (theme::STRAIT_DASH / 2.0, theme::STRAIT_WIDTH / 2.0);
                    outlines.push(Shape::convex_polygon(quad(hl + o, hw + o), theme::STRAIT_LINE_OUTLINE, Stroke::NONE));
                    fills.push(Shape::convex_polygon(quad(hl, hw), theme::STRAIT_LINE, Stroke::NONE));
                }
            }
        }
    }
    let drawn = fills.len();
    // 縁をすべて先に描き、点の塗りが隣の縁に隠れないようにする。
    painter.extend(outlines);
    painter.extend(fills);
    drawn
}

pub fn draw_path_overlay(painter: &egui::Painter, view: &OverlayView<'_>, world: &World, path: &PathResult) -> usize {
    let uvs: Vec<[f32; 2]> = path.provinces.iter().filter_map(|&p| centroid(world, p)).collect();
    if uvs.len() != path.provinces.len() || uvs.is_empty() {
        return 0;
    }
    let segs: Vec<(Pos2, Pos2)> = uvs.windows(2).flat_map(|w| view.segments(w[0], w[1])).collect();
    for &(p0, p1) in &segs {
        painter.line_segment([p0, p1], Stroke::new(6.0, HALO));
    }
    for &(p0, p1) in &segs {
        painter.line_segment([p0, p1], Stroke::new(3.2, PATH_COLOR));
    }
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

#[cfg(test)]
mod icon_policy_tests {
    use super::*;
    use std::path::Path;

    /// 海峡の線は県の中心ではなく両岸の海岸を結ぶ: 端点はそれぞれの県の画素上にあり、
    /// 重心どうしより短い (青函の線が北海道の内陸を横切らない)。
    #[test]
    fn strait_links_join_nearest_coasts_not_centroids() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype");
        let world = gsg_core::load_from_dir(&root).expect("assets/prototype を読み込めること");
        let coasts = compute_strait_coasts(&world);
        assert!(coasts.len() >= 6, "海峡は 6 本以上: {}", coasts.len());
        let dist = |a: [f32; 2], b: [f32; 2]| {
            let (dx, dy) = ((a[0] - b[0]) * world.map_width as f32, (a[1] - b[1]) * world.map_height as f32);
            (dx * dx + dy * dy).sqrt()
        };
        for (&(a, b), &(pa, pb)) in coasts.iter() {
            assert_eq!(world.pick_province_uv(pa[0], pa[1]), a, "{a:?} 側の端点は {a:?} の画素上");
            assert_eq!(world.pick_province_uv(pb[0], pb[1]), b, "{b:?} 側の端点は {b:?} の画素上");
            let (ca, cb) = (centroid(&world, a).unwrap(), centroid(&world, b).unwrap());
            assert!(dist(pa, pb) < dist(ca, cb), "{a:?}-{b:?}: 海岸どうしの距離が重心どうしより短い");
        }
    }

    /// `assets/japan_regions` の追加航路 6 本は、端点が海に接する海岸画素なので、
    /// 結ぶ直線が第三者の陸の画素を 1 つも横切らない (県境の内陸を端点にして本州を縦断しない)。
    #[test]
    fn japan_regions_straits_cross_only_sea_between_coasts() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/japan_regions");
        let world = gsg_core::load_from_dir(&root).expect("assets/japan_regions を読み込めること");
        let coasts = compute_strait_coasts(&world);
        let (w, h) = (world.map_width as f32, world.map_height as f32);
        let wanted = [(38, 44), (30, 36), (39, 45), (12, 54), (17, 52), (17, 32)];
        for (a, b) in wanted {
            let (a, b) = (ProvinceId(a), ProvinceId(b));
            let &(pa, pb) = coasts.get(&(a, b)).unwrap_or_else(|| panic!("{a:?}-{b:?} の端点がある"));
            assert_eq!(world.pick_province_uv(pa[0], pa[1]), a, "{a:?} 側の端点は {a:?} の画素上");
            assert_eq!(world.pick_province_uv(pb[0], pb[1]), b, "{b:?} 側の端点は {b:?} の画素上");
            let (x0, y0, x1, y1) = (pa[0] * w, pa[1] * h, pb[0] * w, pb[1] * h);
            let len = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
            let steps = (len * 4.0).ceil().max(1.0) as u32;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let (u, v) = ((x0 + (x1 - x0) * t) / w, (y0 + (y1 - y0) * t) / h);
                let id = world.pick_province_uv(u, v);
                let land = id.0 != 0 && world.province(id).is_some_and(|p| p.kind == ProvinceKind::Land);
                assert!(!land || id == a || id == b, "{a:?}-{b:?}: 直線が第三者の陸 {id:?} を横切る (t={t:.3})");
            }
        }
    }

    /// 同梱シナリオ (どちらも `gfx/icons/` にカラー PNG を持つ) を読み込んでも、
    /// 小さな HUD のアイコンはすべて単色ピクトグラムに解決される。
    #[test]
    fn hud_icons_resolve_to_pictograms_even_when_scenario_ships_png_icons() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for dir in ["assets/prototype", "assets/examples/fictional_continent"] {
            let ctx = egui::Context::default();
            gfx::sync_root(&ctx, Some(&root.join(dir)), 0);
            let g = gfx::current(&ctx);
            // 前提: シナリオ側には確かに PNG アイコンがある。
            for name in ["res_main", "unit_infantry"] {
                assert!(g.icon(name).is_some(), "{dir}: {name} should exist");
                // 16 px 級の HUD 面では返さない。
                assert!(g.content_icon(name, widgets::GLYPH_PX).is_none(), "{dir}: {name} must not be used at 16 px");
            }
            // 追加資源・兵科はどれもピクトグラムへ解決される (主資源の物資は常に Supply 固定)。
            assert_eq!(extra_resource_picto("main"), Picto::Supply);
            assert_eq!(extra_resource_picto("iron"), Picto::Iron);
            assert_eq!(unit_type_picto("infantry"), Picto::Helmet);
            assert_eq!(unit_type_picto("cavalry"), Picto::Cavalry);
            assert_eq!(unit_type_picto("artillery"), Picto::Artillery);
        }
    }

    /// ロード済みの `unit_*` / `res_*` アイコン名がどれも、PNG ではなくピクトグラムへ写る。
    #[test]
    fn every_scenario_unit_and_resource_icon_name_maps_to_a_pictogram() {
        for id in ["infantry", "cavalry", "artillery", "unknown_custom"] {
            let _: Picto = unit_type_picto(id);
        }
        assert_eq!(unit_type_picto("unknown_custom"), Picto::Helmet);
        assert_eq!(extra_resource_picto("unknown_custom"), Picto::Supply);
    }
}

#[cfg(test)]
mod terrain_text_tests {
    use super::*;
    use std::path::Path;

    /// 試作シナリオの県ビューの地形行は 平地 / 山地 / 島 と防御補正を出し、山地へ入る辺は重い (ETA が延びる)。
    #[test]
    fn prototype_terrain_row_and_mountain_move_cost() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype");
        let world = gsg_core::load_from_dir(&dir).unwrap();
        let by_name = |name: &str| world.provinces.iter().find(|p| p.name == name).unwrap().id;
        let row = |name: &str| terrain_text(&world, by_name(name), ProvinceKind::Land);
        // 防御補正の % は terrains.json の値から求める (バランス調整で値が変わってもテストを直さない)。
        let percent = |name: &str| {
            let bonus = world.province_terrain(by_name(name)).unwrap().defender_bonus;
            (bonus.raw() - Fixed::ONE.raw()) * 100 / Fixed::ONE.raw()
        };
        assert_eq!(row("東京都"), format!("平地（防御 +{}%）", percent("東京都")));
        assert_eq!(row("長野県"), format!("山地（防御 +{}%）", percent("長野県")));
        assert_eq!(row("佐渡島"), format!("島（防御 +{}%）", percent("佐渡島")));
        assert!(percent("佐渡島") > percent("東京都") && percent("長野県") > percent("東京都"));
        let cost = |a: &str, b: &str| {
            let to = by_name(b);
            world.adjacency().neighbors(by_name(a)).iter().find(|e| e.to == to).unwrap().cost
        };
        // 静岡 (平地) ↔ 長野 (山地): 長野へ入る向きは move_cost 1.5 倍。
        let (up, down) = (cost("静岡県", "長野県"), cost("長野県", "静岡県"));
        assert!(up * 2 >= down * 3 - 3 && up * 2 <= down * 3 + 3, "{up} vs {down}");
    }
}
