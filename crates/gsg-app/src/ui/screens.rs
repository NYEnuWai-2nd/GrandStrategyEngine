//! 画面全体に近い大きな要素: 国選択・終局画面・メニュー・確認ダイアログ。
//!
//! すべて直角・1 px の枠・4 px 格子・トークンの色だけで、押す・タップするだけで操作できる
//! (ホバーやキーボードにしかない操作は作らない)。

use std::path::PathBuf;

use eframe::egui::{self, Color32, Pos2, Rect, Sense};
use gsg_core::{Fixed, MatchEndReason, MatchOutcome, RealmId, World};

use super::theme;
use super::widgets::{self, ButtonStyle};
use super::{format_fixed1, format_percent1, realm_color, UiMode};
use crate::saves::SaveEntry;

/// 枠付きの中央・隅のパネルを出す共通部品。`content` は幅 `width` の中に縦に積む。
fn panel(
    ctx: &egui::Context,
    id: &'static str,
    order: egui::Order,
    anchor: egui::Align2,
    offset: egui::Vec2,
    width: f32,
    content: impl FnOnce(&mut egui::Ui),
) {
    egui::Area::new(egui::Id::unique(id))
        .fade_in(false)
        .order(order)
        .anchor(anchor, offset)
        .show(ctx, |ui| {
            let inner = egui::Frame::NONE.fill(theme::SURFACE_BG).show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                content(ui);
            });
            widgets::paint_frame(ui.painter(), inner.response.rect);
        });
}

/// 見出し帯 (塗りと左の文字)。右端に閉じるアイコンを置くなら `close` を `true` にして、押されたかを返す。
fn header(ui: &mut egui::Ui, fill: Color32, fg: Color32, title: &str, close: bool) -> bool {
    let rect = widgets::full_width_rect(ui, theme::BAR_H);
    ui.painter().rect_filled(rect, theme::CORNER_RADIUS, fill);
    widgets::paint_text_left(ui.painter(), rect, rect.left() + theme::SPACE_MD, title, &theme::large(), fg);
    let mut clicked = false;
    if close {
        let r = Rect::from_center_size(
            Pos2::new(rect.right() - theme::SPACE_SM - theme::ICON_BOX / 2.0, rect.center().y),
            egui::vec2(theme::ICON_BOX, theme::ICON_BOX),
        );
        let resp = ui.interact(r, ui.scope_id().with("header_close"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, theme::Icon::Close.name()));
        if resp.hovered() {
            ui.painter().rect_filled(r, theme::CORNER_RADIUS, theme::TEXT_SECONDARY);
        }
        theme::paint_icon(ui.painter(), r, theme::Icon::Close, fg);
        clicked = resp.on_hover_text("閉じる").clicked();
    }
    clicked
}

// ---------------------------------------------------------------------------
// 順位表 (国選択・終局画面で共用)
// ---------------------------------------------------------------------------

/// 最上位陣営ごとの現況。
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub realm: RealmId,
    pub name: String,
    pub color: Color32,
    /// 支配する陸プロヴィンスの数。
    pub land: u32,
    /// 全陸プロヴィンスに対する割合。
    pub ratio: Fixed,
    pub stockpile: Fixed,
    pub units: usize,
}

/// 最上位陣営 (`RealmId` 昇順) の現況。`land` の多い順に並べる (同数は `RealmId` の小さい方が先)。
pub fn standings(world: &World) -> Vec<Standing> {
    let counts = world.side_land_counts();
    let mut out: Vec<Standing> = world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0 && r.parent.is_none())
        .map(|r| Standing {
            realm: r.id,
            name: r.name.clone(),
            color: realm_color(world, r.id),
            land: counts.get(usize::from(r.id.0)).copied().unwrap_or(0),
            ratio: world.side_land_ratio(r.id),
            stockpile: world.stockpile(r.id),
            units: world.units().iter().filter(|u| world.top_realm(u.owner) == r.id).count(),
        })
        .collect();
    out.sort_by(|a, b| b.land.cmp(&a.land).then(a.realm.cmp(&b.realm)));
    out
}

/// 表の列の右端 (パネルの右端からの距離)。
const COL_UNITS_W: f32 = 16.0 * theme::U;
/// 「支配県」列の幅 (`44 (93.6%)` が入る)。
const COL_LAND_W: f32 = 32.0 * theme::U;
/// 資源列の幅。
const COL_RES_W: f32 = 20.0 * theme::U;

/// 順位表の見出し行と各行を描く。`selected` の行は濃色反転。行がクリックされたら、その陣営を返す。
fn standings_table(ui: &mut egui::Ui, world: &World, rows: &[Standing], selected: Option<RealmId>, clickable: bool) -> Option<RealmId> {
    let labels = &world.scenario().labels;
    let show_resource = world.resources_enabled();
    let head = widgets::full_width_rect(ui, theme::STRIP_H);
    let p = ui.painter();
    let mut right = head.right() - theme::SPACE_MD;
    // 右の列から順に見出しを置く: 資源 / 支配 / ユニット。
    let resource_label = labels.resource.clone();
    let land_label = format!("支配{}", labels.province);
    let heads: Vec<(&str, bool, f32)> = vec![("ユニット", true, COL_UNITS_W), (land_label.as_str(), true, COL_LAND_W), (resource_label.as_str(), show_resource, COL_RES_W)];
    for (text, on, width) in heads {
        if on {
            widgets::paint_text_right(p, head, right, text, &theme::small(), theme::TEXT_SECONDARY);
            right -= width;
        }
    }
    widgets::paint_text_left(p, head, head.left() + theme::SPACE_MD, &labels.realm, &theme::small(), theme::TEXT_SECONDARY);
    let line = head.bottom() - 0.5;
    p.line_segment([Pos2::new(head.left(), line), Pos2::new(head.right(), line)], theme::BORDER_STROKE);

    let mut clicked = None;
    for (i, s) in rows.iter().enumerate() {
        let rect = widgets::full_width_rect(ui, theme::BAR_H);
        let is_sel = selected == Some(s.realm);
        let (fill, fg) = if is_sel { (theme::HEADER_BG, theme::HEADER_FG) } else { (theme::SURFACE_BG, theme::TEXT_PRIMARY) };
        let hovered = clickable && ui.rect_contains_pointer(rect);
        let fill = if hovered && !is_sel { theme::SUBTLE_BG } else { fill };
        let p = ui.painter();
        p.rect_filled(rect, theme::CORNER_RADIUS, fill);
        if i + 1 < rows.len() {
            let y = rect.bottom() - 0.5;
            p.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], theme::DIVIDER_STROKE);
        }
        let mut x = rect.left() + theme::SPACE_MD;
        let outline = if is_sel { theme::HEADER_FG } else { theme::BORDER };
        widgets::paint_swatch(p, widgets::swatch_rect(rect, x), s.color, outline);
        x += theme::SWATCH + theme::SPACE_SM;
        widgets::paint_text_left(p, rect, x, &s.name, &theme::body(), fg);
        let mut right = rect.right() - theme::SPACE_MD;
        widgets::paint_text_right(p, rect, right, &s.units.to_string(), &theme::mono(), fg);
        right -= COL_UNITS_W;
        let land = format!("{} ({})", s.land, format_percent1(s.ratio));
        widgets::paint_text_right(p, rect, right, &land, &theme::mono(), fg);
        right -= COL_LAND_W;
        if show_resource {
            widgets::paint_text_right(p, rect, right, &format_fixed1(s.stockpile), &theme::mono(), fg);
        }
        if clickable {
            let resp = ui.interact(rect, ui.scope_id().with(("standing", s.realm.0)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &s.name));
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked = Some(s.realm);
            }
        }
    }
    clicked
}

// ---------------------------------------------------------------------------
// 国選択
// ---------------------------------------------------------------------------

/// 国選択画面から要求された操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NationAction {
    Choose(RealmId),
    /// 選んだ陣営で開始する。
    Start(RealmId),
    /// 開発者モードのみ: 全陣営を AI にして観戦する。
    Spectate,
}

/// 対局開始前の国選択。`choice` の陣営を濃色反転で示し、「開始」で確定する。
pub fn nation_select(ctx: &egui::Context, world: &World, choice: Option<RealmId>, mode: UiMode) -> Vec<NationAction> {
    let mut actions = Vec::new();
    let rows = standings(world);
    panel(
        ctx,
        "gsg_nation_select",
        egui::Order::Foreground,
        egui::Align2::CENTER_CENTER,
        egui::Vec2::ZERO,
        56.0 * theme::U * 2.0,
        |ui| {
            header(ui, theme::HEADER_BG, theme::HEADER_FG, "陣営を選択", false);
            let note = widgets::full_width_rect(ui, theme::BAR_H);
            ui.painter().rect_filled(note, theme::CORNER_RADIUS, theme::BAR_BG);
            widgets::paint_text_left(ui.painter(), note, note.left() + theme::SPACE_MD, "操作する陣営を選んでください。それ以外の陣営は AI が担当します。", &theme::small(), theme::TEXT_SECONDARY);
            if rows.is_empty() {
                let r = widgets::full_width_rect(ui, theme::BAR_H);
                widgets::paint_text_left(ui.painter(), r, r.left() + theme::SPACE_MD, "選べる陣営がありません", &theme::body(), theme::TEXT_SECONDARY);
            }
            if let Some(r) = standings_table(ui, world, &rows, choice, true) {
                actions.push(NationAction::Choose(r));
            }
            let foot = widgets::full_width_rect(ui, theme::BAR_H + theme::SPACE_MD);
            ui.painter().rect_filled(foot, theme::CORNER_RADIUS, theme::BAR_BG);
            widgets::paint_edges(ui.painter(), foot, [true, false, false, false], theme::BORDER);
            let inner = foot.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_SM));
            let start_w = 32.0 * theme::U;
            let label = match choice.and_then(|c| world.realm(c)) {
                Some(r) => format!("{}で開始", r.name),
                None => "開始".to_string(),
            };
            let style = if choice.is_some() { ButtonStyle::PRIMARY } else { ButtonStyle::SUBTLE };
            let start = Rect::from_min_size(Pos2::new(inner.right() - start_w, inner.top()), egui::vec2(start_w, inner.height()));
            let resp = widgets::button(ui, start, "nation_start", &label, style);
            if resp.clicked() {
                if let Some(c) = choice {
                    actions.push(NationAction::Start(c));
                }
            }
            if mode.is_developer() {
                let spec = Rect::from_min_size(inner.min, egui::vec2(28.0 * theme::U, inner.height()));
                if widgets::button(ui, spec, "nation_spectate", "観戦 (全陣営 AI)", ButtonStyle::SUBTLE).clicked() {
                    actions.push(NationAction::Spectate);
                }
            }
        },
    );
    actions
}

// ---------------------------------------------------------------------------
// 終局画面
// ---------------------------------------------------------------------------

/// 終局画面から要求された操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndAction {
    /// 最初からやり直す (国選択へ戻る)。
    Restart,
    /// 観戦を続ける (画面を閉じて、一時停止のまま地図に戻る)。
    Continue,
}

/// 決着の理由の文言。
pub fn reason_text(reason: MatchEndReason) -> &'static str {
    match reason {
        MatchEndReason::LandControl => "支配率が勝利条件に達しました",
        MatchEndReason::Elimination => "他の陣営がすべての領土を失いました",
        MatchEndReason::TimeLimit => "期限に達しました",
    }
}

/// 終局の見出し: `(文言, 塗りの色)`。操作した陣営が勝てば「勝利」、負ければ「敗北」、観戦なら「決着」。
pub fn end_headline(world: &World, outcome: &MatchOutcome, player: Option<RealmId>) -> (&'static str, Color32, Color32) {
    match (outcome.winner, player) {
        (None, _) => ("勝者なし", theme::HEADER_BG, theme::HEADER_FG),
        (Some(w), Some(p)) if world.same_top_realm(w, p) => ("勝利", theme::POSITIVE, theme::HEADER_FG),
        (Some(_), Some(_)) => ("敗北", theme::DANGER_BG, theme::DANGER_FG),
        (Some(_), None) => ("決着", theme::HEADER_BG, theme::HEADER_FG),
    }
}

/// 決着までの経過日数。
pub fn elapsed_days(world: &World, outcome: &MatchOutcome) -> u64 {
    let mut clock = *world.clock();
    clock.tick = outcome.tick;
    clock.total_days()
}

/// 終局画面: 勝敗・経過日数・各陣営の最終状態。
pub fn end_screen(ctx: &egui::Context, world: &World, outcome: &MatchOutcome, player: Option<RealmId>) -> Vec<EndAction> {
    let mut actions = Vec::new();
    let (headline, fill, fg) = end_headline(world, outcome, player);
    let rows = standings(world);
    panel(
        ctx,
        "gsg_end_screen",
        egui::Order::Foreground,
        egui::Align2::CENTER_CENTER,
        egui::Vec2::ZERO,
        56.0 * theme::U * 2.0,
        |ui| {
            let rect = widgets::full_width_rect(ui, 2.0 * theme::BAR_H);
            ui.painter().rect_filled(rect, theme::CORNER_RADIUS, fill);
            widgets::paint_text_left(ui.painter(), rect, rect.left() + theme::SPACE_MD, headline, &egui::FontId::new(2.0 * theme::TEXT_HEADING, egui::FontFamily::Proportional), fg);
            let winner = outcome.winner.and_then(|w| world.realm(w)).map(|r| r.name.as_str());
            let sub = match winner {
                Some(name) => format!("{}の勝利 — {}", name, reason_text(outcome.reason)),
                None => reason_text(outcome.reason).to_string(),
            };
            widgets::paint_text_right(ui.painter(), rect, rect.right() - theme::SPACE_MD, &sub, &theme::small(), fg);
            let info = widgets::full_width_rect(ui, theme::BAR_H);
            ui.painter().rect_filled(info, theme::CORNER_RADIUS, theme::BAR_BG);
            widgets::paint_edges(ui.painter(), info, [false, false, true, false], theme::BORDER);
            widgets::paint_text_left(ui.painter(), info, info.left() + theme::SPACE_MD, "経過日数", &theme::small(), theme::TEXT_SECONDARY);
            widgets::paint_text_right(ui.painter(), info, info.right() - theme::SPACE_MD, &format!("{} 日", elapsed_days(world, outcome)), &theme::mono(), theme::TEXT_PRIMARY);
            standings_table(ui, world, &rows, None, false);
            let foot = widgets::full_width_rect(ui, theme::BAR_H + theme::SPACE_MD);
            ui.painter().rect_filled(foot, theme::CORNER_RADIUS, theme::BAR_BG);
            widgets::paint_edges(ui.painter(), foot, [true, false, false, false], theme::BORDER);
            let inner = foot.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_SM));
            let (restart_w, cont_w) = (40.0 * theme::U, 32.0 * theme::U);
            let restart = Rect::from_min_size(Pos2::new(inner.right() - restart_w, inner.top()), egui::vec2(restart_w, inner.height()));
            let cont = Rect::from_min_size(Pos2::new(restart.left() - theme::SPACE_SM - cont_w, inner.top()), egui::vec2(cont_w, inner.height()));
            if widgets::button(ui, restart, "end_restart", "最初からやり直す", ButtonStyle::PRIMARY).clicked() {
                actions.push(EndAction::Restart);
            }
            if widgets::button(ui, cont, "end_continue", "観戦を続ける", ButtonStyle::NORMAL).clicked() {
                actions.push(EndAction::Continue);
            }
        },
    );
    actions
}

// ---------------------------------------------------------------------------
// メニュー
// ---------------------------------------------------------------------------

/// メニューから要求された操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    QuickSave,
    QuickLoad,
    /// 新しいファイルへセーブする。
    SaveNew,
    LoadFile(PathBuf),
    Restart,
    ToggleDevMode,
    Close,
    /// 開発者モードのみ: 全陣営を AI にして観戦する。
    Spectate,
    /// 開発者モードのみ: 操作する陣営を切り替える。
    PlayAs(RealmId),
}

/// メニューの描画に必要な状態。
pub struct MenuCtx<'a> {
    pub world: &'a World,
    pub mode: UiMode,
    pub player: Option<RealmId>,
    pub saves: &'a [SaveEntry],
    /// クイックセーブのファイルがあるか。
    pub has_quicksave: bool,
    /// 上部バー (と開発者 2 段目) の高さ。メニューはその直下の右端に出す。
    pub top_offset: f32,
}

/// メニュー 1 行 (高さ 32 px)。押せない行は文字を薄くしてクリックを受けない。右端に近道キーなどの補足を出す。
fn menu_row(ui: &mut egui::Ui, key: &str, label: &str, hint: &str, enabled: bool, selected: bool) -> bool {
    let rect = widgets::full_width_rect(ui, theme::BAR_H);
    let resp = ui.interact(rect, ui.scope_id().with(key), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let (fill, fg, sub) = if selected {
        (theme::HEADER_BG, theme::HEADER_FG, theme::HEADER_FG)
    } else if enabled && resp.hovered() {
        (theme::SUBTLE_BG, theme::TEXT_PRIMARY, theme::TEXT_SECONDARY)
    } else {
        (theme::SURFACE_BG, if enabled { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY }, theme::TEXT_SECONDARY)
    };
    let p = ui.painter();
    p.rect_filled(rect, theme::CORNER_RADIUS, fill);
    let y = rect.bottom() - 0.5;
    p.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], theme::DIVIDER_STROKE);
    widgets::paint_text_left(p, rect, rect.left() + theme::SPACE_MD, label, &theme::body(), fg);
    if !hint.is_empty() {
        widgets::paint_text_right(p, rect, rect.right() - theme::SPACE_MD, hint, &theme::small(), sub);
    }
    enabled && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// 小見出し (高さ 24 px)。
fn menu_section(ui: &mut egui::Ui, title: &str) {
    let rect = widgets::full_width_rect(ui, theme::STRIP_H);
    ui.painter().rect_filled(rect, theme::CORNER_RADIUS, theme::BAR_BG);
    widgets::paint_edges(ui.painter(), rect, [false, false, true, false], theme::BORDER);
    widgets::paint_text_left(ui.painter(), rect, rect.left() + theme::SPACE_MD, title, &theme::small(), theme::TEXT_SECONDARY);
}

/// 一度に出すセーブファイルの数。
pub const MENU_SAVE_ROWS: usize = 5;

/// 右上のメニュー: セーブ・ロード・やり直し・表示モード (`F5` / `F9` / `F12` と同じことが画面上のボタンでできる)。
pub fn menu(ctx: &egui::Context, c: &MenuCtx<'_>) -> Vec<MenuAction> {
    let mut actions = Vec::new();
    panel(
        ctx,
        "gsg_menu",
        egui::Order::Foreground,
        egui::Align2::RIGHT_TOP,
        egui::vec2(0.0, c.top_offset),
        theme::INSPECTOR_W,
        |ui| {
            if header(ui, theme::HEADER_BG, theme::HEADER_FG, "メニュー", true) {
                actions.push(MenuAction::Close);
            }
            if menu_row(ui, "quick_save", "クイックセーブ", "F5", true, false) {
                actions.push(MenuAction::QuickSave);
            }
            let load_hint = if c.has_quicksave { "F9" } else { "セーブなし" };
            if menu_row(ui, "quick_load", "クイックロード", load_hint, c.has_quicksave, false) {
                actions.push(MenuAction::QuickLoad);
            }
            if menu_row(ui, "save_new", "新しいセーブを作る", "", true, false) {
                actions.push(MenuAction::SaveNew);
            }
            menu_section(ui, "セーブ一覧");
            if c.saves.is_empty() {
                let r = widgets::full_width_rect(ui, theme::BAR_H);
                widgets::paint_text_left(ui.painter(), r, r.left() + theme::SPACE_MD, "セーブはまだありません", &theme::small(), theme::TEXT_SECONDARY);
            }
            for (i, s) in c.saves.iter().take(MENU_SAVE_ROWS).enumerate() {
                if menu_row(ui, &format!("save_{i}"), &s.name, "ロード", true, false) {
                    actions.push(MenuAction::LoadFile(s.path.clone()));
                }
            }
            menu_section(ui, "対局");
            if menu_row(ui, "restart", "最初からやり直す", "", true, false) {
                actions.push(MenuAction::Restart);
            }
            let dev_label = if c.mode.is_developer() { "開発者モード: オン" } else { "開発者モード: オフ" };
            if menu_row(ui, "dev_toggle", dev_label, "F12", true, c.mode.is_developer()) {
                actions.push(MenuAction::ToggleDevMode);
            }
            if c.mode.is_developer() {
                menu_section(ui, "操作する陣営 (開発者モード)");
                if menu_row(ui, "spectate", "観戦 (全陣営 AI)", "", true, c.player.is_none()) {
                    actions.push(MenuAction::Spectate);
                }
                for s in standings(c.world) {
                    if menu_row(ui, &format!("play_as_{}", s.realm.0), &s.name, "", true, c.player == Some(s.realm)) {
                        actions.push(MenuAction::PlayAs(s.realm));
                    }
                }
            }
        },
    );
    actions
}

// ---------------------------------------------------------------------------
// 確認ダイアログ
// ---------------------------------------------------------------------------

/// 確認ダイアログの結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmResult {
    Yes,
    No,
}

/// 確認ダイアログ (中央)。`danger` なら見出しと実行ボタンを危険色にする。
pub fn confirm_dialog(ctx: &egui::Context, title: &str, message: &str, yes_label: &str, danger: bool) -> Option<ConfirmResult> {
    let mut result = None;
    panel(ctx, "gsg_confirm", egui::Order::Foreground, egui::Align2::CENTER_CENTER, egui::Vec2::ZERO, 40.0 * theme::U, |ui| {
        let (fill, fg) = if danger { (theme::DANGER_BG, theme::DANGER_FG) } else { (theme::HEADER_BG, theme::HEADER_FG) };
        if header(ui, fill, fg, title, true) {
            result = Some(ConfirmResult::No);
        }
        let body = widgets::full_width_rect(ui, 3.0 * theme::BAR_H);
        let galley = ui.painter().layout(message.to_owned(), theme::body(), theme::TEXT_PRIMARY, body.width() - 2.0 * theme::SPACE_MD);
        ui.painter().galley(widgets::snap_pos(body.min + egui::vec2(theme::SPACE_MD, theme::SPACE_MD)), galley, theme::TEXT_PRIMARY);
        let foot = widgets::full_width_rect(ui, theme::BAR_H + theme::SPACE_MD);
        ui.painter().rect_filled(foot, theme::CORNER_RADIUS, theme::BAR_BG);
        widgets::paint_edges(ui.painter(), foot, [true, false, false, false], theme::BORDER);
        let inner = foot.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_SM));
        let bw = 16.0 * theme::U;
        let yes = Rect::from_min_size(Pos2::new(inner.right() - bw, inner.top()), egui::vec2(bw, inner.height()));
        let no = Rect::from_min_size(Pos2::new(inner.right() - 2.0 * bw - theme::SPACE_SM, inner.top()), egui::vec2(bw, inner.height()));
        let style = if danger { ButtonStyle::DANGER } else { ButtonStyle::PRIMARY };
        if widgets::button(ui, yes, "confirm_yes", yes_label, style).clicked() {
            result = Some(ConfirmResult::Yes);
        }
        if widgets::button(ui, no, "confirm_no", "やめる", ButtonStyle::NORMAL).clicked() {
            result = Some(ConfirmResult::No);
        }
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_headline_depends_on_who_won() {
        let mut world = World::empty([1, 2, 3]);
        world.realms.push(gsg_core::Realm { id: RealmId(1), tag: "AAA".into(), name: "甲".into(), color: [1, 2, 3], parent: None });
        world.realms.push(gsg_core::Realm { id: RealmId(2), tag: "BBB".into(), name: "乙".into(), color: [4, 5, 6], parent: None });
        let out = |winner| MatchOutcome { winner, reason: MatchEndReason::TimeLimit, tick: 0 };
        assert_eq!(end_headline(&world, &out(Some(RealmId(1))), Some(RealmId(1))).0, "勝利");
        assert_eq!(end_headline(&world, &out(Some(RealmId(2))), Some(RealmId(1))).0, "敗北");
        assert_eq!(end_headline(&world, &out(Some(RealmId(2))), None).0, "決着");
        assert_eq!(end_headline(&world, &out(None), Some(RealmId(1))).0, "勝者なし");
    }
}
