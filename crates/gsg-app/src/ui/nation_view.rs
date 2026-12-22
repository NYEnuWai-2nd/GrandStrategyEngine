//! 国家ビュー: 外交の窓の 2 つのページ (一覧・国) と、窓の履歴。
//!
//! 画面 1 行ルール: 「国を押すと、その国の外交関係と、その国に対してできることが出る」
//!
//! 一覧は国を選ぶ場所で操作を置かない。情報と操作は国のページに集める。見てきたページの列 ([`DipNav`]) は
//! 表示だけの状態で、`World` にもセーブにも入らない。

use std::collections::BTreeSet;

use eframe::egui::{self, CornerRadius, Pos2, Rect, Sense, StrokeKind, Vec2};
use gsg_core::{RealmId, World};

use super::diplomacy::{self, AllianceOp, CoalitionOp};
use super::hud::{self, InspectorAction};
use super::icons::{self, Icon as Picto, PictogramAtlas};
use super::widgets::{self, Glyph, HoiTooltip, TouchKind};
use super::{format_percent1, gfx, loc, peace, projects, realm_color, realm_display, theme, UiMode};

// ---------------------------------------------------------------------------
// 窓のページと履歴
// ---------------------------------------------------------------------------

/// 外交の窓のページ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DipPage {
    /// 国を選ぶ一覧。
    List,
    /// 最上位の陣営の国家ビュー。
    Realm(RealmId),
}

/// 見てきたページの列 (末尾がいまのページ。空なら窓は閉じている)。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DipNav {
    pages: Vec<DipPage>,
}

impl DipNav {
    pub fn is_open(&self) -> bool {
        !self.pages.is_empty()
    }

    pub fn page(&self) -> Option<DipPage> {
        self.pages.last().copied()
    }

    /// いま出ている国家ビューの国。
    pub fn realm(&self) -> Option<RealmId> {
        match self.page() {
            Some(DipPage::Realm(r)) => Some(r),
            _ => None,
        }
    }

    pub fn can_back(&self) -> bool {
        self.pages.len() > 1
    }

    /// そのページだけの新しい履歴で開く。
    pub fn open(&mut self, page: DipPage) {
        self.pages = vec![page];
    }

    /// 窓の中の移動。見たページへ移るときは、そこまで戻った扱いにする。
    pub fn go(&mut self, page: DipPage) {
        match self.pages.iter().position(|&p| p == page) {
            Some(i) => self.pages.truncate(i + 1),
            None => self.pages.push(page),
        }
    }

    pub fn back(&mut self) {
        if self.can_back() {
            self.pages.pop();
        }
    }

    pub fn close(&mut self) {
        self.pages.clear();
    }

    /// 対象は常に最上位の陣営にする (属国になった国は宗主へ)。データの読み直しで消えた国のページは捨てる。
    pub fn normalize(&mut self, world: &World) {
        let valid = |p: &DipPage| match *p {
            DipPage::List => true,
            DipPage::Realm(r) => world.realm(r).is_some_and(|x| x.id.0 != 0 && x.parent.is_none()),
        };
        if self.pages.iter().all(valid) {
            return;
        }
        let old = std::mem::take(&mut self.pages);
        for page in old {
            let page = match page {
                DipPage::List => DipPage::List,
                DipPage::Realm(r) if world.realm(r).is_some() => {
                    let top = world.top_realm(r);
                    if top.0 == 0 {
                        continue;
                    }
                    DipPage::Realm(top)
                }
                DipPage::Realm(_) => continue,
            };
            self.go(page);
        }
    }
}

/// 窓の中の操作のうち、移動に関わるもの (ゲームへの命令は [`InspectorAction`])。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavAction {
    Close,
    Back,
    Go(DipPage),
    /// この国を中心にした外交マップへ切り替える。
    ShowOnMap(RealmId),
}

pub struct WindowCtx<'a> {
    pub world: &'a World,
    pub player: Option<RealmId>,
    pub mode: UiMode,
    pub compact: bool,
    pub page: DipPage,
    /// 外交マップを出しているか (中心は常にこの国なので「地図で見る」を出さない)。
    pub on_diplomacy_map: bool,
    pub can_back: bool,
}

/// 操作の段の上下左右の余白と、行の間隔。
const OPS_PAD: f32 = theme::SPACE_XS;

/// 見出しより下に使える高さ (844×390 で 270)。広い画面は下に余白を残す。
pub fn body_height(screen_h: f32, safe: theme::SafeInsets, compact: bool) -> f32 {
    let margin = if compact { 0.0 } else { theme::SPACE_LG };
    (screen_h - safe.top - safe.bottom - theme::LEFT_TOP - theme::WIN_HEAD_H - 2.0 * theme::PANEL_BORDER_WIDTH - margin)
        .max(theme::NATION_ROW_H * 2.0)
}

/// 関係の行の国旗の大きさ (3:2)。
const REL_FLAG: Vec2 = Vec2::new(36.0, 24.0);

/// 外交の窓 (一覧か国家ビュー)。
pub fn window(ctx: &egui::Context, c: &WindowCtx<'_>) -> (Option<NavAction>, Vec<InspectorAction>) {
    let mut nav = None;
    let mut actions = Vec::new();
    let atlas = icons::atlas(ctx);
    let screen = ctx.content_rect();
    let safe = theme::safe_insets(ctx);
    let left = if c.compact { theme::TL_ROW_LEFT_COMPACT } else { theme::TL_ROW_LEFT };
    let width = widgets::ceil4((screen.width() - safe.left - safe.right - theme::MODAL_SCREEN_PAD).min(76.0 * theme::U));
    let body_h = body_height(screen.height(), safe, c.compact);
    egui::Area::new(hud::diplomacy_popup_id())
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::LEFT_TOP, egui::vec2(left, theme::LEFT_TOP) + safe.offset_for(egui::Align2::LEFT_TOP))
        .show(ctx, |ui| {
            widgets::bw_panel_frame().show(ui, |ui| {
                ui.set_width(width - 2.0 * theme::PANEL_BORDER_WIDTH);
                // Area は前フレームの大きさを引き継ぐので、窓を広げ直したときも高さを制限しない。
                ui.set_max_height(screen.height());
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                match c.page {
                    DipPage::List => list_page(ui, c, &atlas, body_h, &mut nav),
                    DipPage::Realm(r) => realm_page(ui, c, &atlas, r, body_h, &mut nav, &mut actions),
                }
            });
        });
    (nav, actions)
}

// ---------------------------------------------------------------------------
// 一覧
// ---------------------------------------------------------------------------

/// 一覧の右端の関係のタグ (中立の国には出さない)。
struct Tag {
    text: String,
    color: egui::Color32,
    icon: Option<Picto>,
}

impl Tag {
    fn width(&self, painter: &egui::Painter) -> f32 {
        let icon_w = if self.icon.is_some() { widgets::GLYPH_PX + theme::SPACE_XS } else { 0.0 };
        widgets::ceil4(widgets::text_width(painter, &self.text, &theme::small()) + icon_w + 2.0 * theme::SPACE_SM)
    }

    fn paint(&self, painter: &egui::Painter, atlas: &PictogramAtlas, rect: Rect) {
        match self.icon {
            Some(icon) => widgets::paint_status_icon_tag(painter, atlas, rect, icon, &self.text, self.color),
            None => widgets::paint_status_tag(painter, rect, &self.text, self.color, Some(theme::SURFACE_SUNK)),
        }
    }
}

fn list_tag(world: &World, player: Option<RealmId>, r: RealmId) -> Option<Tag> {
    let tag = |text: String, color, icon| Some(Tag { text, color, icon });
    if world.is_realm_eliminated(r) {
        return tag(eliminated_label(), theme::TEXT_SECONDARY, None);
    }
    let p = player?;
    if world.same_top_realm(p, r) {
        tag(loc::t("hud.dip.you", "自陣営"), theme::TEXT_SECONDARY, None)
    } else if world.at_war(p, r) {
        tag(loc::t("hud.dip.at_war", "交戦中"), theme::DANGER, Some(Picto::Swords))
    } else if world.is_allied(p, r) {
        tag(loc::t("hud.dip.allied", "同盟中"), theme::ACCENT, Some(Picto::Shield))
    } else if let Some(days) = peace::truce_days_left(world, p, r) {
        tag(loc::tf("hud.dip.truce_tag", "停戦 あと{days}日", &[("days", &days.to_string())]), theme::TEXT_SECONDARY, Some(Picto::Hourglass))
    } else if world.alliance_proposal_between(p, r).is_some_and(|x| x.to == world.top_realm(p)) {
        tag(loc::t("nview.tag_proposal", "提案あり"), theme::ACCENT, Some(Picto::Shield))
    } else {
        None
    }
}

fn truce_days_text(days: &str) -> String {
    loc::tf("nview.truce_days", "{days}日", &[("days", days)])
}

fn eliminated_label() -> String {
    loc::t("nview.eliminated", "脱落")
}

fn list_page(ui: &mut egui::Ui, c: &WindowCtx<'_>, atlas: &PictogramAtlas, body_h: f32, nav: &mut Option<NavAction>) {
    let world = c.world;
    let close_tip = loc::t("hud.close_esc", "閉じる (Esc)");
    if widgets::window_header(ui, atlas, Some(Picto::Globe), &loc::t("hud.tip.dip_title", "外交・勢力一覧"), None, "dip_close", &close_tip) {
        *nav = Some(NavAction::Close);
    }
    let gfx = gfx::current(ui.ctx());
    egui::ScrollArea::vertical().max_height(body_h).min_scrolled_height(body_h).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let snap = gsg_core::DiplomacySnapshot::new(world);
        if let Some(t) = diplomacy::paint_coalition_section(ui, world, &snap, c.mode) {
            *nav = Some(NavAction::Go(DipPage::Realm(t)));
        }
        let rows: Vec<(&gsg_core::Realm, Option<Tag>)> = world
            .realms
            .iter()
            .filter(|r| r.id.0 != 0 && r.parent.is_none())
            .map(|r| (r, list_tag(world, c.player, r.id)))
            .collect();
        // タグの列は、この一覧でいちばん長いタグに合わせる (支配率の位置がそろう)。
        let tag_col = rows
            .iter()
            .filter_map(|(_, t)| t.as_ref())
            .map(|t| t.width(ui.painter()))
            .fold(0.0, f32::max);
        for (r, tag) in rows {
            let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::NATION_ROW_H));
            let name = realm_display(world, r.id, c.mode);
            let ratio = format_percent1(snap.side_land_ratio(r.id));
            let tip = HoiTooltip::new(&name)
                .icon(Picto::Flag, theme::TEXT_PRIMARY)
                .summary(loc::tf("hud.dip.ratio", "支配率 {ratio}", &[("ratio", &ratio)]), theme::TEXT_PRIMARY)
                .hint(loc::t("nview.open_hint", "タップで国の情報を開く"));
            let t = widgets::touch(ui, row, ("dip_row", r.id.0), tip, TouchKind::Action);
            let painter = ui.painter();
            if t.hovered || t.pressed {
                widgets::paint_row_hover(painter, row);
            }
            widgets::paint_row_divider(painter, row);
            let flag_r = Rect::from_center_size(Pos2::new(row.left() + 20.0, row.center().y), Vec2::new(24.0, 16.0));
            widgets::paint_realm_flag_tex(painter, flag_r, realm_color(world, r.id), r.id.0, gfx.flag(&r.tag));
            let edge = row.right() - theme::SPACE_SM;
            widgets::paint_chevron_right(painter, row, edge, theme::TEXT_SECONDARY);
            let tag_right = edge - widgets::CHEVRON_SLOT;
            if let Some(tag) = &tag {
                let tag_r = Rect::from_min_max(
                    Pos2::new(tag_right - tag_col, row.center().y - theme::BADGE_H * 0.5),
                    Pos2::new(tag_right, row.center().y + theme::BADGE_H * 0.5),
                );
                tag.paint(painter, atlas, tag_r);
            }
            let ratio_right = tag_right - if tag_col > 0.0 { tag_col + theme::SPACE_SM } else { 0.0 };
            let ratio_w = widgets::text_width(painter, &ratio, &theme::mono_small());
            widgets::paint_text_right(painter, row, ratio_right, &ratio, &theme::mono_small(), theme::TEXT_SECONDARY);
            let x = flag_r.right() + theme::SPACE_SM;
            let max_w = (ratio_right - ratio_w - theme::SPACE_SM - x).max(20.0);
            let g = widgets::layout_truncated(painter, &name, &theme::body(), theme::TEXT_PRIMARY, max_w);
            painter.galley(widgets::snap_pos(Pos2::new(x, row.center().y - g.size().y * 0.5)), g, theme::TEXT_PRIMARY);
            if t.fired {
                *nav = Some(NavAction::Go(DipPage::Realm(r.id)));
            }
        }
    });
}

// ---------------------------------------------------------------------------
// 外交関係
// ---------------------------------------------------------------------------

/// 関係の 1 行 (種類のアイコンと名前、相手の国の押せる国旗)。
#[derive(Debug, PartialEq, Eq)]
pub struct RelationRow {
    pub icon: Picto,
    pub label: String,
    /// 定義順。
    pub chips: Vec<RelationChip>,
}

/// 関係の相手 1 国。国旗だけで出し (旗の画像が無い国は国名も添える)、国名は長押し・ホバーと、押した先のページで見せる。
#[derive(Debug, PartialEq, Eq)]
pub struct RelationChip {
    pub realm: RealmId,
    /// 国旗の前の短い文字 (包囲網の標的の「対」)。
    pub before: Option<String>,
    /// 国旗の後の短い文字 (停戦の残り日数)。
    pub after: Option<String>,
}

/// 最上位の陣営 `r` の外交関係。相手のいない種類は行を出さない。
pub fn relation_rows(world: &World, r: RealmId) -> Vec<RelationRow> {
    let others = |pairs: &BTreeSet<(RealmId, RealmId)>| -> BTreeSet<RealmId> {
        pairs
            .iter()
            .filter_map(|&(a, b)| if a == r { Some(b) } else if b == r { Some(a) } else { None })
            .collect()
    };
    let flags = |ids: BTreeSet<RealmId>| -> Vec<RelationChip> {
        ids.into_iter().map(|realm| RelationChip { realm, before: None, after: None }).collect()
    };
    let mut rows = Vec::new();
    let mut push = |icon: Picto, label: String, chips: Vec<RelationChip>| {
        if !chips.is_empty() {
            rows.push(RelationRow { icon, label, chips });
        }
    };
    push(Picto::Swords, loc::t("nview.rel_war", "戦争"), flags(others(world.wars())));
    push(Picto::Shield, loc::t("nview.rel_alliance", "同盟"), flags(others(world.alliances())));
    let truces = world
        .realms
        .iter()
        .filter(|o| o.id.0 != 0 && o.parent.is_none() && o.id != r)
        .filter_map(|o| {
            let days = peace::truce_days_left(world, r, o.id)?.to_string();
            Some(RelationChip { realm: o.id, before: None, after: Some(truce_days_text(&days)) })
        })
        .collect();
    push(Picto::Hourglass, loc::t("nview.rel_truce", "停戦"), truces);
    if let Some(realm) = world.coalition_of(r) {
        let chip = RelationChip { realm, before: Some(loc::t("nview.versus", "対")), after: None };
        push(Picto::Coalition, loc::t("nview.rel_coalition", "包囲網"), vec![chip]);
    }
    if let Some(members) = world.coalitions().get(&r) {
        push(Picto::Coalition, loc::t("nview.rel_targeted", "被包囲網"), flags(members.iter().copied().collect()));
    }
    rows
}

// ---------------------------------------------------------------------------
// 操作
// ---------------------------------------------------------------------------

/// 国家ビューの下端に固定する操作 (上から順)。
#[derive(Debug, PartialEq, Eq)]
pub enum Op {
    Declare,
    Peace,
    Alliance(AllianceOp),
    Coalition(CoalitionOp),
    /// M7d-1: この国が対象の仕事を開く行 (進行中の数, 始められる数)。
    Projects(usize, usize),
}

impl Op {
    fn height(&self) -> f32 {
        match self {
            Op::Declare => theme::ACTION_H,
            Op::Peace => 2.0 * theme::DIV_ROW_H + OPS_PAD,
            Op::Alliance(a) => a.height(),
            Op::Coalition(_) | Op::Projects(..) => theme::MIN_TOUCH,
        }
    }
}

/// 自国 `player` が国 `r` にできること。自国・観戦中・脱落した国には何も出さない。
pub fn operations(world: &World, snap: &gsg_core::DiplomacySnapshot, player: Option<RealmId>, r: RealmId, mode: UiMode) -> Vec<Op> {
    let mut ops = Vec::new();
    let Some(p) = player else {
        return ops;
    };
    if world.same_top_realm(p, r) || snap.is_realm_eliminated(p) || snap.is_realm_eliminated(r) {
        return ops;
    }
    if world.at_war(p, r) {
        ops.push(Op::Peace);
    } else {
        if !world.is_allied(p, r) && peace::truce_days_left(world, p, r).is_none() {
            ops.push(Op::Declare);
        }
        // 停戦中の可否は `alliance_op` が決める (届いている提案への答えは停戦中でも出す)。
        if let Some(a) = diplomacy::alliance_op(world, snap, p, r) {
            ops.push(Op::Alliance(a));
        }
    }
    if let Some(c) = diplomacy::coalition_op(world, snap, p, r, mode) {
        ops.push(Op::Coalition(c));
    }
    if let Some((running, startable)) = projects::realm_counts(world, p, r) {
        ops.push(Op::Projects(running, startable));
    }
    ops
}

fn ops_height(ops: &[Op]) -> f32 {
    if ops.is_empty() {
        return 0.0;
    }
    ops.iter().map(Op::height).sum::<f32>() + OPS_PAD * (ops.len() as f32 + 1.0)
}

#[allow(clippy::too_many_arguments)]
fn paint_operations(
    ui: &mut egui::Ui,
    c: &WindowCtx<'_>,
    atlas: &PictogramAtlas,
    snap: &gsg_core::DiplomacySnapshot,
    r: RealmId,
    ops: &[Op],
    actions: &mut Vec<InspectorAction>,
) {
    if ops.is_empty() {
        return;
    }
    let (world, mode) = (c.world, c.mode);
    let Some(p) = c.player else {
        return;
    };
    let line = widgets::full_width_rect(ui, 0.0);
    widgets::paint_row_divider(ui.painter(), line);
    egui::Frame::NONE.inner_margin(egui::Margin::same(OPS_PAD as i8)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(0.0, OPS_PAD);
        for op in ops {
            match op {
                Op::Declare => declare_button(ui, c, atlas, snap, p, r, actions),
                Op::Peace => peace::paint_option_rows(ui, world, p, r, mode, actions),
                Op::Alliance(a) => diplomacy::paint_alliance_op(ui, world, snap, p, r, mode, a, actions),
                Op::Coalition(a) => diplomacy::paint_coalition_op(ui, world, r, mode, a, actions),
                Op::Projects(running, startable) => projects_button(ui, c, atlas, r, *running, *startable, actions),
            }
        }
    });
}

fn declare_button(
    ui: &mut egui::Ui,
    c: &WindowCtx<'_>,
    atlas: &PictogramAtlas,
    snap: &gsg_core::DiplomacySnapshot,
    player: RealmId,
    r: RealmId,
    actions: &mut Vec<InspectorAction>,
) {
    let world = c.world;
    let name = realm_display(world, r, c.mode);
    let ratio = format_percent1(snap.side_land_ratio(r));
    let mut tip = HoiTooltip::new(loc::tf("hud.dip.declare_title", "{name}へ宣戦布告", &[("name", &name)]))
        .icon(Picto::Swords, theme::DANGER)
        .summary(loc::tf("hud.dip.their_ratio", "相手の支配率 {ratio}", &[("ratio", &ratio)]), theme::DANGER)
        .line(loc::t("hud.dip.declare_line", "戦争状態に入り、この陣営の領土へ進軍できるようになります"))
        .note(loc::tf("hud.dip.declare_note", "戦争は講和で終えられます{suffix}", &[("suffix", &peace::truce_suffix(world))]))
        .hint(loc::t("hud.dip.confirm_hint", "タップで確認ダイアログを開きます"));
    // M6: 同盟・包囲網で自動参戦する陣営がいれば 1 行だけ添える (詳しくは確認ダイアログ)。
    if !world.preview_war_callers_with(snap, player, r).is_empty() {
        tip = tip.note(loc::t("diplomacy.war.tip_note", "宣戦すると、同盟・包囲網の陣営が自動で参戦します（確認ダイアログに表示）"));
    }
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::ACTION_H));
    if widgets::label_button(
        ui,
        ("dip_war", r.0),
        atlas,
        rect,
        Some(Glyph::Picto(Picto::Swords)),
        &loc::t("hud.dip.declare_war", "宣戦布告"),
        false,
        true,
        tip,
    ) {
        actions.push(InspectorAction::DeclareWar(r));
    }
}

/// この国が対象の仕事の行 (画面に出す名前と、進行中の数か始められる数)。押すと仕事の窓が開く。
fn projects_button(
    ui: &mut egui::Ui,
    c: &WindowCtx<'_>,
    atlas: &PictogramAtlas,
    r: RealmId,
    running: usize,
    startable: usize,
    actions: &mut Vec<InspectorAction>,
) {
    let title = projects::title(c.world);
    let count = if running > 0 {
        loc::tf("projects.row_running", "進行中 {n}", &[("n", &running.to_string())])
    } else {
        loc::tf("projects.row_startable", "{n} 件", &[("n", &startable.to_string())])
    };
    let label = format!("{title}  {count}");
    let tip = HoiTooltip::new(title)
        .icon(Picto::Progress, theme::TEXT_PRIMARY)
        .summary(count, theme::TEXT_PRIMARY)
        .hint(loc::t("projects.open_hint", "タップで詳細を開く"));
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::MIN_TOUCH));
    if widgets::label_button(ui, ("dip_projects", r.0), atlas, rect, Some(Glyph::Picto(Picto::Progress)), &label, false, false, tip) {
        actions.push(InspectorAction::OpenProjects(projects::Place::Realm(r)));
    }
}

// ---------------------------------------------------------------------------
// 国のページ
// ---------------------------------------------------------------------------

/// 国のページの見出し: 戻る `‹` (戻る先があるとき)・国旗・国名・閉じる `×`。
fn nation_header(ui: &mut egui::Ui, c: &WindowCtx<'_>, r: RealmId, nav: &mut Option<NavAction>) {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::WIN_HEAD_H));
    let button = |x: f32| Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::splat(theme::CLOSE_BTN));
    let close_r = button(rect.right() - theme::CLOSE_BTN);
    let back_r = button(rect.left());
    let close_label = loc::t("hud.close_esc", "閉じる (Esc)");
    let back_label = loc::t("inspect.back", "前のページへ戻る");
    let hit = |ui: &mut egui::Ui, rect: Rect, salt: &str, label: &str| {
        let resp = ui.interact(rect, ui.scope_id().with(salt), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        resp
    };
    let close = hit(ui, close_r, "dip_close", &close_label);
    let back = c.can_back.then(|| hit(ui, back_r, "dip_back", &back_label));
    let gfx = gfx::current(ui.ctx());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, theme::HEADER_BG);
    painter.rect_stroke(rect, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
    let mut x = if c.can_back { back_r.right() + theme::SPACE_XS } else { rect.left() + theme::SPACE_SM };
    let flag_r = Rect::from_center_size(Pos2::new(x + 12.0, rect.center().y), Vec2::new(24.0, 16.0));
    let tag = c.world.realm(r).map(|x| x.tag.clone()).unwrap_or_default();
    widgets::paint_realm_flag_tex(painter, flag_r, realm_color(c.world, r), r.0, gfx.flag(&tag));
    x = flag_r.right() + theme::SPACE_SM;
    let name = realm_display(c.world, r, c.mode);
    let g = widgets::layout_truncated(painter, &name, &theme::large(), theme::HEADER_FG, (close_r.left() - theme::SPACE_XS - x).max(20.0));
    painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - g.size().y * 0.5)), g, theme::HEADER_FG);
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
        *nav = Some(NavAction::Close);
    }
    if back.is_some_and(|b| b.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(back_label).clicked()) {
        *nav = Some(NavAction::Back);
    }
}

/// 状態の段: 支配率・部隊の数・自国との関係。
fn status_row(ui: &mut egui::Ui, c: &WindowCtx<'_>, atlas: &PictogramAtlas, snap: &gsg_core::DiplomacySnapshot, r: RealmId) {
    let world = c.world;
    let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
    let painter = ui.painter();
    widgets::paint_row_divider(painter, row);
    let ratio = format_percent1(snap.side_land_ratio(r));
    let units = world.units().iter().filter(|u| world.top_realm(u.owner) == r).count();
    // 相手との関係 (脱落は観戦中も出す。中立なら何も出さない)。
    let tag = if snap.is_realm_eliminated(r) {
        Some(Tag { text: eliminated_label(), color: theme::TEXT_SECONDARY, icon: None })
    } else {
        // 一覧と同じ語を使う。提案中は状態ではないので出さない。停戦は砂時計があるので日数だけにする。
        list_tag(world, c.player, r).filter(|t| t.text != loc::t("nview.tag_proposal", "提案あり")).map(|t| match t.icon {
            Some(Picto::Hourglass) => {
                let days = c.player.and_then(|p| peace::truce_days_left(world, p, r)).unwrap_or(0).to_string();
                Tag { text: truce_days_text(&days), ..t }
            }
            _ => t,
        })
    };
    let mut right = row.right() - theme::SPACE_SM;
    if let Some(tag) = tag {
        let w = tag.width(painter);
        let tag_r = Rect::from_min_max(
            Pos2::new(right - w, row.center().y - theme::BADGE_H * 0.5),
            Pos2::new(right, row.center().y + theme::BADGE_H * 0.5),
        );
        tag.paint(painter, atlas, tag_r);
        right = tag_r.left();
    }
    // 幅が足りなければ「支配率」「部隊」の語を省き、上段のバーと同じアイコンと数だけにする。
    let units = units.to_string();
    let mut texts = [
        (Picto::Crown, loc::tf("hud.dip.ratio", "支配率 {ratio}", &[("ratio", &ratio)])),
        (Picto::Helmet, loc::tf("nview.units", "部隊 {n}", &[("n", &units)])),
    ];
    let icon_w = 2.0 * theme::SPACE_SM + widgets::GLYPH_PX;
    let total: f32 = texts.iter().map(|(_, t)| icon_w + widgets::text_width(painter, t, &theme::body())).sum();
    if row.left() + total > right {
        texts[0].1 = ratio;
        texts[1].1 = units;
    }
    let mut x = row.left();
    for (icon, text) in &texts {
        let cell = Rect::from_min_max(Pos2::new(x, row.top()), row.max);
        x = widgets::paint_row_icon(painter, atlas, cell, *icon, theme::TEXT_PRIMARY);
        x += widgets::paint_text_left(painter, row, x, text, &theme::body(), theme::TEXT_PRIMARY);
    }
}

/// 「外交関係」の見出しと「地図で見る」(外交マップの間は出さない)。
fn relations_head(ui: &mut egui::Ui, on_diplomacy_map: bool, atlas: &PictogramAtlas, r: RealmId, nav: &mut Option<NavAction>) {
    let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
    ui.painter().rect_filled(row, CornerRadius::ZERO, theme::SURFACE_SUNK);
    widgets::paint_text_left(ui.painter(), row, row.left() + theme::SPACE_SM, &loc::t("nview.relations", "外交関係"), &theme::body(), theme::TEXT_PRIMARY);
    if on_diplomacy_map {
        return;
    }
    let label = loc::t("nview.show_map", "地図で見る");
    let w = widgets::ceil4(widgets::text_width(ui.painter(), &label, &theme::body()) + 3.0 * theme::SPACE_SM + widgets::GLYPH_PX);
    let button = Rect::from_min_max(Pos2::new(row.right() - w, row.top()), row.max);
    let tip = HoiTooltip::new(label.clone())
        .icon(Picto::Globe, theme::TEXT_PRIMARY)
        .line(loc::t("nview.show_map_line", "この国を中心にした外交マップに切り替えます"));
    if widgets::label_button(ui, "dip_show_map", atlas, button, Some(Glyph::Picto(Picto::Globe)), &label, false, false, tip) {
        *nav = Some(NavAction::ShowOnMap(r));
    }
}

fn relations_body(ui: &mut egui::Ui, c: &WindowCtx<'_>, atlas: &PictogramAtlas, rows: &[RelationRow], nav: &mut Option<NavAction>) {
    if rows.is_empty() {
        let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
        let text = loc::t("nview.no_relations", "ほかの国との関係はありません");
        let painter = ui.painter();
        let g = widgets::layout_truncated(painter, &text, &theme::small(), theme::TEXT_SECONDARY, row.width() - 2.0 * theme::SPACE_SM);
        painter.galley(widgets::snap_pos(Pos2::new(row.left() + theme::SPACE_SM, row.center().y - g.size().y * 0.5)), g, theme::TEXT_SECONDARY);
        return;
    }
    ui.add_space(theme::SPACE_XS);
    let gfx = gfx::current(ui.ctx());
    let label_w = rows
        .iter()
        .map(|row| widgets::text_width(ui.painter(), &row.label, &theme::small()))
        .fold(0.0, f32::max);
    let chip_left = widgets::ceil4(2.0 * theme::SPACE_SM + widgets::GLYPH_PX + label_w + theme::SPACE_SM);
    let flag_of = |r: RealmId| c.world.realm(r).and_then(|x| gfx.flag(&x.tag));
    // 旗の画像が無い国は、色と紋章だけでは見分けにくいので国名も添える。
    let after_of = |chip: &RelationChip| -> Option<String> {
        if flag_of(chip.realm).is_some() {
            return chip.after.clone();
        }
        let name = realm_display(c.world, chip.realm, c.mode);
        Some(chip.after.as_ref().map_or(name.clone(), |t| format!("{name} {t}")))
    };
    for (i, rel) in rows.iter().enumerate() {
        let max_w = (ui.available_width() - chip_left - theme::SPACE_SM).max(theme::MIN_TOUCH);
        // 国旗の枠を左から詰め、入りきらなければ折り返す。
        let mut placed = Vec::new();
        let (mut x, mut line) = (0.0, 0usize);
        for chip in &rel.chips {
            let text_w = |t: &Option<String>| t.as_ref().map_or(0.0, |t| widgets::text_width(ui.painter(), t, &theme::small()) + theme::SPACE_XS);
            let after = after_of(chip);
            let w = widgets::ceil4(REL_FLAG.x + 2.0 * theme::SPACE_XS + text_w(&chip.before) + text_w(&after)).min(max_w);
            if x > 0.0 && x + w > max_w {
                x = 0.0;
                line += 1;
            }
            placed.push((x, line, w, after));
            x += w + theme::SPACE_XS;
        }
        let lines = line + 1;
        let h = lines as f32 * theme::MIN_TOUCH + (lines - 1) as f32 * theme::SPACE_XS;
        let row = widgets::snap_rect(widgets::full_width_rect(ui, h));
        let first = Rect::from_min_size(row.min, Vec2::new(row.width(), theme::MIN_TOUCH));
        let label_x = widgets::paint_row_icon(ui.painter(), atlas, first, rel.icon, theme::TEXT_PRIMARY);
        widgets::paint_text_left(ui.painter(), first, label_x, &rel.label, &theme::small(), theme::TEXT_SECONDARY);
        for (chip, (dx, line, w, after)) in rel.chips.iter().zip(placed) {
            let other = chip.realm;
            let rect = widgets::snap_rect(Rect::from_min_size(
                Pos2::new(row.left() + chip_left + dx, row.top() + line as f32 * (theme::MIN_TOUCH + theme::SPACE_XS)),
                Vec2::new(w, theme::MIN_TOUCH),
            ));
            #[cfg(test)]
            ui.ctx().data_mut(|d| d.insert_temp(relation_chip_id(other), rect));
            let tip = HoiTooltip::new(realm_display(c.world, other, c.mode))
                .icon(rel.icon, theme::TEXT_PRIMARY)
                .hint(loc::t("nview.open_hint", "タップで国の情報を開く"));
            let t = widgets::touch(ui, rect, ("dip_rel", i, other.0), tip, TouchKind::Action);
            let painter = ui.painter();
            let look = widgets::cell_look(false, false, t.hovered || t.pressed);
            widgets::paint_cell(painter, rect, look);
            let mut x = rect.left() + theme::SPACE_XS;
            if let Some(text) = &chip.before {
                x += widgets::paint_text_left(painter, rect, x, text, &theme::small(), look.fg) + theme::SPACE_XS;
            }
            let flag_r = Rect::from_min_size(Pos2::new(x, rect.center().y - REL_FLAG.y * 0.5), REL_FLAG);
            widgets::paint_realm_flag_tex(painter, flag_r, realm_color(c.world, other), other.0, flag_of(other));
            if let Some(text) = &after {
                let x = flag_r.right() + theme::SPACE_XS;
                let g = widgets::layout_truncated(painter, text, &theme::small(), look.fg, (rect.right() - theme::SPACE_XS - x).max(1.0));
                painter.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - g.size().y * 0.5)), g, look.fg);
            }
            if t.fired {
                *nav = Some(NavAction::Go(DipPage::Realm(other)));
            }
        }
        ui.add_space(theme::SPACE_XS);
    }
}

/// テストが国旗の枠を押すための、最後に描いた位置の置き場。
#[cfg(test)]
pub fn relation_chip_id(r: RealmId) -> egui::Id {
    egui::Id::unique(("dip_rel_rect", r.0))
}

fn realm_page(
    ui: &mut egui::Ui,
    c: &WindowCtx<'_>,
    atlas: &PictogramAtlas,
    r: RealmId,
    body_h: f32,
    nav: &mut Option<NavAction>,
    actions: &mut Vec<InspectorAction>,
) {
    let world = c.world;
    let snap = gsg_core::DiplomacySnapshot::new(world);
    nation_header(ui, c, r, nav);
    status_row(ui, c, atlas, &snap, r);
    relations_head(ui, c.on_diplomacy_map, atlas, r, nav);
    let ops = operations(world, &snap, c.player, r, c.mode);
    // 操作は下端に固定し、残りを関係の一覧にする。
    let list_h = (body_h - 2.0 * theme::INFO_ROW_H - ops_height(&ops)).max(theme::MIN_TOUCH);
    let rows = relation_rows(world, r);
    egui::ScrollArea::vertical()
        .id_salt(("dip_relations", r.0))
        .max_height(list_h)
        .min_scrolled_height(list_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            relations_body(ui, c, atlas, &rows, nav);
        });
    paint_operations(ui, c, atlas, &snap, r, &ops, actions);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_truncates_on_a_revisit_and_back_stops_at_the_first_page() {
        let (a, b) = (DipPage::Realm(RealmId(1)), DipPage::Realm(RealmId(2)));
        let mut nav = DipNav::default();
        assert!(!nav.is_open() && nav.page().is_none());
        nav.open(DipPage::List);
        assert!(!nav.can_back());
        nav.go(a);
        nav.go(b);
        nav.go(a);
        assert_eq!((nav.page(), nav.pages.len()), (Some(a), 2), "見たページへは戻った扱い");
        nav.go(b);
        nav.go(a);
        nav.go(b);
        assert_eq!(nav.pages.len(), 3, "行き来しても伸び続けない");
        nav.back();
        nav.back();
        nav.back();
        assert_eq!(nav.page(), Some(DipPage::List), "最初のページより前には戻らない");
        nav.open(b);
        assert!(!nav.can_back() && nav.realm() == Some(RealmId(2)));
        nav.close();
        assert!(!nav.is_open());
    }
}
