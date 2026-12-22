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
use super::{format_percent1, gfx, loc, peace, realm_color, realm_display, theme, UiMode};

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
    dot: bool,
}

fn list_tag(world: &World, player: Option<RealmId>, r: RealmId) -> Option<Tag> {
    let tag = |text: String, color, dot| Some(Tag { text, color, dot });
    if world.is_realm_eliminated(r) {
        return tag(eliminated_label(), theme::TEXT_SECONDARY, false);
    }
    let p = player?;
    if world.same_top_realm(p, r) {
        tag(loc::t("hud.dip.you", "自陣営"), theme::TEXT_SECONDARY, false)
    } else if world.at_war(p, r) {
        tag(loc::t("hud.dip.at_war", "交戦中"), theme::DANGER, true)
    } else if world.is_allied(p, r) {
        tag(loc::t("hud.dip.allied", "同盟中"), theme::ACCENT, true)
    } else if let Some(days) = peace::truce_days_left(world, p, r) {
        tag(loc::tf("hud.dip.truce_tag", "停戦 あと{days}日", &[("days", &days.to_string())]), theme::TEXT_SECONDARY, false)
    } else if world.alliance_proposal_between(p, r).is_some_and(|x| x.to == world.top_realm(p)) {
        tag(loc::t("nview.tag_proposal", "提案あり"), theme::ACCENT, true)
    } else {
        None
    }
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
            .map(|t| widgets::ceil4(widgets::text_width(ui.painter(), &t.text, &theme::small()) + 2.0 * theme::SPACE_SM + theme::SPACE_MD))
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
                if tag.dot {
                    widgets::paint_status_dot_tag(painter, tag_r, &tag.text, tag.color);
                } else {
                    widgets::paint_status_tag(painter, tag_r, &tag.text, tag.color, Some(theme::SURFACE_SUNK));
                }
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

/// 関係の 1 行 (種類の名前と、相手の国の押せる名前)。
#[derive(Debug, PartialEq, Eq)]
pub struct RelationRow {
    pub label: String,
    /// `(相手の国, 名前の表示)`。定義順。
    pub chips: Vec<(RealmId, String)>,
}

/// 最上位の陣営 `r` の外交関係。相手のいない種類は行を出さない。
pub fn relation_rows(world: &World, r: RealmId, mode: UiMode) -> Vec<RelationRow> {
    let name = |o: RealmId| realm_display(world, o, mode);
    let others = |pairs: &BTreeSet<(RealmId, RealmId)>| -> Vec<RealmId> {
        let set: BTreeSet<RealmId> = pairs
            .iter()
            .filter_map(|&(a, b)| if a == r { Some(b) } else if b == r { Some(a) } else { None })
            .collect();
        set.into_iter().collect()
    };
    let chips = |ids: Vec<RealmId>| -> Vec<(RealmId, String)> { ids.into_iter().map(|o| (o, name(o))).collect() };
    let mut rows = Vec::new();
    let mut push = |label: String, chips: Vec<(RealmId, String)>| {
        if !chips.is_empty() {
            rows.push(RelationRow { label, chips });
        }
    };
    push(loc::t("nview.rel_war", "戦争"), chips(others(world.wars())));
    push(loc::t("nview.rel_alliance", "同盟"), chips(others(world.alliances())));
    let truces: Vec<(RealmId, String)> = world
        .realms
        .iter()
        .filter(|o| o.id.0 != 0 && o.parent.is_none() && o.id != r)
        .filter_map(|o| peace::truce_days_left(world, r, o.id).map(|d| (o.id, d)))
        .map(|(o, d)| (o, loc::tf("nview.truce_chip", "{name} あと{days}日", &[("name", &name(o)), ("days", &d.to_string())])))
        .collect();
    push(loc::t("nview.rel_truce", "停戦"), truces);
    if let Some(t) = world.coalition_of(r) {
        push(loc::t("nview.rel_coalition", "包囲網"), vec![(t, loc::tf("nview.versus", "対{name}", &[("name", &name(t))]))]);
    }
    if let Some(members) = world.coalitions().get(&r) {
        push(loc::t("nview.rel_targeted", "被包囲網"), chips(members.iter().copied().collect()));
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
}

impl Op {
    fn height(&self) -> f32 {
        match self {
            Op::Declare => theme::ACTION_H,
            Op::Peace => 2.0 * theme::DIV_ROW_H + OPS_PAD,
            Op::Alliance(a) => a.height(),
            Op::Coalition(_) => theme::MIN_TOUCH,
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
fn status_row(ui: &mut egui::Ui, c: &WindowCtx<'_>, snap: &gsg_core::DiplomacySnapshot, r: RealmId) {
    let world = c.world;
    let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
    let painter = ui.painter();
    widgets::paint_row_divider(painter, row);
    let ratio = format_percent1(snap.side_land_ratio(r));
    let units = world.units().iter().filter(|u| world.top_realm(u.owner) == r).count();
    let mut x = row.left() + theme::SPACE_SM;
    x += widgets::paint_text_left(painter, row, x, &loc::tf("hud.dip.ratio", "支配率 {ratio}", &[("ratio", &ratio)]), &theme::body(), theme::TEXT_PRIMARY);
    x += theme::SPACE_MD;
    widgets::paint_text_left(painter, row, x, &loc::tf("nview.units", "部隊 {n}", &[("n", &units.to_string())]), &theme::body(), theme::TEXT_PRIMARY);
    // 相手との関係 (脱落は観戦中も出す。中立なら何も出さない)。
    let tag = if snap.is_realm_eliminated(r) {
        Some(Tag { text: eliminated_label(), color: theme::TEXT_SECONDARY, dot: false })
    } else {
        // 一覧と同じ語を使う。提案中は状態ではないので出さない。
        list_tag(world, c.player, r).filter(|t| t.text != loc::t("nview.tag_proposal", "提案あり"))
    };
    if let Some(tag) = tag {
        let w = widgets::ceil4(widgets::text_width(painter, &tag.text, &theme::small()) + 2.0 * theme::SPACE_SM + theme::SPACE_MD);
        let tag_r = Rect::from_min_max(
            Pos2::new(row.right() - theme::SPACE_SM - w, row.center().y - theme::BADGE_H * 0.5),
            Pos2::new(row.right() - theme::SPACE_SM, row.center().y + theme::BADGE_H * 0.5),
        );
        if tag.dot {
            widgets::paint_status_dot_tag(painter, tag_r, &tag.text, tag.color);
        } else {
            widgets::paint_status_tag(painter, tag_r, &tag.text, tag.color, Some(theme::SURFACE_SUNK));
        }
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

fn relations_body(ui: &mut egui::Ui, c: &WindowCtx<'_>, rows: &[RelationRow], nav: &mut Option<NavAction>) {
    if rows.is_empty() {
        let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::INFO_ROW_H));
        let text = loc::t("nview.no_relations", "ほかの国との関係はありません");
        let painter = ui.painter();
        let g = widgets::layout_truncated(painter, &text, &theme::small(), theme::TEXT_SECONDARY, row.width() - 2.0 * theme::SPACE_SM);
        painter.galley(widgets::snap_pos(Pos2::new(row.left() + theme::SPACE_SM, row.center().y - g.size().y * 0.5)), g, theme::TEXT_SECONDARY);
        return;
    }
    ui.add_space(theme::SPACE_XS);
    let label_w = rows
        .iter()
        .map(|row| widgets::text_width(ui.painter(), &row.label, &theme::small()))
        .fold(0.0, f32::max);
    let label_w = widgets::ceil4(label_w + theme::SPACE_SM);
    for (i, rel) in rows.iter().enumerate() {
        let full = ui.available_width();
        let chip_left = theme::SPACE_SM + label_w;
        let max_w = (full - chip_left - theme::SPACE_SM).max(theme::MIN_TOUCH);
        // 名前の枠を左から詰め、入りきらなければ折り返す。
        let mut placed = Vec::new();
        let (mut x, mut line) = (0.0, 0usize);
        for (_, text) in &rel.chips {
            let w = widgets::ceil4(widgets::text_width(ui.painter(), text, &theme::small()) + 2.0 * theme::SPACE_SM)
                .clamp(theme::MIN_TOUCH, max_w);
            if x > 0.0 && x + w > max_w {
                x = 0.0;
                line += 1;
            }
            placed.push((x, line, w));
            x += w + theme::SPACE_XS;
        }
        let lines = line + 1;
        let h = lines as f32 * theme::MIN_TOUCH + (lines - 1) as f32 * theme::SPACE_XS;
        let row = widgets::snap_rect(widgets::full_width_rect(ui, h));
        let first = Rect::from_min_size(row.min, Vec2::new(row.width(), theme::MIN_TOUCH));
        widgets::paint_text_left(ui.painter(), first, row.left() + theme::SPACE_SM, &rel.label, &theme::small(), theme::TEXT_SECONDARY);
        for ((other, text), (dx, line, w)) in rel.chips.iter().zip(placed) {
            let chip = widgets::snap_rect(Rect::from_min_size(
                Pos2::new(row.left() + chip_left + dx, row.top() + line as f32 * (theme::MIN_TOUCH + theme::SPACE_XS)),
                Vec2::new(w, theme::MIN_TOUCH),
            ));
            let tip = HoiTooltip::new(realm_display(c.world, *other, c.mode))
                .icon(Picto::Flag, theme::TEXT_PRIMARY)
                .hint(loc::t("nview.open_hint", "タップで国の情報を開く"));
            let t = widgets::touch(ui, chip, ("dip_rel", i, other.0), tip, TouchKind::Action);
            let painter = ui.painter();
            let look = widgets::cell_look(false, false, t.hovered || t.pressed);
            widgets::paint_cell(painter, chip, look);
            let g = widgets::layout_truncated(painter, text, &theme::small(), look.fg, (w - 2.0 * theme::SPACE_SM).max(1.0));
            painter.galley(widgets::snap_pos(Pos2::new(chip.center().x - g.size().x * 0.5, chip.center().y - g.size().y * 0.5)), g, look.fg);
            if t.fired {
                *nav = Some(NavAction::Go(DipPage::Realm(*other)));
            }
        }
        ui.add_space(theme::SPACE_XS);
    }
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
    status_row(ui, c, &snap, r);
    relations_head(ui, c.on_diplomacy_map, atlas, r, nav);
    let ops = operations(world, &snap, c.player, r, c.mode);
    // 操作は下端に固定し、残りを関係の一覧にする。
    let list_h = (body_h - 2.0 * theme::INFO_ROW_H - ops_height(&ops)).max(theme::MIN_TOUCH);
    let rows = relation_rows(world, r, c.mode);
    egui::ScrollArea::vertical()
        .id_salt(("dip_relations", r.0))
        .max_height(list_h)
        .min_scrolled_height(list_h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            relations_body(ui, c, &rows, nav);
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
