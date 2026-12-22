//! UI Rev4 基本ウィジェット部品 (3 段階の紙面トーン + 鋭い黒枠 `#111111` + 極薄ヘアライン + ピクトグラム / 幾何アイコン)。
//!
//! 4 種のシグニファイアを色に頼らず形で分ける:
//! ① 実行ボタン = `SURFACE_BG` (白) + 1.5 px 黒枠、または黒地反転 (`#111111`)。
//! ② タップ / ホバーで内訳や選択が動く行 = 枠なし + 極薄区切り線 + 右端のシェブロン `›` (ホバーで白地)。
//! ③ 押せない状態タグ = 枠なしの小型タグ (`SURFACE_SUNK` 塗り、または文字だけ)。
//! ④ 条件未達の非活性表示 = `SURFACE_SUNK` + `TEXT_SECONDARY` の静かな 1 行 (理由は主語つき)。

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontId, Galley, Pos2, Rect, Response, RichText, Sense, Shape, Stroke,
    StrokeKind, Vec2,
};

use super::gfx;
use super::icons::{self, PictogramAtlas};
use super::theme::{self, Icon};

/// 画素の格子に丸める。
pub fn snap(v: f32) -> f32 {
    v.round()
}

/// `4 px` (`U`) の倍数へ切り上げる。
pub fn ceil4(v: f32) -> f32 {
    (v / theme::U).ceil() * theme::U
}

pub fn snap_pos(p: Pos2) -> Pos2 {
    Pos2::new(snap(p.x), snap(p.y))
}

pub fn snap_rect(r: Rect) -> Rect {
    Rect::from_min_max(snap_pos(r.min), snap_pos(r.max))
}

/// UI Rev4 共通パネル枠 (基底面 `SURFACE_BASE` + 2 px `#111111` 外枠 + 3×3 シャドウ)。
/// `egui` の `Frame` は外枠幅 `stroke.width` (2 px) 自体を `total_margin` に加算するため、既定 `inner_margin` は 0 とする。
pub fn bw_panel_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(theme::SURFACE_BASE)
        .stroke(theme::PANEL_STROKE)
        .shadow(theme::PANEL_SHADOW)
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(egui::Margin::ZERO)
}

/// ツールチップの詳細説明を展開するまでの遅延時間 (秒)。名前は即時、解説はワンテンポ遅れて表示する。
pub const TOOLTIP_DETAIL_DELAY_SECS: f64 = 0.45;

/// HoI 風の構造化ホバーツールチップ内容 (アイコン・見出し・数値要約・解説行・操作ヒント)。
#[derive(Clone, Debug)]
pub struct HoiTooltip {
    pub title: String,
    pub icon: Option<(icons::Icon, Color32)>,
    pub summary: Option<(String, Color32)>,
    pub lines: Vec<(String, Color32)>,
    pub hint: Option<String>,
}

impl HoiTooltip {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            icon: None,
            summary: None,
            lines: Vec::new(),
            hint: None,
        }
    }

    pub fn icon(mut self, icon: icons::Icon, color: Color32) -> Self {
        self.icon = Some((icon, color));
        self
    }

    pub fn summary(mut self, text: impl Into<String>, color: Color32) -> Self {
        self.summary = Some((text.into(), color));
        self
    }

    pub fn line(mut self, text: impl Into<String>) -> Self {
        self.lines.push((text.into(), theme::TEXT_PRIMARY));
        self
    }

    pub fn note(mut self, text: impl Into<String>) -> Self {
        self.lines.push((text.into(), theme::TEXT_SECONDARY));
        self
    }

    pub fn colored(mut self, text: impl Into<String>, color: Color32) -> Self {
        self.lines.push((text.into(), color));
        self
    }

    pub fn hint(mut self, text: impl Into<String>) -> Self {
        self.hint = Some(text.into());
        self
    }

    pub fn has_details(&self) -> bool {
        self.summary.is_some() || !self.lines.is_empty() || self.hint.is_some()
    }
}

#[derive(Clone, Copy, Debug)]
struct HoverRevealState {
    key: egui::Id,
    since: f64,
    last_frame: u64,
}

/// 同一対象 (`key`) への連続ホバー開始から `TOOLTIP_DETAIL_DELAY_SECS` 経過したかを返す。
/// 経過前は残時間で再描画を予約し `false` (名前のみ表示)、別の要素へ移るか一度外れるとリセットする。
pub fn tooltip_details_ready(ctx: &egui::Context, key: egui::Id, has_details: bool) -> bool {
    if !has_details {
        return false;
    }
    let state_id = egui::Id::unique("gsg_tooltip_reveal_state");
    let now = ctx.input(|i| i.time);
    let frame = ctx.cumulative_frame_nr();
    let since = ctx.data_mut(|d| {
        let next = match d.get_temp::<HoverRevealState>(state_id) {
            Some(prev) if prev.key == key && frame <= prev.last_frame.saturating_add(1) => HoverRevealState {
                key,
                since: prev.since,
                last_frame: frame,
            },
            _ => HoverRevealState {
                key,
                since: now,
                last_frame: frame,
            },
        };
        let since = next.since;
        d.insert_temp(state_id, next);
        since
    });
    let elapsed = (now - since).max(0.0);
    if elapsed >= TOOLTIP_DETAIL_DELAY_SECS {
        true
    } else {
        ctx.request_repaint_after_secs((TOOLTIP_DETAIL_DELAY_SECS - elapsed).max(0.01) as f32);
        false
    }
}

/// HoI 風の構造化ツールチップを現在の `Ui` に描く (`show_details == false` の間は名前行のみ)。
pub fn paint_hoi_tooltip_ui(
    ui: &mut egui::Ui,
    atlas: Option<&PictogramAtlas>,
    tip: &HoiTooltip,
    show_details: bool,
) {
    let expanded = show_details && tip.has_details();
    if expanded {
        ui.set_min_width(168.0);
    }
    ui.set_max_width(272.0);
    ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(5.0, 0.0);
        if let (Some((ic, tint)), Some(atlas)) = (tip.icon, atlas) {
            let (ic_r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            icons::paint_icon(ui.painter(), atlas, ic, ic_r, tint);
        }
        ui.label(
            RichText::new(&tip.title)
                .font(theme::body())
                .strong()
                .color(theme::TEXT_PRIMARY),
        );
    });
    if expanded {
        if let Some((val, col)) = &tip.summary {
            ui.label(RichText::new(val).font(theme::mono_small()).color(*col));
        }
        if !tip.lines.is_empty() || tip.hint.is_some() {
            let sep = full_width_rect(ui, 1.0);
            ui.painter()
                .line_segment([sep.left_center(), sep.right_center()], theme::DIVIDER_STROKE);
            for (text, col) in &tip.lines {
                ui.label(RichText::new(text).font(theme::small()).color(*col));
            }
            if let Some(h) = &tip.hint {
                ui.label(RichText::new(h).font(theme::small()).color(theme::TEXT_SECONDARY));
            }
        }
    }
}

/// `Response` に HoI 風の 2 段階ホバーツールチップ (名前即時 + 詳細ワンテンポ遅延) を付与する。
pub fn attach_hoi_tooltip(resp: Response, tip: HoiTooltip) -> Response {
    let widget_id = resp.id;
    resp.on_hover_ui(move |ui| {
        let show_details = tooltip_details_ready(ui.ctx(), widget_id, tip.has_details());
        let atlas = tip.icon.map(|_| icons::atlas(ui.ctx()));
        paint_hoi_tooltip_ui(ui, atlas.as_ref(), &tip, show_details);
    })
}

/// 白地 + 指定色の内側枠線セルを描く。
pub fn paint_bw_cell(painter: &egui::Painter, rect: Rect, border_color: Color32, stroke_w: f32) {
    let r = snap_rect(rect);
    painter.rect_filled(r, CornerRadius::ZERO, theme::SURFACE_BG);
    painter.rect_stroke(r, CornerRadius::ZERO, Stroke::new(stroke_w, border_color), StrokeKind::Inside);
}

/// 区切りの極薄水平線 (`HAIRLINE_STROKE`)。`rect` の下端の画素に引く。
pub fn paint_row_divider(painter: &egui::Painter, rect: Rect) {
    let y = rect.bottom() - 0.5;
    painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], theme::HAIRLINE_STROKE);
}

/// 行の上端にも極薄水平線を引く (選択中の行を上下から挟む)。
pub fn paint_row_top_line(painter: &egui::Painter, rect: Rect) {
    let y = rect.top() + 0.5;
    painter.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], theme::HAIRLINE_STROKE);
}

/// 押せる行にホバーしたときの白地ハイライト (`SURFACE_BG`)。
pub fn paint_row_hover(painter: &egui::Painter, rect: Rect) {
    painter.rect_filled(snap_rect(rect), CornerRadius::ZERO, theme::SURFACE_BG);
}

/// 右向きの幾何シェブロン `›` (幅 `CHEVRON_W`・高さ `CHEVRON_H`)。`rect` の縦中央・右端 (`right`) に寄せて描く。
/// 押せる行 (タップで内訳や選択が動く行) の右端に添える。色は通常 `TEXT_SECONDARY`、ホバー時 `TEXT_PRIMARY`。
pub fn paint_chevron_right(painter: &egui::Painter, rect: Rect, right: f32, color: Color32) {
    let cy = snap(rect.center().y);
    let x1 = snap(right);
    let x0 = x1 - theme::CHEVRON_W;
    let half = theme::CHEVRON_H * 0.5;
    let stroke = Stroke::new(1.5, color);
    painter.line_segment([Pos2::new(x0, cy - half), Pos2::new(x1, cy)], stroke);
    painter.line_segment([Pos2::new(x1, cy), Pos2::new(x0, cy + half)], stroke);
}

/// シェブロンとその左の余白ぶん (`CHEVRON_W + SPACE_SM`)。値の右端をずらすのに使う。
pub const CHEVRON_SLOT: f32 = theme::CHEVRON_W + theme::SPACE_SM;

/// 選択中の行: `SURFACE_BG` 塗り + 左端 `SELECT_BAR_W` の黒バー + 上下の極薄線。
pub fn paint_selected_row_frame(painter: &egui::Painter, rect: Rect) {
    let r = snap_rect(rect);
    painter.rect_filled(r, CornerRadius::ZERO, theme::SURFACE_BG);
    paint_row_top_line(painter, r);
    paint_row_divider(painter, r);
    let bar = Rect::from_min_size(r.min, Vec2::new(theme::SELECT_BAR_W, r.height()));
    painter.rect_filled(bar, CornerRadius::ZERO, theme::HEADER_BG);
}

/// 押せない状態を示す小型タグ (③): 枠なし。`fill` が `Some` なら `SURFACE_SUNK` などの塗りだけ敷く。
pub fn paint_status_tag(painter: &egui::Painter, rect: Rect, label: &str, color: Color32, fill: Option<Color32>) {
    let r = snap_rect(rect);
    if let Some(f) = fill {
        painter.rect_filled(r, CornerRadius::ZERO, f);
    }
    paint_text_center(painter, r, label, &theme::small(), color);
}

/// 先頭に小さな丸ドットを添えた状態タグ (`交戦中` など)。枠も塗りも無く、ドットと文字だけ。
pub fn paint_status_dot_tag(painter: &egui::Painter, rect: Rect, label: &str, color: Color32) {
    let r = snap_rect(rect);
    let font = theme::small();
    let w = text_width(painter, label, &font);
    let dot_d = theme::SPACE_SM;
    let total = dot_d + theme::SPACE_XS + w;
    let x0 = r.center().x - total * 0.5;
    painter.circle_filled(Pos2::new(snap(x0 + dot_d * 0.5), snap(r.center().y)), dot_d * 0.5, color);
    paint_text_left(painter, r, x0 + dot_d + theme::SPACE_XS, label, &font, color);
}

/// 先頭に 16 px のピクトグラムを添えた状態タグ (`交戦中` など)。
pub fn paint_status_icon_tag(painter: &egui::Painter, atlas: &PictogramAtlas, rect: Rect, icon: icons::Icon, label: &str, color: Color32) {
    paint_glyph_label(painter, atlas, snap_rect(rect), Some((Glyph::Picto(icon), color)), label, &theme::small(), color);
}

/// 行の左端に 16 px のピクトグラムを縦の中央で描き、続く文字の左端の x を返す。
pub fn paint_row_icon(painter: &egui::Painter, atlas: &PictogramAtlas, row: Rect, icon: icons::Icon, tint: Color32) -> f32 {
    let center = Pos2::new(row.left() + theme::SPACE_SM + GLYPH_PX * 0.5, row.center().y);
    let r = snap_rect(Rect::from_center_size(center, Vec2::splat(GLYPH_PX)));
    icons::paint_icon(painter, atlas, icon, r, tint);
    r.right() + theme::SPACE_SM
}

/// 条件未達・無効の非活性セル (④): `SURFACE_SUNK` + `HAIRLINE_STROKE` + `TEXT_SECONDARY`。
pub fn paint_disabled_cell(painter: &egui::Painter, rect: Rect, label: &str, font: &FontId) {
    let r = snap_rect(rect);
    painter.rect_filled(r, CornerRadius::ZERO, theme::SURFACE_SUNK);
    painter.rect_stroke(r, CornerRadius::ZERO, theme::HAIRLINE_STROKE, StrokeKind::Inside);
    paint_text_center(painter, r, label, font, theme::TEXT_SECONDARY);
}

/// 薄い枠の白いカード (`SURFACE_BG` + `HAIRLINE_STROKE`): 一覧の 1 項目 (ボタンではない) に使う。
pub fn paint_hair_cell(painter: &egui::Painter, rect: Rect) {
    let r = snap_rect(rect);
    painter.rect_filled(r, CornerRadius::ZERO, theme::SURFACE_BG);
    painter.rect_stroke(r, CornerRadius::ZERO, theme::HAIRLINE_STROKE, StrokeKind::Inside);
}

/// 陣営色の長方形国旗 + 幾何紋章、または読み込んだ旗 PNG を描く。
pub fn paint_realm_flag_tex(
    painter: &egui::Painter,
    rect: Rect,
    color: Color32,
    realm_id: u16,
    flag: Option<&egui::TextureHandle>,
) {
    if let Some(tex) = flag {
        gfx::paint_flag_in_box(painter, tex, rect);
    } else {
        paint_realm_flag(painter, rect, color, realm_id);
    }
}

/// 陣営色の長方形国旗 + 幾何紋章 (`realm_id` ごとに区別可能)。
pub fn paint_realm_flag(painter: &egui::Painter, rect: Rect, color: Color32, realm_id: u16) {
    let r = snap_rect(rect);
    painter.rect_filled(r, CornerRadius::ZERO, color);
    painter.rect_stroke(r, CornerRadius::ZERO, theme::BTN_STROKE, StrokeKind::Inside);
    let c = r.center();
    let emblem_r = (r.width().min(r.height()) * 0.28).max(3.5);
    match realm_id % 4 {
        1 => {
            // 5 芒星: 中心の五角形 + 外側 5 つの三角形 (すべて凸多角形で安全に描く)。
            let outer_r = emblem_r;
            let inner_r = emblem_r * 0.42;
            let mut inner_pts = Vec::with_capacity(5);
            for i in 0..5 {
                let ang = -std::f32::consts::FRAC_PI_2
                    + (i as f32 + 0.5) * (2.0 * std::f32::consts::PI / 5.0);
                inner_pts.push(c + Vec2::new(ang.cos(), ang.sin()) * inner_r);
            }
            painter.add(Shape::convex_polygon(inner_pts.clone(), theme::HEADER_FG, Stroke::NONE));
            for i in 0..5 {
                let ang = -std::f32::consts::FRAC_PI_2
                    + (i as f32) * (2.0 * std::f32::consts::PI / 5.0);
                let tip = c + Vec2::new(ang.cos(), ang.sin()) * outer_r;
                let a = inner_pts[(i + 4) % 5];
                let b = inner_pts[i];
                painter.add(Shape::convex_polygon(vec![tip, b, a], theme::HEADER_FG, Stroke::NONE));
            }
        }
        2 => {
            painter.circle_stroke(c, emblem_r * 0.85, Stroke::new((emblem_r * 0.34).max(1.4), theme::HEADER_FG));
        }
        3 => {
            let d = emblem_r * 0.95;
            let pts = vec![
                c + Vec2::new(0.0, -d),
                c + Vec2::new(d, 0.0),
                c + Vec2::new(0.0, d),
                c + Vec2::new(-d, 0.0),
            ];
            painter.add(Shape::convex_polygon(pts, theme::HEADER_FG, Stroke::NONE));
        }
        _ => {
            let band = Rect::from_center_size(c, Vec2::new(r.width() * 0.55, (r.height() * 0.22).max(2.0)));
            painter.rect_filled(band, CornerRadius::ZERO, theme::HEADER_FG);
        }
    }
}

/// 実測の兵力を表す縦バー 1 本 (`rect` は幅 `4 px` 程度。下から `ratio` だけ `GAUGE_*` 色で塗る)。
pub fn paint_strength_bar(painter: &egui::Painter, rect: Rect, ratio: f32, fill: Color32) {
    let r = snap_rect(rect);
    painter.rect_filled(r, CornerRadius::ZERO, theme::SURFACE_BG);
    painter.rect_stroke(r, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
    let inner = r.shrink(1.0);
    if inner.width() < 1.0 || inner.height() < 1.0 {
        return;
    }
    let h = (inner.height() * ratio.clamp(0.0, 1.0)).max(1.0);
    let bar = Rect::from_min_max(Pos2::new(inner.left(), inner.bottom() - h), inner.max);
    painter.rect_filled(bar, CornerRadius::ZERO, fill);
}

/// 右向き矢印 `[→]` (移動先選択ボタン用)。
pub fn paint_arrow_right_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = snap_pos(rect.center());
    let s = (rect.width().min(rect.height()) * 0.36).max(4.0);
    let shaft = Rect::from_min_max(
        Pos2::new(c.x - s, c.y - s * 0.28),
        Pos2::new(c.x + s * 0.15, c.y + s * 0.28),
    );
    painter.rect_filled(shaft, CornerRadius::ZERO, color);
    let head = vec![
        Pos2::new(c.x + s, c.y),
        Pos2::new(c.x + s * 0.05, c.y - s * 0.72),
        Pos2::new(c.x + s * 0.05, c.y + s * 0.72),
    ];
    painter.add(Shape::convex_polygon(head, color, Stroke::NONE));
}

/// 停止正方形 `[■]` (移動中止ボタン用)。
pub fn paint_stop_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let side = (rect.width().min(rect.height()) * 0.56).clamp(6.0, 10.0);
    let sq = Rect::from_center_size(snap_pos(rect.center()), Vec2::splat(side));
    painter.rect_filled(sq, CornerRadius::ZERO, color);
}

/// 小さなアナログ時計 (戦闘経過時間用)。
pub fn paint_clock_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = snap_pos(rect.center());
    let r = (rect.width().min(rect.height()) * 0.42).max(4.0);
    painter.circle_stroke(c, r, Stroke::new(1.5, color));
    let hand = Stroke::new(1.5, color);
    painter.line_segment([c, Pos2::new(c.x, c.y - r * 0.6)], hand);
    painter.line_segment([c, Pos2::new(c.x + r * 0.5, c.y + r * 0.25)], hand);
}

/// 3 本線のメニューアイコン `[☰]`。
pub fn paint_menu_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = snap_pos(rect.center());
    let w = (rect.width() * 0.58).clamp(8.0, 12.0);
    let h = 1.8;
    for dy in [-3.8, 0.0, 3.8] {
        let bar = Rect::from_center_size(Pos2::new(c.x, c.y + dy), Vec2::new(w, h));
        painter.rect_filled(bar, CornerRadius::ZERO, color);
    }
}

// ---------------------------------------------------------------------------
// 統一タッチ規則 (タップ / 長押し / ホバー)
// ---------------------------------------------------------------------------

/// 長押し判定 (箱選択と共用: `0.4 s` / 動き `< 8 px`)。
pub use super::selection::{LONG_PRESS_SECS, LONG_PRESS_SLOP};

/// HUD 部品の種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchKind {
    /// 行動ボタン・トグル・一覧行: タップで主操作、長押しで詳細ポップオーバー (主操作は発火しない)。
    Action,
    /// 参照専用セル (物資・勝利進捗・戦闘数値): タップ / 長押しで詳細ポップオーバーを固定表示。
    Reference,
    /// UI Rev4 Step 2: 統一インスペクトカードの入口 (収入・要所・見通し・講和の見込み)。PC ではホバーでカードを
    /// 即プレビューし (この部品は名前のツールチップを出さない)、クリック / 1 タップで固定する (`fired`)。
    /// 長押しの詳細ポップオーバーは使わない (タップで同じ内容のカードが開く)。
    Inspect,
}

/// 固定表示中の詳細ポップオーバー。
#[derive(Clone, Debug)]
pub struct PinnedTip {
    pub id: egui::Id,
    pub tip: HoiTooltip,
    pub anchor: Rect,
}

fn pinned_key() -> egui::Id {
    egui::Id::unique("gsg_pinned_tip")
}

fn long_fired_key() -> egui::Id {
    egui::Id::unique("gsg_long_press_fired")
}

/// 固定表示中の詳細 (なければ `None`)。
pub fn pinned_tip(ctx: &egui::Context) -> Option<PinnedTip> {
    ctx.data(|d| d.get_temp::<Option<PinnedTip>>(pinned_key())).flatten()
}

fn set_pinned(ctx: &egui::Context, p: Option<PinnedTip>) {
    ctx.data_mut(|d| d.insert_temp(pinned_key(), p));
}

/// 固定表示の詳細を閉じる (`Esc`)。開いていたら `true`。
pub fn close_pinned(ctx: &egui::Context) -> bool {
    let was = pinned_tip(ctx).is_some();
    if was {
        set_pinned(ctx, None);
    }
    was
}

/// `touch` の結果。
pub struct Touch {
    /// 主操作を発火してよいか (`Action` のタップのみ。長押し・参照セルでは `false`)。
    pub fired: bool,
    pub hovered: bool,
    pub pressed: bool,
}

/// `rect` にタップ / 長押し / ホバーの統一規則を適用する。描画は呼び出し側が `hovered` / `pressed` を見て行う。
pub fn touch(ui: &mut egui::Ui, rect: Rect, salt: impl std::hash::Hash + std::fmt::Debug, tip: HoiTooltip, kind: TouchKind) -> Touch {
    let id = ui.scope_id().with(salt);
    let resp = ui.interact(rect, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tip.title));
    let ctx = ui.ctx().clone();
    let down = resp.is_pointer_button_down_on();
    let mut fired = false;

    if down && kind != TouchKind::Inspect {
        let (now, start, origin, latest) =
            ctx.input(|i| (i.time, i.pointer.press_start_time(), i.pointer.press_origin(), i.pointer.latest_pos()));
        if let (Some(start), Some(origin), Some(latest)) = (start, origin, latest) {
            if origin.distance(latest) < LONG_PRESS_SLOP {
                let elapsed = now - start;
                if elapsed >= LONG_PRESS_SECS {
                    ctx.data_mut(|d| d.insert_temp(long_fired_key(), id));
                    if pinned_tip(&ctx).is_none_or(|p| p.id != id) {
                        set_pinned(&ctx, Some(PinnedTip { id, tip: tip.clone(), anchor: rect }));
                    }
                } else {
                    ctx.request_repaint_after_secs((LONG_PRESS_SECS - elapsed + 0.02) as f32);
                }
            }
        }
    } else {
        let was_long = ctx.data(|d| d.get_temp::<egui::Id>(long_fired_key())) == Some(id);
        if was_long {
            ctx.data_mut(|d| d.remove::<egui::Id>(long_fired_key()));
        } else if resp.clicked() {
            match kind {
                TouchKind::Action | TouchKind::Inspect => fired = true,
                TouchKind::Reference => {
                    if pinned_tip(&ctx).is_some_and(|p| p.id == id) {
                        set_pinned(&ctx, None);
                    } else {
                        set_pinned(&ctx, Some(PinnedTip { id, tip: tip.clone(), anchor: rect }));
                    }
                }
            }
        }
    }
    let hovered = resp.hovered();
    let pressed = down;
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    // `Inspect` はカードのプレビューが名前と内訳を見せるので、重ねて小さなツールチップは出さない。
    if kind != TouchKind::Inspect {
        attach_hoi_tooltip(resp, tip);
    }
    Touch { fired, hovered, pressed }
}

// ---------------------------------------------------------------------------
// UI Rev4 Step 2: モーダル背面のスクリム (暗幕)
// ---------------------------------------------------------------------------

pub fn scrim_id() -> egui::Id {
    egui::Id::unique("gsg_modal_scrim")
}

/// ブロッキングなモーダル (出来事・終局・結果共有・確認) の背面に敷く半透明の暗幕 (`theme::SCRIM`)。
/// 画面全体を覆ってクリック・ドラッグを受けるので、背後の HUD や地図への誤タップが届かない。
/// モーダルより先に描く (新しく現れた層は最前面へ上がるので、後から描くモーダルがこの上に載る)。
pub fn show_scrim(ctx: &egui::Context) {
    let screen = ctx.content_rect();
    egui::Area::new(scrim_id())
        .fade_in(false)
        .movable(false)
        .interactable(true)
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, _resp) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            ui.painter().rect_filled(rect, CornerRadius::ZERO, theme::SCRIM);
        });
}

/// 暗幕を `Foreground` 層の最前面へ上げ、最上位モーダル `modal_id` を暗幕の直上 (サブレイヤ) に固定する。
///
/// `egui::Context::move_to_top` は同一フレームの複数層間の相対順を変えない (真偽値の安定ソート) ため、
/// 過去に閉じたモーダルを再表示すると暗幕の裏へ取り残される。`set_sublayer` は親 (`scrim`) の直後へ
/// 無条件に差し込むため、再表示・重ね表示・暗幕クリックのいずれでもモーダルが必ず前面に出る。
///
/// `set_sublayer` はフレーム末 (`end_pass`) に適用されるため、ここの `settled` 判定は前フレーム末の
/// 順序を参照し、即時反映ではなく次フレームで確定させるための再描画を要求する。
/// 万一将来 `raise_scrim_with_modal` の後に別の `Foreground` 層が増えても恒常リペイントに陥らないよう、
/// 同一 `modal_id` での未収束リトライは最大 2 回に制限する。
pub fn raise_scrim_with_modal(ctx: &egui::Context, modal_id: egui::Id) {
    let scrim = egui::LayerId::new(egui::Order::Foreground, scrim_id());
    let modal = egui::LayerId::new(egui::Order::Foreground, modal_id);
    ctx.move_to_top(scrim);
    ctx.set_sublayer(scrim, modal);
    let settled = ctx.memory(|m| {
        let fg: Vec<_> = m
            .layer_ids()
            .filter(|l| l.order == egui::Order::Foreground && m.areas().is_visible(l))
            .collect();
        fg.len() >= 2 && fg[fg.len() - 2] == scrim && fg[fg.len() - 1] == modal
    });
    let key = egui::Id::unique("gsg_scrim_settle_retries");
    let (prev_modal, retries) = ctx
        .data(|d| d.get_temp::<(Option<egui::Id>, u8)>(key))
        .unwrap_or((None, 0));
    if settled {
        if prev_modal.is_some() || retries != 0 {
            ctx.data_mut(|d| d.remove_temp::<(Option<egui::Id>, u8)>(key));
        }
    } else {
        let next = if prev_modal == Some(modal_id) { retries.saturating_add(1) } else { 1 };
        ctx.data_mut(|d| d.insert_temp(key, (Some(modal_id), next)));
        if next <= 2 {
            ctx.request_repaint();
        }
    }
}

/// 直近のフレームで表示していた `order` 層の領域 `id` の矩形 (出ていなければ `None`)。
/// 他の部品を避けて置くとき (トースト・カード・提案カード) に使う。
pub fn visible_rect(ctx: &egui::Context, order: egui::Order, id: egui::Id) -> Option<Rect> {
    let visible = ctx.memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(order, id)));
    visible.then(|| ctx.memory(|m| m.area_rect(id))).flatten()
}

/// 左向き矢印 `[←]` (カードの「戻る」)。
pub fn paint_arrow_left_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = snap_pos(rect.center());
    let s = (rect.width().min(rect.height()) * 0.36).max(4.0);
    let shaft = Rect::from_min_max(
        Pos2::new(c.x - s * 0.15, c.y - s * 0.28),
        Pos2::new(c.x + s, c.y + s * 0.28),
    );
    painter.rect_filled(shaft, CornerRadius::ZERO, color);
    let head = vec![
        Pos2::new(c.x - s, c.y),
        Pos2::new(c.x - s * 0.05, c.y - s * 0.72),
        Pos2::new(c.x - s * 0.05, c.y + s * 0.72),
    ];
    painter.add(Shape::convex_polygon(head, color, Stroke::NONE));
}

/// 固定表示の詳細ポップオーバーを描く (HUD の最後に 1 回呼ぶ)。枠外タップで閉じる。
pub fn show_pinned_tip(ctx: &egui::Context) {
    let Some(pin) = pinned_tip(ctx) else {
        return;
    };
    let atlas = pin.tip.icon.map(|_| icons::atlas(ctx));
    let screen = ctx.content_rect();
    let pop_id = egui::Id::unique("gsg_pinned_tip_area");
    // 画面の下半分にあるアンカーの詳細は上へ、上半分なら下へ出す。
    let above = pin.anchor.center().y > screen.center().y;
    let (pivot, pos_y) = if above {
        (egui::Align2::LEFT_BOTTOM, pin.anchor.top() - theme::SPACE_XS)
    } else {
        (egui::Align2::LEFT_TOP, pin.anchor.bottom() + theme::SPACE_XS)
    };
    let area = egui::Area::new(pop_id)
        .fade_in(false)
        .order(egui::Order::Tooltip)
        .interactable(true)
        .constrain_to(screen)
        .pivot(pivot)
        .fixed_pos(Pos2::new(pin.anchor.left().max(screen.left()), pos_y));
    let shown = area.show(ctx, |ui| {
        bw_panel_frame().inner_margin(egui::Margin::same(theme::SPACE_SM as i8)).show(ui, |ui| {
            ui.set_min_width(theme::SPACE_LG * 5.0);
            paint_hoi_tooltip_ui(ui, atlas.as_ref(), &pin.tip, true);
        });
    });
    let pop_rect = shown.response.rect;
    let press = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.press_origin() } else { None });
    if let Some(p) = press {
        if !pop_rect.contains(p) && !pin.anchor.contains(p) {
            set_pinned(ctx, None);
        }
    }
}

/// 塗り・枠・文字色のセット。
#[derive(Clone, Copy, Debug)]
pub struct CellLook {
    pub fill: Color32,
    pub stroke: Stroke,
    pub fg: Color32,
}

/// ボタン / セルの見た目。`active` は黒地反転、`danger` は赤枠・赤文字。
pub fn cell_look(active: bool, danger: bool, hovered: bool) -> CellLook {
    match (active, danger) {
        (true, true) => CellLook {
            fill: theme::DANGER_BG,
            stroke: theme::DANGER_CELL_STROKE,
            fg: theme::DANGER_FG,
        },
        (true, false) => CellLook {
            fill: theme::HEADER_BG,
            stroke: theme::BTN_STROKE,
            fg: theme::HEADER_FG,
        },
        (false, true) => CellLook {
            fill: theme::SURFACE_BG,
            stroke: if hovered { theme::DANGER_PANEL_STROKE } else { theme::DANGER_CELL_STROKE },
            fg: theme::DANGER_TEXT,
        },
        (false, false) => CellLook {
            fill: theme::SURFACE_BG,
            stroke: if hovered { theme::PANEL_STROKE } else { theme::BTN_STROKE },
            fg: theme::TEXT_PRIMARY,
        },
    }
}

/// 右上クロノメータ (再生ボタン・速度 `1..=5`) の配色。
/// 選択中 (`active`) で再生中は `#111111` 黒反転 + 白文字、一時停止中 (`paused`) は黒く点灯させず
/// `SURFACE_SUNK` + 墨文字にミュートする。選択されていないセルはどちらでも白地 + 墨文字。
pub fn speed_cell_look(active: bool, hovered: bool, paused: bool) -> CellLook {
    if active && paused {
        CellLook {
            fill: theme::SPEED_PAUSED_BG,
            stroke: if hovered { theme::PANEL_STROKE } else { theme::BTN_STROKE },
            fg: theme::SPEED_PAUSED_FG,
        }
    } else if active {
        CellLook {
            fill: theme::SPEED_ACTIVE_BG,
            stroke: if hovered { theme::PANEL_STROKE } else { theme::BTN_STROKE },
            fg: theme::SPEED_ACTIVE_FG,
        }
    } else {
        CellLook {
            fill: theme::SURFACE_BG,
            stroke: if hovered { theme::PANEL_STROKE } else { theme::BTN_STROKE },
            fg: theme::TEXT_PRIMARY,
        }
    }
}

pub fn paint_cell(painter: &egui::Painter, rect: Rect, look: CellLook) {
    painter.rect_filled(rect, CornerRadius::ZERO, look.fill);
    painter.rect_stroke(rect, CornerRadius::ZERO, look.stroke, StrokeKind::Inside);
}

/// アイコンの描画元 (ピクトグラム or 幾何シンボル)。操作 UI のアイコンは単色ピクトグラムのみで、
/// シナリオのカラー画像 (`gfx`) は国旗・イベント・地形などの内容表示にだけ使う。
#[derive(Clone, Copy)]
pub enum Glyph {
    Picto(icons::Icon),
    Geo(fn(&egui::Painter, Rect, Color32)),
}

pub const GLYPH_PX: f32 = 16.0;

pub fn paint_glyph(painter: &egui::Painter, atlas: &PictogramAtlas, glyph: Glyph, rect: Rect, color: Color32) {
    match glyph {
        Glyph::Picto(i) => icons::paint_icon(painter, atlas, i, rect, color),
        Glyph::Geo(f) => f(painter, rect, color),
    }
}

/// `[アイコン ラベル]` を `rect` の中央にまとめて描く。ラベルは幅を超えれば省略する。
pub fn paint_glyph_label(
    painter: &egui::Painter,
    atlas: &PictogramAtlas,
    rect: Rect,
    glyph: Option<(Glyph, Color32)>,
    label: &str,
    font: &FontId,
    color: Color32,
) {
    let gap = theme::SPACE_XS;
    let icon_w = if glyph.is_some() { GLYPH_PX + gap } else { 0.0 };
    let avail = (rect.width() - 2.0 * theme::SPACE_XS - icon_w).max(1.0);
    let g = layout_truncated(painter, label, font, color, avail);
    let total = icon_w + g.size().x;
    let x0 = rect.center().x - total * 0.5;
    if let Some((gl, tint)) = glyph {
        let ic = Rect::from_center_size(Pos2::new(x0 + GLYPH_PX * 0.5, rect.center().y), Vec2::splat(GLYPH_PX));
        paint_glyph(painter, atlas, gl, ic, tint);
    }
    painter.galley(snap_pos(Pos2::new(x0 + icon_w, rect.center().y - g.size().y * 0.5)), g, color);
}

/// ラベル付きの行動ボタン (`[アイコン ラベル]`)。タップされたら `true`。
#[allow(clippy::too_many_arguments)]
pub fn label_button(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    atlas: &PictogramAtlas,
    rect: Rect,
    glyph: Option<Glyph>,
    label: &str,
    active: bool,
    danger: bool,
    tip: HoiTooltip,
) -> bool {
    let r = snap_rect(rect);
    let t = touch(ui, r, salt, tip, TouchKind::Action);
    let look = cell_look(active, danger, t.hovered);
    paint_cell(ui.painter(), r, look);
    let tint = look.fg;
    paint_glyph_label(ui.painter(), atlas, r, glyph.map(|g| (g, tint)), label, &theme::body(), look.fg);
    t.fired
}

/// 幾何シンボルだけの正方ボタン (☰ 等)。
pub fn symbol_button(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    rect: Rect,
    active: bool,
    tip: HoiTooltip,
    paint_fn: impl FnOnce(&egui::Painter, Rect, Color32),
) -> bool {
    let r = snap_rect(rect);
    let t = touch(ui, r, salt, tip, TouchKind::Action);
    let look = cell_look(active, false, t.hovered);
    paint_cell(ui.painter(), r, look);
    paint_fn(ui.painter(), r, look.fg);
    t.fired
}

/// Rev3 ウィンドウ共通の黒地反転見出し帯 (`height = 32 px`、`#111111` 背景 + `#FFFFFF` 文字 + 右端 `32×32` の `×`)。
pub fn window_header(
    ui: &mut egui::Ui,
    atlas: &PictogramAtlas,
    icon: Option<icons::Icon>,
    title: &str,
    subtitle: Option<&str>,
    close_id: &str,
    close_tooltip: &str,
) -> bool {
    let rect = snap_rect(full_width_rect(ui, theme::WIN_HEAD_H));
    let close_r = Rect::from_min_size(
        Pos2::new(rect.right() - theme::CLOSE_BTN, rect.top()),
        Vec2::splat(theme::CLOSE_BTN),
    );
    let resp = ui.interact(close_r, ui.scope_id().with(close_id), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, close_tooltip));
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, theme::HEADER_BG);
    painter.rect_stroke(rect, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);

    let mut x = rect.left() + theme::SPACE_SM;
    if let Some(ic) = icon {
        let ic_r = Rect::from_center_size(Pos2::new(x + 8.0, rect.center().y), Vec2::splat(16.0));
        icons::paint_icon(painter, atlas, ic, ic_r, theme::HEADER_FG);
        x += 16.0 + theme::SPACE_SM;
    }
    let max_text_right = close_r.left() - theme::SPACE_XS;
    let title_font = theme::large();
    let sub_font = theme::small();
    let sub_w = subtitle.map_or(0.0, |s| text_width(painter, s, &sub_font) + theme::SPACE_SM);
    let title_max = (max_text_right - x - sub_w).max(20.0);
    let title_g = layout_truncated(painter, title, &title_font, theme::HEADER_FG, title_max);
    let title_w = title_g.size().x;
    painter.galley(snap_pos(Pos2::new(x, rect.center().y - title_g.size().y * 0.5)), title_g, theme::HEADER_FG);
    x += title_w + theme::SPACE_SM;
    if let Some(sub) = subtitle {
        let rem = (max_text_right - x).max(0.0);
        if rem > 6.0 {
            let sub_g = layout_truncated(painter, sub, &sub_font, theme::HEADER_MUTED, rem);
            painter.galley(snap_pos(Pos2::new(x, rect.center().y - sub_g.size().y * 0.5)), sub_g, theme::HEADER_MUTED);
        }
    }

    let (bg, fg) = if resp.hovered() {
        (theme::SURFACE_BG, theme::TEXT_PRIMARY)
    } else {
        (theme::HEADER_BG, theme::HEADER_FG)
    };
    painter.rect_filled(close_r, CornerRadius::ZERO, bg);
    painter.rect_stroke(close_r, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
    theme::paint_icon(painter, close_r, Icon::Close, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(close_tooltip)
        .clicked()
}

/// 文字列を 1 行で配置したときの `Galley`。
pub fn layout(painter: &egui::Painter, text: &str, font: &FontId, color: Color32) -> Arc<Galley> {
    painter.layout_no_wrap(text.to_owned(), font.clone(), color)
}

/// 文字列の幅 (1 行)。
pub fn text_width(painter: &egui::Painter, text: &str, font: &FontId) -> f32 {
    layout(painter, text, font, Color32::BLACK).size().x
}

/// 幅 `max_w` に収まらなければ末尾を「…」で省く 1 行の `Galley`。
pub fn layout_truncated(painter: &egui::Painter, text: &str, font: &FontId, color: Color32, max_w: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(font.clone(), color),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(1.0));
    painter.layout_job(job)
}

/// `rect` の縦中央・左端 (`x`) に文字列を描き、描いた幅を返す。
pub fn paint_text_left(painter: &egui::Painter, rect: Rect, x: f32, text: &str, font: &FontId, color: Color32) -> f32 {
    let galley = layout(painter, text, font, color);
    let size = galley.size();
    painter.galley(snap_pos(Pos2::new(x, rect.center().y - size.y / 2.0)), galley, color);
    size.x
}

/// `rect` の縦中央・右端 (`right`) に文字列を描く。
pub fn paint_text_right(painter: &egui::Painter, rect: Rect, right: f32, text: &str, font: &FontId, color: Color32) {
    let galley = layout(painter, text, font, color);
    let size = galley.size();
    painter.galley(snap_pos(Pos2::new(right - size.x, rect.center().y - size.y / 2.0)), galley, color);
}

/// `rect` の中央に文字列を描く。
pub fn paint_text_center(painter: &egui::Painter, rect: Rect, text: &str, font: &FontId, color: Color32) {
    let galley = layout(painter, text, font, color);
    let size = galley.size();
    painter.galley(snap_pos(rect.center() - size / 2.0), galley, color);
}

/// 色見本 (直角の四角と 1 px の枠) を `rect` に描く。
pub fn paint_swatch(painter: &egui::Painter, rect: Rect, color: Color32, outline: Color32) {
    painter.rect_filled(rect, CornerRadius::ZERO, color);
    painter.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, outline), StrokeKind::Inside);
}

/// 1 px の外枠を指定した辺にだけ引く (`[上, 右, 下, 左]`)。線は `rect` の内側の画素に引く。
pub fn paint_edges(painter: &egui::Painter, rect: Rect, edges: [bool; 4], color: Color32) {
    let stroke = Stroke::new(1.0, color);
    let (l, r, t, b) = (rect.left() + 0.5, rect.right() - 0.5, rect.top() + 0.5, rect.bottom() - 0.5);
    if edges[0] {
        painter.line_segment([Pos2::new(rect.left(), t), Pos2::new(rect.right(), t)], stroke);
    }
    if edges[1] {
        painter.line_segment([Pos2::new(r, rect.top()), Pos2::new(r, rect.bottom())], stroke);
    }
    if edges[2] {
        painter.line_segment([Pos2::new(rect.left(), b), Pos2::new(rect.right(), b)], stroke);
    }
    if edges[3] {
        painter.line_segment([Pos2::new(l, rect.top()), Pos2::new(l, rect.bottom())], stroke);
    }
}

/// 見た目の指定付きの矩形ボタン。
#[derive(Clone, Copy, Debug)]
pub struct ButtonStyle {
    pub fill: Color32,
    pub fg: Color32,
    pub border: bool,
}

impl ButtonStyle {
    pub const NORMAL: Self = Self { fill: theme::SURFACE_BG, fg: theme::TEXT_PRIMARY, border: true };
    pub const PRIMARY: Self = Self { fill: theme::HEADER_BG, fg: theme::HEADER_FG, border: true };
    pub const DANGER: Self = Self { fill: theme::DANGER_BG, fg: theme::DANGER_FG, border: true };
    pub const SUBTLE: Self = Self { fill: theme::SURFACE_BG, fg: theme::TEXT_SECONDARY, border: true };
}

/// `rect` いっぱいのボタンを描く。
pub fn button(ui: &mut egui::Ui, rect: Rect, id_salt: impl std::hash::Hash + std::fmt::Debug, label: &str, style: ButtonStyle) -> Response {
    let response = button_frame(ui, rect, id_salt, label, style);
    paint_text_center(ui.painter(), rect, label, &theme::body(), style.fg);
    response
}

/// 2 行のボタン (1 行目 `label` は `body`、2 行目 `sub` は `small`)。
pub fn button_two_line(
    ui: &mut egui::Ui,
    rect: Rect,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    label: &str,
    sub: &str,
    style: ButtonStyle,
) -> Response {
    let response = button_frame(ui, rect, id_salt, &format!("{label} {sub}"), style);
    let p = ui.painter();
    let lines = [layout(p, label, &theme::body(), style.fg), layout(p, sub, &theme::small(), style.fg)];
    let mut y = rect.center().y - lines.iter().map(|g| g.size().y).sum::<f32>() / 2.0;
    for galley in lines {
        let size = galley.size();
        p.galley(snap_pos(Pos2::new(rect.center().x - size.x / 2.0, y)), galley, style.fg);
        y += size.y;
    }
    response
}

/// ボタンの当たり判定・塗り・枠 (文字は呼び出し側が描く)。`label` は読み上げ用の名前。
fn button_frame(ui: &mut egui::Ui, rect: Rect, id_salt: impl std::hash::Hash + std::fmt::Debug, label: &str, style: ButtonStyle) -> Response {
    let response = ui.interact(rect, ui.scope_id().with(id_salt), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::ZERO, style.fill);
    if style.border {
        let stroke = if response.hovered() { theme::PANEL_STROKE } else { theme::BTN_STROKE };
        painter.rect_stroke(rect, CornerRadius::ZERO, stroke, StrokeKind::Inside);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 現在の行の幅いっぱい・高さ `h` の矩形を確保する。
pub fn full_width_rect(ui: &mut egui::Ui, h: f32) -> Rect {
    let w = ui.available_width();
    ui.allocate_exact_size(egui::vec2(w, h), Sense::hover()).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_rect_aligns_edges_to_whole_pixels() {
        let r = Rect::from_min_max(Pos2::new(10.3, 20.6), Pos2::new(50.4, 40.7));
        let snapped = snap_rect(r);
        assert_eq!(snapped.min, Pos2::new(10.0, 21.0));
        assert_eq!(snapped.max, Pos2::new(50.0, 41.0));
        assert_eq!(bw_panel_frame().shadow, theme::PANEL_SHADOW);
    }

    #[test]
    fn speed_cell_look_is_black_inverted_while_playing_and_muted_while_paused() {
        let on = speed_cell_look(true, false, false);
        assert_eq!(on.fill, theme::HEADER_BG, "再生中は黒反転 (黄緑ではない)");
        assert_eq!(on.fg, theme::HEADER_FG);
        assert_eq!(on.stroke.color, theme::BORDER);

        // 一時停止中の選択済み速度は黒く点灯せず、凹んだ紙色 + 墨文字にミュートされる。
        let paused = speed_cell_look(true, false, true);
        assert_eq!(paused.fill, theme::SURFACE_SUNK);
        assert_eq!(paused.fg, theme::TEXT_PRIMARY);
        assert_ne!(paused.fill, theme::HEADER_BG);

        // 選択されていないセルは再生・停止にかかわらず白地 + 墨文字。
        for p in [false, true] {
            let off = speed_cell_look(false, false, p);
            assert_eq!(off.fill, theme::SURFACE_BG);
            assert_eq!(off.fg, theme::TEXT_PRIMARY);
            assert_eq!(off.stroke.color, theme::BORDER);
        }

        assert_eq!(speed_cell_look(true, true, false).stroke, theme::PANEL_STROKE);
    }

    #[test]
    fn panel_frame_uses_the_base_paper_tone() {
        assert_eq!(bw_panel_frame().fill, theme::SURFACE_BASE);
    }

    #[test]
    fn chevron_slot_is_on_the_four_pixel_grid() {
        assert_eq!(CHEVRON_SLOT % theme::U, 0.0);
    }
}
