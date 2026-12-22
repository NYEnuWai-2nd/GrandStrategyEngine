//! M5c Step 2: 初回操作ガイド (3 枚のカード)。
//!
//! 陣営を選んでプレイ画面に入った直後に 1 度だけ、右上に小さなカードで「進軍・編成・講和」を見せる。
//! 操作はロックしない (モーダルではない)。`[スキップ]`・`[×]`・最後の `[始める]`・`Esc` で閉じ、
//! 閉じたことを GUI 設定 (`crate::prefs`) に残す。メニューの「操作ガイド」からいつでも 1 枚目を開き直せる。
//!
//! カードを出している間は、説明している HUD セル・地図マーカーの外周に `3 px` の `ACCENT` 枠
//! (外側に `2 px` の白縁) を重ねる。矢印は描かない。

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use super::{loc, theme, widgets};

/// カードの枚数。
pub const PAGES: usize = 3;

/// 操作の説明を PC とタッチのどちらの言い方で出すか。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputKind {
    #[default]
    Pointer,
    Touch,
}

/// 1 枚のカードの文言。`rule` と操作枠は `\n` で改行する。
#[derive(Clone, Debug)]
pub struct GuideCard {
    pub title: String,
    pub rule: String,
    pub op_pointer: String,
    pub op_touch: String,
    pub note: String,
}

impl GuideCard {
    pub fn operation(&self, input: InputKind) -> &str {
        match input {
            InputKind::Pointer => &self.op_pointer,
            InputKind::Touch => &self.op_touch,
        }
    }
}

/// `page` (`0..PAGES`) のカードの文言 (表示言語に従う)。
pub fn card_text(page: usize) -> GuideCard {
    let (title, rule, op_pointer, op_touch, note) = match page.min(PAGES - 1) {
        0 => (
            loc::t("guide.1.title", "部隊を動かす"),
            loc::t("guide.1.rule", "自軍の部隊を選び、隣の県へ進軍します。"),
            loc::t("guide.1.op_pointer", "左クリックで選択 → 右クリックで移動\nShift+ドラッグで範囲選択"),
            loc::t("guide.1.op_touch", "タップで選択 →「移動先を選ぶ」で進軍\n長押しドラッグで範囲選択"),
            loc::t("guide.1.note", "右上の ▶ で時間を進めます。"),
        ),
        1 => (
            loc::t("guide.2.title", "首都・大都市と編成"),
            loc::t("guide.2.rule", "★首都・大都市は収入増。\n首都を奪われると全軍が弱体化します。"),
            loc::t("guide.2.op_pointer", "自国の県をクリック →「部隊編成」\n（物資を消費して新部隊を配置）"),
            loc::t("guide.2.op_touch", "自国の県をタップ →「部隊編成」\n（物資を消費して新部隊を配置）"),
            loc::t("guide.2.note", "物資・要所の内訳はクリック/タップで確認可。"),
        ),
        _ => (
            loc::t("guide.3.title", "講和と領土の確定"),
            loc::t("guide.3.rule", "占領地で講和すると、占領中の県が自国領になります（首都は割譲不可）。"),
            loc::t("guide.3.op_pointer", "左上の「外交」→ 相手の国をクリック → 講和を提案"),
            loc::t("guide.3.op_touch", "左上の「外交」→ 相手の国をタップ → 講和を提案"),
            loc::t("guide.3.note", "受諾見込み〇/×を事前確認可。講和後は停戦。"),
        ),
    };
    GuideCard { title, rule, op_pointer, op_touch, note }
}

/// ガイドの表示状態 (GUI だけの状態。セーブには入れない)。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuideState {
    /// 一度閉じたことがある (`crate::prefs` に残した値)。
    pub seen: bool,
    /// 開いているカード (`0..PAGES`)。閉じているなら `None`。
    pub page: Option<usize>,
    /// 操作の言い方。
    pub input: InputKind,
    /// 直近にタッチ入力を受けた時刻 (`InputState::time`)。タッチ由来のポインタ移動で PC 表記へ戻さないために使う。
    pub last_touch: Option<f64>,
    /// 主な入力がタッチの端末 (web の `pointer: coarse`)。この端末ではマウスらしいポインタ移動が混ざっても PC 表記へ戻さない
    /// (ブラウザがタッチからポインタ移動を合成するので、最初のカードが PC 表記になってしまうのを防ぐ)。
    pub coarse: bool,
}

impl GuideState {
    /// 受け取った入力イベントから言い方を切り替える。タッチを受けたらタッチ表記、
    /// タッチの無いマウス操作が 1 秒以上続いたら PC 表記。
    pub fn observe_input(&mut self, ctx: &egui::Context) {
        let (touched, pointer, now) = ctx.input(|i| {
            let touched = i.events.iter().any(|e| matches!(e, egui::Event::Touch { .. }));
            let pointer = i
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. }));
            (touched, pointer, i.time)
        });
        if touched {
            self.input = InputKind::Touch;
            self.last_touch = Some(now);
        } else if pointer && !self.coarse && self.last_touch.is_none_or(|t| now - t > 1.0) {
            self.input = InputKind::Pointer;
        }
    }
}

/// カードの操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideAction {
    Next,
    Back,
    /// `[スキップ]`・`[×]`・`[始める]` (どれも閉じて既読にする)。
    Close,
}

/// フッターの高さ (ボタン `36 px` + 上下 `6 px`)。
pub const FOOTER_H: f32 = 12.0 * theme::U;
/// 進行バーの高さ。
pub const PROGRESS_H: f32 = theme::U;
/// `[スキップ]` の幅。
const SKIP_W: f32 = 21.0 * theme::U;
/// `[次へ]`・`[始める]` の幅。
const NEXT_W: f32 = 23.0 * theme::U;
/// `[戻る]` の幅。
const BACK_W: f32 = 16.0 * theme::U;

/// カードの幅 (外寸)。
pub fn card_width(compact: bool) -> f32 {
    if compact {
        76.0 * theme::U
    } else {
        90.0 * theme::U
    }
}

/// 画面右上からのずらし量。
pub fn card_offset(compact: bool) -> Vec2 {
    if compact {
        egui::vec2(-theme::SPACE_MD, 20.0 * theme::U)
    } else {
        egui::vec2(-theme::SPACE_MD, 22.0 * theme::U)
    }
}

pub fn area_id() -> egui::Id {
    egui::Id::unique("gsg_first_run_guide")
}

/// 前フレームに描いたカードの外枠 (テストと重なりの確認用)。
#[cfg(test)]
pub fn last_card_rect(ctx: &egui::Context) -> Option<Rect> {
    ctx.memory(|m| m.area_rect(area_id()))
}

/// カードを 1 枚描く。押されたボタンを返す。
pub fn card(ctx: &egui::Context, page: usize, input: InputKind) -> Option<GuideAction> {
    let page = page.min(PAGES - 1);
    let c = card_text(page);
    let compact = theme::is_compact(ctx.content_rect().size());
    let width = card_width(compact);
    let mut action = None;
    egui::Area::new(area_id())
        .fade_in(false)
        .movable(false)
        .order(egui::Order::Foreground)
        .anchor(Align2::RIGHT_TOP, card_offset(compact) + theme::safe_insets(ctx).offset_for(Align2::RIGHT_TOP))
        .show(ctx, |ui| {
            widgets::bw_panel_frame().show(ui, |ui| {
                let inner_w = width - 2.0 * theme::PANEL_BORDER_WIDTH;
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                // 見出し帯: タイトル + 「1/3」 + 閉じる。
                let head = widgets::snap_rect(widgets::full_width_rect(ui, theme::WIN_HEAD_H));
                let p = ui.painter();
                p.rect_filled(head, CornerRadius::ZERO, theme::HEADER_BG);
                widgets::paint_text_left(p, head, head.left() + theme::SPACE_MD, &c.title, &theme::large(), theme::HEADER_FG);
                let close = Rect::from_min_size(
                    Pos2::new(head.right() - theme::CLOSE_BTN, head.top()),
                    Vec2::splat(theme::CLOSE_BTN),
                );
                widgets::paint_text_right(
                    p,
                    head,
                    close.left() - theme::SPACE_SM,
                    &format!("{}/{PAGES}", page + 1),
                    &theme::small(),
                    theme::HEADER_MUTED,
                );
                let resp = ui.interact(close, ui.scope_id().with("guide_close"), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, loc::t("common.close", "閉じる")));
                let (bg, fg) = if resp.hovered() { (theme::SURFACE_BG, theme::TEXT_PRIMARY) } else { (theme::HEADER_BG, theme::HEADER_FG) };
                ui.painter().rect_filled(close, CornerRadius::ZERO, bg);
                ui.painter().rect_stroke(close, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
                theme::paint_icon(ui.painter(), close, theme::Icon::Close, fg);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    action = Some(GuideAction::Close);
                }

                // 進行バー: 済み・現在は ACCENT、未達は凹んだ紙色。
                let bar = widgets::full_width_rect(ui, PROGRESS_H);
                let seg_w = bar.width() / PAGES as f32;
                for i in 0..PAGES {
                    let r = Rect::from_min_max(
                        Pos2::new(widgets::snap(bar.left() + i as f32 * seg_w), bar.top()),
                        Pos2::new(widgets::snap(bar.left() + (i + 1) as f32 * seg_w), bar.bottom()),
                    );
                    if i <= page {
                        ui.painter().rect_filled(r, CornerRadius::ZERO, theme::ACCENT);
                    } else {
                        ui.painter().rect_filled(r, CornerRadius::ZERO, theme::SURFACE_SUNK);
                    }
                }

                // 本文: ルール → 操作枠 → 補足。
                let text_w = inner_w - 2.0 * theme::SPACE_MD;
                let op_w = text_w - 2.0 * theme::SPACE_SM;
                let rule = ui.painter().layout(c.rule.to_owned(), theme::body(), theme::TEXT_PRIMARY, text_w);
                let op = ui.painter().layout(c.operation(input).to_owned(), theme::small(), theme::TEXT_PRIMARY, op_w);
                let note = ui.painter().layout(c.note.to_owned(), theme::small(), theme::TEXT_SECONDARY, text_w);
                let op_h = widgets::ceil4(op.size().y + 2.0 * theme::SPACE_SM);
                let body_h = widgets::ceil4(
                    theme::SPACE_SM + theme::U + rule.size().y + theme::SPACE_SM + op_h + theme::SPACE_SM + note.size().y + theme::SPACE_SM,
                );
                let body = widgets::full_width_rect(ui, body_h);
                let x = body.left() + theme::SPACE_MD;
                let mut y = body.top() + theme::SPACE_SM + theme::U;
                ui.painter().galley(widgets::snap_pos(Pos2::new(x, y)), rule.clone(), theme::TEXT_PRIMARY);
                y += rule.size().y + theme::SPACE_SM;
                let op_rect = widgets::snap_rect(Rect::from_min_size(Pos2::new(x, y), egui::vec2(text_w, op_h)));
                // 操作説明枠: 左端の色付き縦装飾バーは使わず (UI ブラックリスト)、無彩色グレー面 + 極薄線のみ。
                ui.painter().rect_filled(op_rect, CornerRadius::ZERO, theme::SURFACE_SUNK);
                ui.painter().rect_stroke(op_rect, CornerRadius::ZERO, theme::HAIRLINE_STROKE, StrokeKind::Inside);
                ui.painter().galley(
                    widgets::snap_pos(Pos2::new(op_rect.left() + theme::SPACE_SM, op_rect.top() + (op_h - op.size().y) * 0.5)),
                    op,
                    theme::TEXT_PRIMARY,
                );
                y += op_h + theme::SPACE_SM;
                ui.painter().galley(widgets::snap_pos(Pos2::new(x, y)), note, theme::TEXT_SECONDARY);

                // フッター: 左 [スキップ]、右 [次へ]/[始める]、2 枚目以降は中右に [戻る]。
                let foot = widgets::full_width_rect(ui, FOOTER_H);
                widgets::paint_row_top_line(ui.painter(), foot);
                let btn_h = theme::MODAL_BTN_H;
                let top = foot.top() + (FOOTER_H - btn_h) * 0.5;
                let skip = Rect::from_min_size(Pos2::new(foot.left() + theme::SPACE_SM, top), egui::vec2(SKIP_W, btn_h));
                let next = Rect::from_min_size(Pos2::new(foot.right() - theme::SPACE_SM - NEXT_W, top), egui::vec2(NEXT_W, btn_h));
                let back = Rect::from_min_size(Pos2::new(next.left() - theme::SPACE_SM - BACK_W, top), egui::vec2(BACK_W, btn_h));
                if widgets::button(ui, skip, "guide_skip", &loc::t("guide.skip", "スキップ"), widgets::ButtonStyle::NORMAL).clicked() {
                    action = Some(GuideAction::Close);
                }
                if page > 0 && widgets::button(ui, back, "guide_back", &loc::t("guide.back", "戻る"), widgets::ButtonStyle::NORMAL).clicked() {
                    action = Some(GuideAction::Back);
                }
                let last = page + 1 == PAGES;
                let label = if last { loc::t("guide.start", "始める") } else { loc::t("guide.next", "次へ") };
                if widgets::button(ui, next, "guide_next", &label, widgets::ButtonStyle::PRIMARY).clicked() {
                    action = Some(if last { GuideAction::Close } else { GuideAction::Next });
                }
            });
        });
    action
}

/// 説明している対象の外周に重ねる枠 (`3 px` の `ACCENT` + 外側 `2 px` の白縁。角は四角)。
pub fn paint_focus_frame(painter: &egui::Painter, target: Rect) {
    let r = widgets::snap_rect(target);
    painter.rect_stroke(r.expand(3.0), CornerRadius::ZERO, Stroke::new(2.0, Color32::WHITE), StrokeKind::Outside);
    painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(3.0, theme::ACCENT), StrokeKind::Outside);
}

/// HUD のセルに重ねる枠 (HUD より手前の層に描く)。
pub fn paint_hud_focus(ctx: &egui::Context, targets: &[Rect]) {
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("gsg_guide_focus")));
    for &t in targets {
        paint_focus_frame(&painter, t);
    }
}
