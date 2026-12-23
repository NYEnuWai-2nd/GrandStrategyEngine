//! M7d-1 Step 4: 日数のかかる仕事の画面 (上端のボタンから開く一覧・詳細、県と相手国から開く一覧)。
//!
//! 画面に出す名前はシナリオが決める (`projects.title`、無ければ最初のグループの名前)。「プロジェクト」という語は出さない。
//! 定義 (`data/projects.json`) の無いシナリオでは、どの入口も出ない。
//!
//! 画面の状態 ([`ProjectNav`]) は表示だけのもので、`World` にもセーブにも入らない。県や対象を調べる
//! `project_check` は、開いているページに出る行の分だけ呼ぶ (全プロジェクト × 全対象は調べない)。

use eframe::egui::{self, CornerRadius, Pos2, Rect, Sense, StrokeKind, Vec2};
use gsg_core::{ActiveProject, Fixed, Project, ProjectTarget, ProjectTargetType, ProvinceId, ProvinceKind, RealmId, World};

use super::breakdown;
use super::buildings;
use super::inspect::InspectPage;
use super::icons::{self, Icon as Picto, PictogramAtlas};
use super::nation_view::{self, DipNav};
use super::widgets::{self, HoiTooltip, TouchKind};
use super::{errors, format_fixed1, gfx, loc, province_display, realm_color, realm_display, screens, theme, UiMode};

pub fn popup_id() -> egui::Id {
    egui::Id::unique("gsg_projects_popup")
}

/// 1 行に並べるタブの数。
const TABS_PER_ROW: usize = 3;
/// 進行中の行 (止まっていなければ名前と進み具合の 2 段)。
const RUNNING_H: f32 = 11.0 * theme::U;
/// 止まっている行は理由の段が加わる。
const STOPPED_H: f32 = 15.0 * theme::U;
/// 始められないものの行 (2 段目に理由)。
const BLOCKED_H: f32 = 12.0 * theme::U;
/// 進み具合の横棒の太さ。
const BAR_H: f32 = 2.0 * theme::U;

/// 一覧の絞り込み (どこから開いたか)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// 県パネルから: この県と、そのステートが対象のもの。
    Province(ProvinceId),
    /// 国家ビューから: この相手国が対象のもの。
    Realm(RealmId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// グループごとのタブの一覧。
    List,
    Place(Place),
    /// 1 件の詳細。`target` の種類がプロジェクトと違うときは、対象を選ぶ前の説明だけを出す。
    Detail { project: usize, target: ProjectTarget },
}

/// 見てきたページの列と、前回開いたタブ。
#[derive(Clone, Debug, Default)]
pub struct ProjectNav {
    pages: Vec<Page>,
    /// 前回開いたタブ (グループの番号)。
    pub tab: usize,
    /// 国家ビューから開いたときの戻り先。
    origin: Option<DipNav>,
}

impl ProjectNav {
    pub fn is_open(&self) -> bool {
        !self.pages.is_empty()
    }

    pub fn page(&self) -> Option<Page> {
        self.pages.last().copied()
    }

    pub fn open(&mut self, page: Page) {
        self.pages = vec![page];
        self.origin = None;
    }

    /// 国家ビューから開く (戻ると国家ビュー)。
    pub fn open_from_nation(&mut self, page: Page, origin: DipNav) {
        self.open(page);
        self.origin = Some(origin);
    }

    pub fn push(&mut self, page: Page) {
        self.pages.push(page);
    }

    pub fn can_back(&self) -> bool {
        self.pages.len() > 1 || self.origin.is_some()
    }

    /// 1 つ戻る。最初のページから戻るときは閉じて、戻り先の国家ビューを返す。
    pub fn back(&mut self) -> Option<DipNav> {
        if self.pages.len() > 1 {
            self.pages.pop();
            None
        } else {
            let origin = self.origin.take();
            if origin.is_some() {
                self.pages.clear();
            }
            origin
        }
    }

    pub fn close(&mut self) {
        self.pages.clear();
        self.origin = None;
    }

    /// データの読み直しで消えたものを指すページは閉じる。
    pub fn normalize(&mut self, world: &World) {
        let data = world.projects();
        let valid = |p: &Page| match *p {
            Page::Detail { project, .. } => data.get(project).is_some(),
            _ => true,
        };
        if !enabled(world) || !self.pages.iter().all(valid) {
            self.close();
        }
    }
}

/// 窓の中の操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Close,
    Back,
    Tab(usize),
    Open(Page),
    /// 1 日の進みの内訳のカードを開く。
    Inspect(InspectPage),
    Start { project: usize, target: ProjectTarget },
    Cancel { project: usize, target: ProjectTarget },
}

// ---------------------------------------------------------------------------
// 文言と読み取り
// ---------------------------------------------------------------------------

/// このシナリオに定義があるか。
pub fn enabled(world: &World) -> bool {
    world.projects().is_present() && !world.projects().groups().is_empty()
}

pub fn group_name(world: &World, group: usize) -> String {
    world.projects().groups().get(group).map_or_else(String::new, |g| loc::t(&g.name, &g.id))
}

/// 画面に出す名前 (`projects.title`、無ければ最初のグループの名前)。
pub fn title(world: &World) -> String {
    loc::t("projects.title", &group_name(world, 0))
}

pub fn project_name(p: &Project) -> String {
    loc::t(&p.name, &p.id)
}

pub fn target_name(world: &World, target: ProjectTarget, mode: UiMode) -> Option<String> {
    match target {
        ProjectTarget::None => None,
        ProjectTarget::State(s) => world.state(s).map(loc::state_name_of),
        ProjectTarget::Province(p) => Some(province_display(world, p, mode)),
        ProjectTarget::Realm(r) => Some(realm_display(world, r, mode)),
    }
}

/// `名前（対象）`。対象の無いものは名前だけ。
pub fn full_name(world: &World, project: usize, target: ProjectTarget, mode: UiMode) -> String {
    let name = world.projects().get(project).map_or_else(String::new, project_name);
    match target_name(world, target, mode) {
        Some(t) => loc::tf("projects.with_target", "{name}（{target}）", &[("name", &name), ("target", &t)]),
        None => name,
    }
}

/// 費用の短い表示 (主資源だけなら数だけにして、アイコンで示す)。0 なら `None`。
fn cost_short(world: &World, cost: &[Fixed]) -> Option<String> {
    let used: Vec<usize> = (0..cost.len()).filter(|&i| cost[i] > Fixed::ZERO).collect();
    match used[..] {
        [] => None,
        [0] => Some(format_fixed1(cost[0])),
        _ => Some(screens::cost_text(world, cost)),
    }
}

/// 返金の量の表示 (無ければ `None`)。
pub fn refund_text(world: &World, project: usize) -> Option<String> {
    let back = world.project_refund(project);
    back.iter().any(|&v| v > Fixed::ZERO).then(|| screens::cost_text(world, &back))
}

/// 止まっている理由 (占領されている県の名前つき)。
fn stopped_reason(world: &World, province: ProvinceId, mode: UiMode) -> String {
    loc::tf("projects.stopped_reason", "{place}が占領されています", &[("place", &province_display(world, province, mode))])
}

fn days_text(days: u64) -> String {
    loc::tf("projects.days", "{n}日", &[("n", &days.to_string())])
}

/// 場所 (県か相手国) で、いま進めているもの。
pub fn running_at(world: &World, realm: RealmId, place: Place) -> Vec<ActiveProject> {
    let state = match place {
        Place::Province(p) => world.province(p).and_then(|p| p.state_id),
        Place::Realm(_) => None,
    };
    world
        .active_projects(realm)
        .filter(|a| match (place, a.target) {
            (Place::Province(p), ProjectTarget::Province(q)) => p == q,
            (Place::Province(_), ProjectTarget::State(s)) => state == Some(s),
            (Place::Realm(r), ProjectTarget::Realm(x)) => r == x,
            _ => false,
        })
        .collect()
}

/// 場所を対象に、いま始められるもの (定義の順)。条件・枠・費用で始められないものは除く。
pub fn startable_at(world: &World, realm: RealmId, place: Place) -> Vec<(usize, ProjectTarget)> {
    let data = world.projects();
    data.definition_order()
        .iter()
        .filter_map(|&k| {
            let p = data.get(k)?;
            let target = match (place, p.target_type) {
                (Place::Province(q), ProjectTargetType::Province) => ProjectTarget::Province(q),
                (Place::Province(q), ProjectTargetType::State) => ProjectTarget::State(world.province(q)?.state_id?),
                (Place::Realm(r), ProjectTargetType::Realm) => ProjectTarget::Realm(r),
                _ => return None,
            };
            world.project_check(realm, k, target).is_ok().then_some((k, target))
        })
        .collect()
}

/// 県パネルの行に添える数: (進行中, 始められる数)。行を出さないときは `None`。
pub fn province_counts(world: &World, player: Option<RealmId>, province: ProvinceId) -> Option<(usize, usize)> {
    let player = player.filter(|_| enabled(world))?;
    let p = world.province(province).filter(|p| p.kind == ProvinceKind::Land)?;
    if world.top_realm(world.province_owner(p.id)) != player {
        return None;
    }
    if !world
        .projects()
        .projects()
        .iter()
        .any(|p| matches!(p.target_type, ProjectTargetType::Province | ProjectTargetType::State))
    {
        return None;
    }
    let place = Place::Province(province);
    let counts = (running_at(world, player, place).len(), startable_at(world, player, place).len());
    (counts != (0, 0)).then_some(counts)
}

/// 県パネルなどの入口の行の値 (進行中があればその数、無ければ始められる数)。
pub fn row_value(running: usize, startable: usize) -> String {
    if running > 0 {
        loc::tf("projects.row_running", "進行中 {n}", &[("n", &running.to_string())])
    } else {
        loc::tf("projects.row_startable", "{n} 件", &[("n", &startable.to_string())])
    }
}

/// 国家ビューの操作の段に出す行の数: (進行中, 始められる数)。行を出さないときは `None`。
pub fn realm_counts(world: &World, player: RealmId, other: RealmId) -> Option<(usize, usize)> {
    if !enabled(world) || !world.projects().projects().iter().any(|p| p.target_type == ProjectTargetType::Realm) {
        return None;
    }
    let place = Place::Realm(other);
    let counts = (running_at(world, player, place).len(), startable_at(world, player, place).len());
    (counts != (0, 0)).then_some(counts)
}

/// グループの (進行中の数, 枠, 停止中のものがあるか)。枠の式が評価できなければ `None`。
fn group_status(world: &World, realm: RealmId, group: usize) -> (usize, Option<u32>, bool) {
    let stopped = world.active_projects(realm).any(|a| {
        world.projects().get(a.project).is_some_and(|p| p.group == group)
            && world.project_occupied_province(realm, a.target).is_some()
    });
    (world.project_group_active(realm, group), world.project_slots(realm, group).ok(), stopped)
}

/// グループの枠が埋まっているか (枠の式が評価できないときも、始められないので真)。
fn group_full(world: &World, realm: RealmId, group: usize) -> bool {
    world.project_slots(realm, group).map_or(true, |n| world.project_group_active(realm, group) >= n as usize)
}

fn slots_text(used: usize, slots: Option<u32>) -> String {
    format!("{used} / {}", slots.map_or_else(|| "?".to_string(), |s| s.to_string()))
}

// ---------------------------------------------------------------------------
// 窓
// ---------------------------------------------------------------------------

pub struct WindowCtx<'a> {
    pub world: &'a World,
    pub player: RealmId,
    pub mode: UiMode,
    pub compact: bool,
    pub nav: &'a ProjectNav,
}

/// 窓を描く。
pub fn window(ctx: &egui::Context, c: &WindowCtx<'_>) -> Option<Action> {
    let page = c.nav.page()?;
    let mut action = None;
    let atlas = icons::atlas(ctx);
    let screen = ctx.content_rect();
    let safe = theme::safe_insets(ctx);
    let left = if c.compact { theme::TL_ROW_LEFT_COMPACT } else { theme::TL_ROW_LEFT };
    let width = widgets::ceil4((screen.width() - safe.left - safe.right - theme::MODAL_SCREEN_PAD).min(76.0 * theme::U));
    let body_h = nation_view::body_height(screen.height(), safe, c.compact);
    egui::Area::new(popup_id())
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::LEFT_TOP, egui::vec2(left, theme::LEFT_TOP) + safe.offset_for(egui::Align2::LEFT_TOP))
        .show(ctx, |ui| {
            widgets::bw_panel_frame().show(ui, |ui| {
                ui.set_width(width - 2.0 * theme::PANEL_BORDER_WIDTH);
                ui.set_max_height(screen.height());
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                match page {
                    Page::List => list_page(ui, c, &atlas, body_h, &mut action),
                    Page::Place(place) => place_page(ui, c, &atlas, place, body_h, &mut action),
                    Page::Detail { project, target } => detail_page(ui, c, &atlas, project, target, body_h, &mut action),
                }
            });
        });
    action
}

/// 黒地の見出し: 戻る `‹` (戻る先があるとき)・題・補足・閉じる `×`。
fn header(ui: &mut egui::Ui, c: &WindowCtx<'_>, atlas: &PictogramAtlas, title: &str, sub: Option<&str>, action: &mut Option<Action>) {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::WIN_HEAD_H));
    let close_r = Rect::from_min_size(Pos2::new(rect.right() - theme::CLOSE_BTN, rect.top()), Vec2::splat(theme::CLOSE_BTN));
    let back_r = Rect::from_min_size(rect.min, Vec2::splat(theme::CLOSE_BTN));
    let close_label = loc::t("hud.close_esc", "閉じる (Esc)");
    let back_label = loc::t("inspect.back", "前のページへ戻る");
    let hit = |ui: &mut egui::Ui, rect: Rect, salt: &str, label: &str| {
        let resp = ui.interact(rect, ui.scope_id().with(salt), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        resp
    };
    let close = hit(ui, close_r, "prj_close", &close_label);
    let back = c.nav.can_back().then(|| hit(ui, back_r, "prj_back", &back_label));
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, theme::HEADER_BG);
    painter.rect_stroke(rect, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
    let mut x = if back.is_some() { back_r.right() + theme::SPACE_XS } else { rect.left() + theme::SPACE_SM };
    let ic = Rect::from_center_size(Pos2::new(x + widgets::GLYPH_PX * 0.5, rect.center().y), Vec2::splat(widgets::GLYPH_PX));
    icons::paint_icon(painter, atlas, Picto::Progress, widgets::snap_rect(ic), theme::HEADER_FG);
    x = ic.right() + theme::SPACE_SM;
    let right = close_r.left() - theme::SPACE_XS;
    let sub_w = sub.map_or(0.0, |s| widgets::text_width(painter, s, &theme::small()) + theme::SPACE_SM);
    let title_max = (right - x - sub_w.min((right - x) * 0.5)).max(20.0);
    let g = widgets::layout_truncated(painter, title, &theme::large(), theme::HEADER_FG, title_max);
    let w = g.size().x;
    painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - g.size().y * 0.5)), g, theme::HEADER_FG);
    x += w + theme::SPACE_SM;
    if let Some(sub) = sub.filter(|_| right - x > 8.0) {
        let g = widgets::layout_truncated(painter, sub, &theme::small(), theme::HEADER_MUTED, right - x);
        painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - g.size().y * 0.5)), g, theme::HEADER_MUTED);
    }
    let paint_button = |r: Rect, hovered: bool, icon: &dyn Fn(Rect, egui::Color32)| {
        let (bg, fg) = if hovered { (theme::SURFACE_BG, theme::TEXT_PRIMARY) } else { (theme::HEADER_BG, theme::HEADER_FG) };
        painter.rect_filled(r, CornerRadius::ZERO, bg);
        painter.rect_stroke(r, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
        icon(r, fg);
    };
    paint_button(close_r, close.hovered(), &|r, fg| theme::paint_icon(painter, r, theme::Icon::Close, fg));
    if let Some(resp) = &back {
        paint_button(back_r, resp.hovered(), &|r, fg| widgets::paint_arrow_left_icon(painter, r, fg));
    }
    if close.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(close_label).clicked() {
        *action = Some(Action::Close);
    }
    if back.is_some_and(|b| b.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(back_label).clicked()) {
        *action = Some(Action::Back);
    }
}

/// 押せる行: 全幅を確保して、下線とホバーを描く。
fn row_base(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    h: f32,
    tip: HoiTooltip,
) -> (Rect, widgets::Touch) {
    let row = widgets::snap_rect(widgets::full_width_rect(ui, h));
    let t = widgets::touch(ui, row, salt, tip, TouchKind::Action);
    if t.hovered || t.pressed {
        widgets::paint_row_hover(ui.painter(), row);
    }
    widgets::paint_row_divider(ui.painter(), row);
    (row, t)
}

/// 区切りの見出し (薄い面)。
fn section(ui: &mut egui::Ui, text: &str) {
    let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::STRIP_H));
    ui.painter().rect_filled(row, CornerRadius::ZERO, theme::SURFACE_SUNK);
    widgets::paint_text_left(ui.painter(), row, row.left() + theme::SPACE_SM, text, &theme::small(), theme::TEXT_SECONDARY);
}

/// 折り返す 1 段落。
fn paragraph(ui: &mut egui::Ui, text: &str, color: egui::Color32) {
    if text.is_empty() {
        return;
    }
    let w = ui.available_width() - 2.0 * theme::SPACE_SM;
    let g = ui.painter().layout(text.to_owned(), theme::small(), color, w.max(1.0));
    let h = widgets::ceil4(g.size().y + 2.0 * theme::SPACE_XS);
    let row = widgets::full_width_rect(ui, h);
    ui.painter().galley(widgets::snap_pos(row.min + egui::vec2(theme::SPACE_SM, theme::SPACE_XS)), g, color);
}

/// 行の 1 段分 (`y` は行の上端からの位置)。
fn line(row: Rect, y: f32, h: f32) -> Rect {
    Rect::from_min_size(Pos2::new(row.left(), row.top() + y), Vec2::new(row.width(), h))
}

/// 1 行の文字を幅 `max_w` に省略して左に描く。
fn truncated(painter: &egui::Painter, rect: Rect, x: f32, text: &str, font: &egui::FontId, color: egui::Color32, max_w: f32) {
    let g = widgets::layout_truncated(painter, text, font, color, max_w.max(8.0));
    painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - g.size().y * 0.5)), g, color);
}

/// 右端から `16 px のアイコン + 文字` を描き、左端の x を返す。
fn right_icon_text(painter: &egui::Painter, atlas: &PictogramAtlas, rect: Rect, right: f32, icon: Picto, text: &str, color: egui::Color32) -> f32 {
    let w = widgets::text_width(painter, text, &theme::small());
    widgets::paint_text_right(painter, rect, right, text, &theme::small(), color);
    let x = right - w - theme::SPACE_XS - widgets::GLYPH_PX;
    let ic = Rect::from_center_size(Pos2::new(x + widgets::GLYPH_PX * 0.5, rect.center().y), Vec2::splat(widgets::GLYPH_PX));
    icons::paint_icon(painter, atlas, icon, widgets::snap_rect(ic), color);
    x
}

fn progress_bar(painter: &egui::Painter, rect: Rect, progress: Fixed, work: Fixed, stopped: bool) {
    let ratio = if work > Fixed::ZERO { (progress.raw() as f32 / work.raw() as f32).clamp(0.0, 1.0) } else { 0.0 };
    painter.rect_filled(rect, CornerRadius::ZERO, theme::SURFACE_BG);
    painter.rect_stroke(rect, CornerRadius::ZERO, theme::HAIRLINE_STROKE, StrokeKind::Inside);
    let fill = Rect::from_min_size(rect.min, Vec2::new(widgets::snap(rect.width() * ratio), rect.height()));
    painter.rect_filled(fill, CornerRadius::ZERO, if stopped { theme::TEXT_SECONDARY } else { theme::HEADER_BG });
}

/// 行の先頭のアイコン: 相手国なら国旗、ほかは対象の種類。戻り値は次の文字の左端。
fn lead(painter: &egui::Painter, atlas: &PictogramAtlas, c: &WindowCtx<'_>, rect: Rect, kind: ProjectTargetType, target: ProjectTarget, stopped: bool) -> f32 {
    if let ProjectTarget::Realm(r) = target {
        let flag = Rect::from_min_size(Pos2::new(rect.left() + theme::SPACE_SM, rect.center().y - 8.0), Vec2::new(24.0, 16.0));
        let tag = c.world.realm(r).map(|x| x.tag.clone()).unwrap_or_default();
        let gfx = gfx::current(painter.ctx());
        widgets::paint_realm_flag_tex(painter, widgets::snap_rect(flag), realm_color(c.world, r), r.0, gfx.flag(&tag));
        return flag.right() + theme::SPACE_SM;
    }
    let icon = match kind {
        _ if stopped => Picto::Pause,
        ProjectTargetType::State | ProjectTargetType::Province => Picto::MapReg,
        ProjectTargetType::Realm => Picto::Globe,
        ProjectTargetType::None => Picto::Progress,
    };
    widgets::paint_row_icon(painter, atlas, rect, icon, theme::TEXT_PRIMARY)
}

fn row_tip(c: &WindowCtx<'_>, project: usize, target: ProjectTarget) -> HoiTooltip {
    HoiTooltip::new(full_name(c.world, project, target, c.mode))
        .icon(Picto::Progress, theme::TEXT_PRIMARY)
        .hint(loc::t("projects.open_hint", "タップで詳細を開く"))
}

/// M7d-2: 施設を建てる・取り除くものは、行の先頭を施設のアイコンにする (転換は `A → B`)。次の文字の左端を返す。
/// アイコンの無い施設が混じるときは `None` (ふつうの先頭にする)。
fn building_lead(painter: &egui::Painter, atlas: &PictogramAtlas, world: &World, rect: Rect, p: &Project) -> Option<f32> {
    let icon = |b: usize| world.buildings().get(b).and_then(|b| buildings::picto(b.icon.as_deref()));
    let (first, second) = match (p.removes, p.builds) {
        (Some(a), Some(b)) => (icon(a)?, Some(icon(b)?)),
        (Some(a), None) => (icon(a)?, None),
        (None, Some(b)) => (icon(b)?, None),
        (None, None) => return None,
    };
    let x = widgets::paint_row_icon(painter, atlas, rect, first, theme::TEXT_PRIMARY);
    let Some(second) = second else {
        return Some(x);
    };
    let arrow = "→";
    let w = widgets::paint_text_left(painter, rect, x - theme::SPACE_XS, arrow, &theme::small(), theme::TEXT_SECONDARY);
    let left = x - theme::SPACE_XS + w + theme::SPACE_XS;
    let ic = Rect::from_center_size(Pos2::new(left + widgets::GLYPH_PX * 0.5, rect.center().y), Vec2::splat(widgets::GLYPH_PX));
    icons::paint_icon(painter, atlas, second, widgets::snap_rect(ic), theme::TEXT_PRIMARY);
    Some(left + widgets::GLYPH_PX + theme::SPACE_SM)
}

/// M7d-2: 詳細の「完了時」: 減る施設と増える施設。
fn completion_facts(ui: &mut egui::Ui, atlas: &PictogramAtlas, world: &World, p: &Project) {
    if !p.changes_buildings() {
        return;
    }
    section(ui, &loc::t("buildings.on_complete", "完了時"));
    let changes = [(p.removes, "−1"), (p.builds, "+1")];
    for (b, delta) in changes {
        let Some(def) = b.and_then(|b| world.buildings().get(b)) else {
            continue;
        };
        let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
        let painter = ui.painter();
        widgets::paint_row_divider(painter, row);
        let x = match buildings::picto(def.icon.as_deref()) {
            Some(icon) => widgets::paint_row_icon(painter, atlas, row, icon, theme::TEXT_PRIMARY),
            None => row.left() + theme::SPACE_SM,
        };
        let right = row.right() - theme::SPACE_SM;
        widgets::paint_text_right(painter, row, right, delta, &theme::mono(), theme::TEXT_PRIMARY);
        let max = right - widgets::text_width(painter, delta, &theme::mono()) - theme::SPACE_SM - x;
        truncated(painter, row, x, &buildings::building_name(def), &theme::body(), theme::TEXT_PRIMARY, max);
    }
}

/// 進行中の 1 行。
fn running_row(ui: &mut egui::Ui, c: &WindowCtx<'_>, atlas: &PictogramAtlas, a: ActiveProject, action: &mut Option<Action>) {
    let world = c.world;
    let Some(p) = world.projects().get(a.project) else {
        return;
    };
    let occupied = world.project_occupied_province(c.player, a.target);
    let h = if occupied.is_some() { STOPPED_H } else { RUNNING_H };
    let (row, t) = row_base(ui, ("prj_run", a.project, a.target), h, row_tip(c, a.project, a.target));
    let painter = ui.painter();
    let top = line(row, 0.0, 6.0 * theme::U);
    let x = (occupied.is_none() && !matches!(a.target, ProjectTarget::Realm(_)))
        .then(|| building_lead(painter, atlas, world, top, p))
        .flatten()
        .unwrap_or_else(|| lead(painter, atlas, c, top, p.target_type, a.target, occupied.is_some()));
    let edge = row.right() - theme::SPACE_SM;
    widgets::paint_chevron_right(painter, top, edge, theme::TEXT_SECONDARY);
    let mut right = edge - widgets::CHEVRON_SLOT;
    right = match (occupied, world.project_remaining_days(c.player, a.project, a.target)) {
        (Some(_), _) => right_icon_text(painter, atlas, top, right, Picto::Pause, &loc::t("projects.stopped", "停止中"), theme::DANGER),
        (None, Some(d)) => right_icon_text(painter, atlas, top, right, Picto::Hourglass, &days_text(d), theme::TEXT_PRIMARY),
        (None, None) => right_icon_text(painter, atlas, top, right, Picto::Hourglass, "—", theme::TEXT_SECONDARY),
    };
    truncated(painter, top, x, &project_name(p), &theme::body(), theme::TEXT_PRIMARY, right - x - theme::SPACE_SM);

    let second = line(row, 6.0 * theme::U, 4.0 * theme::U);
    let mut bar_left = row.left() + theme::SPACE_SM;
    if let Some(name) = target_name(world, a.target, c.mode) {
        let max = row.width() * 0.4;
        let w = widgets::text_width(painter, &name, &theme::small()).min(max);
        truncated(painter, second, bar_left, &name, &theme::small(), theme::TEXT_SECONDARY, max);
        bar_left += w + theme::SPACE_SM;
    }
    let bar = Rect::from_min_size(Pos2::new(bar_left, second.center().y - BAR_H * 0.5), Vec2::new(edge - bar_left, BAR_H));
    progress_bar(painter, widgets::snap_rect(bar), a.progress, p.work, occupied.is_some());
    if let Some(prov) = occupied {
        let third = line(row, 10.0 * theme::U, 4.0 * theme::U);
        truncated(painter, third, row.left() + theme::SPACE_SM, &stopped_reason(world, prov, c.mode), &theme::small(), theme::DANGER, row.width() - 2.0 * theme::SPACE_SM);
    }
    if t.fired {
        *action = Some(Action::Open(Page::Detail { project: a.project, target: a.target }));
    }
}

/// 始めるものの 1 行 (押すと詳細)。いま始められなければ、2 段目に理由を出す。
fn candidate_row(
    ui: &mut egui::Ui,
    c: &WindowCtx<'_>,
    atlas: &PictogramAtlas,
    project: usize,
    target: ProjectTarget,
    action: &mut Option<Action>,
) {
    let world = c.world;
    let Some(p) = world.projects().get(project) else {
        return;
    };
    let reason = if p.target_type == target.target_type() {
        world.project_check(c.player, project, target).err()
    } else {
        // 対象を選ぶ前でも、枠が埋まっていることは分かる。
        group_full(world, c.player, p.group).then(|| "枠が空いていません".to_string())
    };
    let block = reason.map(|reason| errors::project_block_text(world, c.player, &p.cost, &reason));
    let h = if block.is_some() { BLOCKED_H } else { theme::NATION_ROW_H };
    let (row, t) = row_base(ui, ("prj_new", project, target), h, row_tip(c, project, target));
    let painter = ui.painter();
    let top = if block.is_some() { line(row, 0.0, 7.0 * theme::U) } else { row };
    let x = building_lead(painter, atlas, world, top, p)
        .unwrap_or_else(|| lead(painter, atlas, c, top, p.target_type, target, false));
    let edge = row.right() - theme::SPACE_SM;
    widgets::paint_chevron_right(painter, top, edge, theme::TEXT_SECONDARY);
    let mut right = edge - widgets::CHEVRON_SLOT;
    right = match cost_short(world, &p.cost) {
        Some(cost) => right_icon_text(painter, atlas, top, right, Picto::Supply, &cost, theme::TEXT_PRIMARY),
        None => right,
    };
    let color = if block.is_some() { theme::TEXT_SECONDARY } else { theme::TEXT_PRIMARY };
    truncated(painter, top, x, &project_name(p), &theme::body(), color, right - x - theme::SPACE_SM);
    if let Some(reason) = block {
        let second = line(row, 7.0 * theme::U, 4.0 * theme::U);
        truncated(painter, second, x, &reason, &theme::small(), theme::DANGER, edge - x);
    }
    if t.fired {
        *action = Some(Action::Open(Page::Detail { project, target }));
    }
}

fn tabs(ui: &mut egui::Ui, c: &WindowCtx<'_>, atlas: &PictogramAtlas, current: usize, action: &mut Option<Action>) -> f32 {
    let world = c.world;
    let n = world.projects().groups().len();
    let per = n.min(TABS_PER_ROW);
    let rows = n.div_ceil(per);
    for row_i in 0..rows {
        let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::ACTION_H));
        let w = row.width() / per as f32;
        for i in (row_i * per)..n.min((row_i + 1) * per) {
            let col = (i - row_i * per) as f32;
            let rect = widgets::snap_rect(Rect::from_min_size(Pos2::new(row.left() + col * w, row.top()), Vec2::new(w, row.height())));
            let (used, slots, stopped) = group_status(world, c.player, i);
            let name = group_name(world, i);
            let count = slots_text(used, slots);
            let tip = HoiTooltip::new(format!("{name} {count}"));
            let t = widgets::touch(ui, rect, ("prj_tab", i), tip, TouchKind::Action);
            let look = widgets::cell_look(i == current, false, t.hovered);
            let painter = ui.painter();
            widgets::paint_cell(painter, rect, look);
            let inner = rect.width() - theme::SPACE_SM;
            let upper = line(rect, 2.0, rect.height() * 0.5);
            let lower = line(rect, rect.height() * 0.5 - 2.0, rect.height() * 0.5);
            let g = widgets::layout_truncated(painter, &name, &theme::small(), look.fg, inner);
            painter.galley(widgets::snap_pos(Pos2::new(rect.center().x - g.size().x * 0.5, upper.center().y - g.size().y * 0.5)), g, look.fg);
            let count_w = widgets::text_width(painter, &count, &theme::mono_small());
            let icon_w = if stopped { widgets::GLYPH_PX + theme::SPACE_XS } else { 0.0 };
            let mut x = rect.center().x - (count_w + icon_w) * 0.5;
            if stopped {
                let ic = Rect::from_center_size(Pos2::new(x + 8.0, lower.center().y), Vec2::splat(widgets::GLYPH_PX));
                let tint = if i == current { look.fg } else { theme::DANGER };
                icons::paint_icon(painter, atlas, Picto::Pause, widgets::snap_rect(ic), tint);
                x += icon_w;
            }
            widgets::paint_text_left(painter, lower, x, &count, &theme::mono_small(), look.fg);
            if t.fired {
                *action = Some(Action::Tab(i));
            }
        }
    }
    rows as f32 * theme::ACTION_H
}

fn scroll(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, h: f32, content: impl FnOnce(&mut egui::Ui)) {
    egui::ScrollArea::vertical().id_salt(salt).max_height(h).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        content(ui);
    });
}

fn list_page(ui: &mut egui::Ui, c: &WindowCtx<'_>, atlas: &PictogramAtlas, body_h: f32, action: &mut Option<Action>) {
    let world = c.world;
    let data = world.projects();
    let group = c.nav.tab.min(data.groups().len().saturating_sub(1));
    let many = data.groups().len() > 1;
    // タブが無ければ、進行中と枠は見出しに添える。
    let sub = (!many).then(|| {
        let (used, slots, stopped) = group_status(world, c.player, group);
        let count = slots_text(used, slots);
        if stopped { format!("{count}  {}", loc::t("projects.stopped", "停止中")) } else { count }
    });
    header(ui, c, atlas, &title(world), sub.as_deref(), action);
    let tabs_h = if many { tabs(ui, c, atlas, group, action) } else { 0.0 };
    scroll(ui, ("prj_list", group), (body_h - tabs_h).max(theme::NATION_ROW_H), |ui| {
        let running: Vec<ActiveProject> = world
            .active_projects(c.player)
            .filter(|a| data.get(a.project).is_some_and(|p| p.group == group))
            .collect();
        if !running.is_empty() {
            section(ui, &loc::t("projects.running", "進行中"));
            for a in running {
                running_row(ui, c, atlas, a, action);
            }
        }
        let candidates: Vec<usize> = data
            .definition_order()
            .iter()
            .copied()
            .filter(|&k| {
                let Some(p) = data.get(k).filter(|p| p.group == group) else {
                    return false;
                };
                if p.once && (world.project_done_count(c.player, k) > 0 || world.project_active_count(c.player, k) > 0) {
                    return false;
                }
                // 対象の無いものは、進行中のものと非表示のものを出さない。対象があるものは、対象を選ぶまで分からないので常に出す。
                p.target_type != ProjectTargetType::None
                    || (world.project_active_count(c.player, k) == 0 && world.project_visible(c.player, k, ProjectTarget::None))
            })
            .collect();
        if candidates.is_empty() {
            if world.project_group_active(c.player, group) == 0 {
                paragraph(ui, &loc::t("projects.none", "いま始められるものはありません"), theme::TEXT_SECONDARY);
            }
            return;
        }
        section(ui, &loc::t("projects.startable", "始められるもの"));
        let targets: Vec<ProjectTargetType> = candidates.iter().filter_map(|&k| data.get(k).map(|p| p.target_type)).collect();
        if !group_full(world, c.player, group) && targets.iter().any(|t| matches!(t, ProjectTargetType::State | ProjectTargetType::Province)) {
            paragraph(ui, &pick_province_hint(world), theme::TEXT_SECONDARY);
        }
        for k in candidates {
            candidate_row(ui, c, atlas, k, ProjectTarget::None, action);
        }
    });
}

fn pick_province_hint(world: &World) -> String {
    loc::tf("projects.pick_province", "地図で{pl}を選んで始めます", &[("pl", &loc::label_province(world))])
}

fn pick_realm_hint() -> String {
    loc::t("projects.pick_realm", "相手の国を開いて始めます")
}

fn place_page(ui: &mut egui::Ui, c: &WindowCtx<'_>, atlas: &PictogramAtlas, place: Place, body_h: f32, action: &mut Option<Action>) {
    let world = c.world;
    let sub = match place {
        Place::Province(p) => province_display(world, p, c.mode),
        Place::Realm(r) => realm_display(world, r, c.mode),
    };
    header(ui, c, atlas, &title(world), Some(&sub), action);
    scroll(ui, ("prj_place", format!("{place:?}")), body_h, |ui| {
        let running = running_at(world, c.player, place);
        if !running.is_empty() {
            section(ui, &loc::t("projects.running", "進行中"));
            for a in &running {
                running_row(ui, c, atlas, *a, action);
            }
        }
        let candidates = startable_at(world, c.player, place);
        if !candidates.is_empty() {
            section(ui, &loc::t("projects.startable", "始められるもの"));
            for (k, target) in candidates {
                candidate_row(ui, c, atlas, k, target, action);
            }
        } else if running.is_empty() {
            paragraph(ui, &loc::t("projects.none", "いま始められるものはありません"), theme::TEXT_SECONDARY);
        }
    });
}

/// `アイコン 名前 …… 値` の行。
fn fact(ui: &mut egui::Ui, atlas: &PictogramAtlas, icon: Picto, label: &str, value: &str) {
    let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
    paint_fact(ui.painter(), atlas, row, row.right() - theme::SPACE_SM, icon, label, value);
}

/// 押すと内訳のカードが開く [`fact`] (右端に `›`)。
fn fact_link(ui: &mut egui::Ui, atlas: &PictogramAtlas, icon: Picto, label: &str, value: &str) -> bool {
    let tip = HoiTooltip::new(label.to_string())
        .icon(icon, theme::TEXT_PRIMARY)
        .summary(value.to_string(), theme::TEXT_PRIMARY)
        .hint(loc::t("projects.speed_hint", "タップで内訳を開く"));
    let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::MIN_TOUCH));
    let t = widgets::touch(ui, row, ("prj_fact", label), tip, TouchKind::Inspect);
    let painter = ui.painter();
    if t.hovered || t.pressed {
        widgets::paint_row_hover(painter, row);
    }
    let edge = row.right() - theme::SPACE_SM;
    widgets::paint_chevron_right(painter, row, edge, theme::TEXT_SECONDARY);
    paint_fact(painter, atlas, row, edge - widgets::CHEVRON_SLOT, icon, label, value);
    t.fired
}

fn paint_fact(painter: &egui::Painter, atlas: &PictogramAtlas, row: Rect, right: f32, icon: Picto, label: &str, value: &str) {
    widgets::paint_row_divider(painter, row);
    let x = widgets::paint_row_icon(painter, atlas, row, icon, theme::TEXT_PRIMARY);
    let w = widgets::paint_text_left(painter, row, x, label, &theme::body(), theme::TEXT_SECONDARY);
    let max = right - x - w - theme::SPACE_SM;
    let g = widgets::layout_truncated(painter, value, &theme::mono(), theme::TEXT_PRIMARY, max.max(8.0));
    painter.galley(widgets::snap_pos(Pos2::new(right - g.size().x, row.center().y - g.size().y * 0.5)), g, theme::TEXT_PRIMARY);
}

fn detail_page(
    ui: &mut egui::Ui,
    c: &WindowCtx<'_>,
    atlas: &PictogramAtlas,
    project: usize,
    target: ProjectTarget,
    body_h: f32,
    action: &mut Option<Action>,
) {
    let world = c.world;
    let Some(p) = world.projects().get(project) else {
        return;
    };
    header(ui, c, atlas, &project_name(p), None, action);
    let chosen = p.target_type == target.target_type();
    let running = world.active_projects(c.player).find(|a| a.project == project && a.target == target);
    let occupied = running.and_then(|a| world.project_occupied_province(c.player, a.target));
    let block = (chosen && running.is_none())
        .then(|| world.project_check(c.player, project, target).err())
        .flatten()
        .map(|reason| errors::project_block_text(world, c.player, &p.cost, &reason));
    let button = if running.is_some() {
        Some(false)
    } else {
        chosen.then_some(true)
    };
    let button_h = if button.is_some() { theme::ACTION_H + 2.0 * theme::SPACE_XS } else { 0.0 };
    scroll(ui, ("prj_detail", project), (body_h - button_h).max(theme::NATION_ROW_H), |ui| {
        if let Some(name) = target_name(world, target, c.mode) {
            let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
            widgets::paint_row_divider(ui.painter(), row);
            let x = lead(ui.painter(), atlas, c, row, p.target_type, target, false);
            truncated(ui.painter(), row, x, &name, &theme::body(), theme::TEXT_PRIMARY, row.right() - x - theme::SPACE_SM);
        }
        paragraph(ui, &loc::scenario_text(&p.desc).unwrap_or_default(), theme::TEXT_SECONDARY);
        completion_facts(ui, atlas, world, p);
        if let Some(a) = running {
            let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
            let painter = ui.painter();
            widgets::paint_row_divider(painter, row);
            let pct = (a.progress.raw() * 100 / p.work.raw().max(1)).clamp(0, 100);
            let text = format!("{pct}%");
            let tw = widgets::text_width(painter, "100%", &theme::mono_small());
            let bar = Rect::from_min_size(
                Pos2::new(row.left() + theme::SPACE_SM, row.center().y - BAR_H * 0.5),
                Vec2::new(row.width() - 3.0 * theme::SPACE_SM - tw, BAR_H),
            );
            progress_bar(painter, widgets::snap_rect(bar), a.progress, p.work, occupied.is_some());
            widgets::paint_text_right(painter, row, row.right() - theme::SPACE_SM, &text, &theme::mono_small(), theme::TEXT_PRIMARY);
        }
        let days = if chosen { world.project_remaining_days(c.player, project, target) } else { None };
        if let Some(prov) = occupied {
            fact(ui, atlas, Picto::Pause, &loc::t("projects.stopped", "停止中"), "");
            paragraph(ui, &stopped_reason(world, prov, c.mode), theme::DANGER);
        } else {
            let label = if running.is_some() {
                loc::t("projects.days_left", "残り")
            } else {
                loc::t("projects.duration", "期間")
            };
            let value = match days {
                Some(d) => days_text(d),
                // 対象を選ぶ前は、速さ 1 のときの量だけを出す。
                None if !chosen => loc::tf("projects.work", "仕事量 {n}", &[("n", &format_fixed1(p.work))]),
                None => "—".to_string(),
            };
            fact(ui, atlas, Picto::Hourglass, &label, &value);
        }
        if chosen {
            if let Ok(speed) = world.project_speed(c.player, project, target) {
                let label = loc::t("projects.speed", "1日の進み");
                match breakdown::project_speed_page(world, c.player, project, target, c.mode) {
                    Some(page) => {
                        if fact_link(ui, atlas, Picto::Progress, &label, &format_fixed1(speed)) {
                            *action = Some(Action::Inspect(page));
                        }
                    }
                    None => fact(ui, atlas, Picto::Progress, &label, &format_fixed1(speed)),
                }
            }
        }
        if running.is_none() {
            let cost = screens::cost_text(world, &p.cost);
            fact(ui, atlas, Picto::Supply, &loc::t("projects.cost", "費用"), &cost);
        } else {
            let back = refund_text(world, project).unwrap_or_else(|| loc::t("projects.refund_none", "なし"));
            fact(ui, atlas, Picto::Supply, &loc::t("projects.refund", "やめると戻る"), &back);
        }
        if let Some(reason) = &block {
            paragraph(ui, reason, theme::DANGER);
        }
        if !chosen {
            let hint = match p.target_type {
                ProjectTargetType::Realm => pick_realm_hint(),
                _ => pick_province_hint(world),
            };
            paragraph(ui, &hint, theme::TEXT_PRIMARY);
        }
    });
    let Some(start) = button else {
        return;
    };
    ui.add_space(theme::SPACE_XS);
    let row = widgets::full_width_rect(ui, theme::ACTION_H);
    let rect = widgets::snap_rect(row.shrink2(egui::vec2(theme::SPACE_XS, 0.0)));
    if start && block.is_some() {
        widgets::paint_disabled_cell(ui.painter(), rect, &loc::t("projects.start", "始める"), &theme::body());
    } else if start {
        let tip = HoiTooltip::new(loc::t("projects.start", "始める")).line(full_name(world, project, target, c.mode));
        if widgets::label_button(ui, "prj_start", atlas, rect, Some(widgets::Glyph::Picto(Picto::Progress)), &loc::t("projects.start", "始める"), false, false, tip) {
            *action = Some(Action::Start { project, target });
        }
    } else {
        let tip = HoiTooltip::new(loc::t("projects.cancel", "やめる")).line(full_name(world, project, target, c.mode));
        if widgets::label_button(ui, "prj_cancel", atlas, rect, Some(widgets::Glyph::Geo(widgets::paint_stop_icon)), &loc::t("projects.cancel", "やめる"), false, true, tip) {
            *action = Some(Action::Cancel { project, target });
        }
    }
    ui.add_space(theme::SPACE_XS);
}

/// 確認ダイアログの本文: 何をやめるかと、戻る費用。
pub fn cancel_confirm_body(world: &World, project: usize, target: ProjectTarget, mode: UiMode) -> String {
    let name = full_name(world, project, target, mode);
    let back = match refund_text(world, project) {
        Some(v) => loc::tf("projects.confirm.refund", "戻る費用: {amount}", &[("amount", &v)]),
        None => loc::t("projects.confirm.no_refund", "費用は戻りません。"),
    };
    loc::tf("projects.confirm.body", "{name}をやめます。進み具合は失われます。\n{refund}", &[("name", &name), ("refund", &back)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_returns_to_the_nation_view_that_opened_it() {
        let mut nav = ProjectNav::default();
        assert!(!nav.is_open() && !nav.can_back());
        nav.open(Page::List);
        nav.push(Page::Detail { project: 0, target: ProjectTarget::None });
        assert!(nav.can_back() && nav.back().is_none() && nav.page() == Some(Page::List));
        assert!(nav.back().is_none() && nav.is_open(), "最初のページより前には戻らない");
        let mut origin = DipNav::default();
        origin.open(nation_view::DipPage::Realm(RealmId(2)));
        nav.open_from_nation(Page::Place(Place::Realm(RealmId(2))), origin.clone());
        assert_eq!(nav.back(), Some(origin));
        assert!(!nav.is_open());
    }
}
