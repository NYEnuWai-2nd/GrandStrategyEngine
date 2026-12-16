//! UI Rev3 デザイントークン (高コントラスト白黒ミニマル + 機能色) と egui `Style` / `Visuals` 適用。
//!
//! - **純白＋鋭い黒枠**: パネル・セル・非選択ボタンはすべて `#FFFFFF`、枠は `#111111` (外枠 2 px / ボタン 1.5 px / セル 1 px)。
//!   グレー・パステル塗り (`BAR_BG` / `SUBTLE_BG` / `PAUSE_BG` / `DANGER_SOFT_BG`) は全廃。
//! - **角は直角**: `CORNER_RADIUS = 0`、ぼかし無し 3×3 オフセット影 (`rgba(17, 17, 17, 0.24)`)。
//! - **黒地反転階層**: ウィンドウ見出し帯・選択中タブ・一時停止ボタン・選択中マップモードは `#111111` 背景に `#FFFFFF` 文字。
//! - **機能色 3 種のみ**: 緑 (`POSITIVE` `#187A3E`)・青 (`ACCENT` `#1C569E`)・赤 (`DANGER` `#C42820`)。

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Shadow, Shape, Stroke, TextStyle,
};

// ---------------------------------------------------------------------------
// 色 (UI Rev2 トークン表)
// ---------------------------------------------------------------------------

/// 外枠・ボタン・セル・区切り線の色 (`#111111`)。
pub const BORDER: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);
/// セル・行区切りの色 (`#111111`)。
pub const DIVIDER: Color32 = BORDER;
/// 行・セル区切り (1 px)。
pub const DIVIDER_STROKE: Stroke = Stroke { width: 1.0, color: DIVIDER };

/// パネル外枠 (2.0 px `#111111`)。
pub const PANEL_BORDER_WIDTH: f32 = 2.0;
/// ボタン枠 (1.5 px `#111111`)。
pub const BTN_BORDER_WIDTH: f32 = 1.5;
/// セル枠 (1.0 px `#111111`)。
pub const CELL_BORDER_WIDTH: f32 = 1.0;

pub const PANEL_STROKE: Stroke = Stroke { width: PANEL_BORDER_WIDTH, color: BORDER };
pub const BTN_STROKE: Stroke = Stroke { width: BTN_BORDER_WIDTH, color: BORDER };
pub const CELL_STROKE: Stroke = Stroke { width: CELL_BORDER_WIDTH, color: BORDER };

/// すべてのパネル・セル・非選択ボタン・時刻枠の背景 (`#FFFFFF`)。
pub const SURFACE_BG: Color32 = Color32::WHITE;
/// 見出し帯・選択中マップモード・選択中ボタンの背景 (`#111111`)。
pub const HEADER_BG: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);
/// 黒地反転時の文字・アイコン色 (`#FFFFFF`)。
pub const HEADER_FG: Color32 = Color32::WHITE;
/// 見出し帯の補助文字色 (`#CCCCCC`)。
pub const HEADER_MUTED: Color32 = Color32::from_rgb(0xCC, 0xCC, 0xCC);

/// 主本文・数値 (`#111111`)。
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);
/// 副ラベル・無効表示 (`#444444`)。
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x44, 0x44, 0x44);

/// 機能色: 日次プラス収入・補給率 (`#187A3E`)。
pub const POSITIVE: Color32 = Color32::from_rgb(0x18, 0x7A, 0x3E);
/// 機能色: 攻撃側・強調 (`#1C569E`)。
pub const ACCENT: Color32 = Color32::from_rgb(0x1C, 0x56, 0x9E);
/// 機能色: 戦闘・宣戦・停止アイコン・エラー (`#C42820`)。
pub const DANGER: Color32 = Color32::from_rgb(0xC4, 0x28, 0x20);

/// 右上クロノメータ (再生中 / 選択済み速度) 専用の濃い黄緑 (`#467818`) と白文字。
/// 白文字コントラスト比 5.30:1 (WCAG AA 準拠)、黒枠 `#111111` との境界も視認可能。
pub const SPEED_ACTIVE_BG: Color32 = Color32::from_rgb(0x46, 0x78, 0x18);
pub const SPEED_ACTIVE_FG: Color32 = HEADER_FG;

pub const DANGER_BG: Color32 = DANGER;
pub const DANGER_FG: Color32 = HEADER_FG;
pub const DANGER_PANEL_STROKE: Stroke = Stroke { width: PANEL_BORDER_WIDTH, color: DANGER };
pub const DANGER_CELL_STROKE: Stroke = Stroke { width: BTN_BORDER_WIDTH, color: DANGER };

/// 白地の上に置く成功・危険・補助のテキスト色。
pub const SUCCESS_TEXT: Color32 = POSITIVE;
pub const DANGER_TEXT: Color32 = DANGER;
pub const WARNING_TEXT: Color32 = ACCENT;

/// マップ上の縦ミニバー (緑 = 兵力 / 橙 = 充足)。
pub const ORG_BAR_COLOR: Color32 = Color32::from_rgb(0x1E, 0x8E, 0x4A);
pub const STR_BAR_COLOR: Color32 = Color32::from_rgb(0xD4, 0x8B, 0x22);

/// ぼかし無しの鋭角パネルシャドウ (`3×3`, `rgba(17, 17, 17, 0.24)`)。
pub const SHADOW_COLOR: Color32 = Color32::from_rgba_unmultiplied_const(0x11, 0x11, 0x11, 0x3D);
/// ユニットカウンター・戦場バッジのシャープ影 (`rgba(17, 17, 17, 0.32)`)。
pub const COUNTER_SHADOW: Color32 = Color32::from_rgba_unmultiplied_const(0x11, 0x11, 0x11, 0x52);

pub const PANEL_SHADOW: Shadow = Shadow {
    offset: [3, 3],
    blur: 0,
    spread: 0,
    color: SHADOW_COLOR,
};

// ---- 地図の層 (陣営色・地図の色・マップ上のオーバーレイ) ----

/// マップ描画前 / 非表示領域の海背景 (`#9AB2C6`、白パネルと高コントラスト)。
pub const MAP_BG: Color32 = Color32::from_rgb(0x9A, 0xB2, 0xC6);
/// 線・経路の暗色ハロー。
pub const HALO: Color32 = Color32::from_rgba_premultiplied(10, 20, 40, 170);
/// マーカー上の白い縁取り・文字。
/// M5c: 地図の国名ラベルの文字 (`TEXT_PRIMARY` を α 82%)。
pub const MAP_LABEL_INK: Color32 = Color32::from_rgba_unmultiplied_const(0x11, 0x11, 0x11, 210);
/// M5c: 地図の国名ラベルのハロー (`SURFACE_BG` を α 68%)。
pub const MAP_LABEL_HALO: Color32 = Color32::from_rgba_unmultiplied_const(0xFF, 0xFF, 0xFF, 174);
/// M5c cp15: 国名の字と白い縁に、その国の地図の色を混ぜる割合 (2 割透けて見える。HoI4 の画面の測定から)。
pub const MAP_LABEL_SHOW_THROUGH: f32 = 0.2;
pub const MARKER_OUTLINE: Color32 = Color32::WHITE;
/// 範囲選択 (箱選択) の矩形の塗りと 1 px の枠線。
pub const BOX_SELECT: Color32 = ACCENT;
pub const BOX_SELECT_FILL: Color32 = Color32::from_rgba_unmultiplied_const(0x1C, 0x56, 0x9E, 40);
pub const BOX_SELECT_STROKE: Stroke = Stroke { width: 1.0, color: BOX_SELECT };
pub const BOX_SELECT_ARMED_SIDE: f32 = 4.0 * U;
/// 戦闘の強調色 (矢印・バッジ)。
pub const BATTLE: Color32 = DANGER;
/// 戦場の枠の塗り・枠線。
pub const BATTLE_FILL: Color32 = Color32::from_rgba_unmultiplied_const(0xC4, 0x28, 0x20, 36);
pub const BATTLE_EDGE: Color32 = DANGER;
/// 兵力ゲージ: 低 / 中 / 高。
pub const GAUGE_LOW: Color32 = DANGER;
pub const GAUGE_MID: Color32 = STR_BAR_COLOR;
pub const GAUGE_HIGH: Color32 = ORG_BAR_COLOR;
/// 隣接線 (開発者モードのみ)。
pub const EDGE_LAND: Color32 = Color32::from_rgb(22, 168, 64);
pub const EDGE_STRAIT: Color32 = Color32::from_rgb(0, 200, 235);
pub const EDGE_CANAL: Color32 = Color32::from_rgb(240, 160, 20);
/// 海峡の接続線 (プレイヤーにも常に出す。陸路で渡れる海を示す)。紺の角ドット + 細い明色の縁で、
/// ユニットの経路 (白黒の破線の二重線)・戦闘の矢印 (赤) と見分ける。赤の破線に切り替えるなら
/// `STRAIT_LINE = DANGER`・`STRAIT_DASH = 3.0 * U` にする (形はすべてこのトークンで決まる)。
pub const STRAIT_LINE: Color32 = Color32::from_rgb(0x14, 0x24, 0x4A);
/// 海峡の点の縁 (1 px)。
pub const STRAIT_LINE_OUTLINE: Color32 = Color32::from_rgb(0xF4, 0xF6, 0xFA);
/// 点 (破線なら 1 本) の線方向の長さ・太さ・間隔。
pub const STRAIT_DASH: f32 = U;
pub const STRAIT_WIDTH: f32 = U;
pub const STRAIT_GAP: f32 = U;
pub const STRAIT_OUTLINE_WIDTH: f32 = 1.0;
/// 経路の折れ線と始点・終点 (コンソールの `path`)。
pub const PATH_LINE: Color32 = Color32::from_rgb(255, 196, 25);
pub const PATH_START: Color32 = Color32::from_rgb(30, 180, 70);
pub const PATH_GOAL: Color32 = DANGER;

// ---------------------------------------------------------------------------
// 寸法 (基本格子 U = 4 px。すべての HUD 寸法は 4 の倍数)
// ---------------------------------------------------------------------------

pub const U: f32 = 4.0;
pub const SPACE_XS: f32 = U;
pub const SPACE_SM: f32 = 2.0 * U;
pub const SPACE_MD: f32 = 4.0 * U;
pub const SPACE_LG: f32 = 8.0 * U;
pub const SCREEN_MARGIN: f32 = SPACE_MD;
pub const CORNER_RADIUS: f32 = 0.0;

pub const BAR_H: f32 = 8.0 * U;
pub const STRIP_H: f32 = 6.0 * U;
pub const SWATCH: f32 = 3.0 * U;
pub const ICON_STROKE: f32 = 2.0;

/// 全クリック / タップ対象の最小辺 (`8U`)。
pub const MIN_TOUCH: f32 = 8.0 * U;
/// ウィンドウ見出し帯の高さ・閉じるボタン (`32×32`)。
pub const WIN_HEAD_H: f32 = 8.0 * U;
pub const CLOSE_BTN: f32 = MIN_TOUCH;

// ---- 左上クラスタ ----
pub const FLAG_BOX: f32 = 18.0 * U;
pub const TL_ROW_LEFT: f32 = FLAG_BOX + U;
pub const ROW_H: f32 = 9.0 * U;
pub const TL_ROW1_TOP: f32 = 0.0;
pub const TL_ROW2_TOP: f32 = ROW_H;
/// 左上クラスタ全体の高さ (旗枠の高さ = 2 段分)。
pub const TOP_BAR_H: f32 = 2.0 * ROW_H;
/// 圧縮レイアウト (`compact`) の左上クラスタ左端 (旗枠を出さない)。
pub const TL_ROW_LEFT_COMPACT: f32 = 0.0;

// ---- 左パネル (軍・県) ----
pub const LEFT_TOP: f32 = TOP_BAR_H + U;
pub const LEFT_PANEL_W: f32 = 70.0 * U;
pub const COMPACT_PANEL_W: f32 = 66.0 * U;
pub const COMPACT_PANEL_MAX_H: f32 = 78.0 * U;
pub const COMPACT_LIST_ROWS: usize = 3;
pub const DIV_ROW_H: f32 = 11.0 * U;
pub const INFO_ROW_H: f32 = 8.0 * U;
pub const ACTION_H: f32 = 9.0 * U;
pub const COMBAT_STRIP_H: f32 = 12.0 * U;
pub const PICK_HINT_H: f32 = 7.0 * U;
pub const BADGE_H: f32 = 6.0 * U;

// ---- 右上クラスタ ----
pub const TR_W: f32 = 54.0 * U;
pub const TR_ROW_H: f32 = ROW_H;
pub const TR_ROW2_TOP: f32 = ROW_H;
pub const SPEED_BTN: f32 = MIN_TOUCH;

// ---- 右下マップモード ----
pub const MM_TILE_W: f32 = 12.0 * U;
pub const MM_TILE_H: f32 = 11.0 * U;
pub const MM_ICON: f32 = 18.0;

// ---- トースト ----
pub const TOAST_W: f32 = 120.0 * U;
pub const TOAST_TOP: f32 = U;
pub const TOAST_W_COMPACT: f32 = 100.0 * U;
pub const TOAST_TOP_COMPACT: f32 = LEFT_TOP;
pub const TOAST_SECS: f64 = 4.0;
pub const TOAST_ERROR_SECS: f64 = 6.0;

// ---- メニュー・モーダル ----
pub const MENU_W: f32 = 70.0 * U;
pub const MENU_ROW_H: f32 = 9.0 * U;
pub const MENU_SECTION_H: f32 = 7.0 * U;
pub const NATION_ROW_H: f32 = 10.0 * U;
pub const NATION_START_H: f32 = 9.0 * U;
pub const MODAL_BTN_H: f32 = 9.0 * U;
pub const MODAL_W: f32 = 112.0 * U;
/// 小さい画面でのモーダルの左右余白 (`幅 = (w - 16).min(基準幅)`)。
pub const MODAL_SCREEN_PAD: f32 = 16.0;

// ---- マップ上のカウンター・戦闘タグ ----
pub const COUNTER_W: f32 = 9.0 * U;
pub const COUNTER_W_MULTI: f32 = 12.0 * U;
pub const COUNTER_H: f32 = 6.0 * U;
pub const COUNTER_SCALE_MIN: f32 = 0.85;
pub const COUNTER_SCALE_MAX: f32 = 1.35;
/// 遠景 (カウンターがこれ以上縮まない段より引いたとき) の小さな記号: 陣営色の兵科記号だけ。複数は右に数字の枠。
pub const CHIP_W: f32 = 5.0 * U;
pub const CHIP_W_MULTI: f32 = 8.0 * U;
pub const CHIP_H: f32 = 3.0 * U;
pub const HIT_MIN: f32 = 9.0 * U;
pub const BATTLE_TAG_W: f32 = 13.0 * U;
pub const BATTLE_TAG_H: f32 = 6.0 * U;
pub const BATTLE_TAG_GAP: f32 = U;

// ---- 圧縮レイアウトの判定 ----

/// 画面 (論理 pt) がこれより狭い / 低いと圧縮レイアウト。
pub const COMPACT_W: f32 = 960.0;
pub const COMPACT_H: f32 = 540.0;

/// 単一ブレークポイント: `w < 960 || h < 540`。
pub fn is_compact(screen: egui::Vec2) -> bool {
    screen.x < COMPACT_W || screen.y < COMPACT_H
}

// ---------------------------------------------------------------------------
// 文字サイズ (4 段階。行高はいずれも U の倍数)
// ---------------------------------------------------------------------------

/// 補助ラベル・バッジ・カウンター数 (行高 `16 = 4U`)。
pub const TEXT_SMALL: f32 = 12.0;
/// 主数値・ボタン・一覧行 (行高 `20 = 5U`)。
pub const TEXT_BODY: f32 = 14.0;
/// ウィンドウ見出し (行高 `24 = 6U`)。
pub const TEXT_LARGE: f32 = 16.0;
/// モーダル見出し。
pub const TEXT_HEADING: f32 = 20.0;
/// 終局画面の大見出し (`8U`)。
pub const TEXT_DISPLAY: f32 = 32.0;

pub fn small() -> FontId {
    FontId::new(TEXT_SMALL, FontFamily::Proportional)
}
pub fn body() -> FontId {
    FontId::new(TEXT_BODY, FontFamily::Proportional)
}
pub fn large() -> FontId {
    FontId::new(TEXT_LARGE, FontFamily::Proportional)
}
pub fn display() -> FontId {
    FontId::new(TEXT_DISPLAY, FontFamily::Proportional)
}
/// M5c: 地図の国名ラベルの可変サイズのフォント (このファイルだけが `FontId` を作る)。
pub fn map_label_font(px: f32) -> FontId {
    FontId::new(px, FontFamily::Proportional)
}
pub fn mono() -> FontId {
    FontId::new(TEXT_BODY, FontFamily::Monospace)
}
pub fn mono_small() -> FontId {
    FontId::new(TEXT_SMALL, FontFamily::Monospace)
}

// ---------------------------------------------------------------------------
// 適用
// ---------------------------------------------------------------------------

/// UI Rev2 トークンを反映した `Visuals` (純白地 + 鋭い黒枠 + ぼかし無しシャドウ)。
pub fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::light();
    let square = CornerRadius::ZERO;
    v.panel_fill = SURFACE_BG;
    v.window_fill = SURFACE_BG;
    v.faint_bg_color = SURFACE_BG;
    v.extreme_bg_color = SURFACE_BG;
    v.window_stroke = PANEL_STROKE;
    v.window_corner_radius = square;
    v.menu_corner_radius = square;
    v.window_shadow = PANEL_SHADOW;
    v.popup_shadow = PANEL_SHADOW;
    v.resize_corner_size = U;
    v.override_text_color = None;

    v.widgets.noninteractive.bg_fill = SURFACE_BG;
    v.widgets.noninteractive.weak_bg_fill = SURFACE_BG;
    v.widgets.noninteractive.bg_stroke = CELL_STROKE;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);

    v.widgets.inactive.bg_fill = SURFACE_BG;
    v.widgets.inactive.weak_bg_fill = SURFACE_BG;
    v.widgets.inactive.bg_stroke = BTN_STROKE;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);

    v.widgets.hovered.bg_fill = SURFACE_BG;
    v.widgets.hovered.weak_bg_fill = SURFACE_BG;
    v.widgets.hovered.bg_stroke = PANEL_STROKE;
    v.widgets.hovered.fg_stroke = Stroke::new(1.5, TEXT_PRIMARY);

    v.widgets.active.bg_fill = HEADER_BG;
    v.widgets.active.weak_bg_fill = HEADER_BG;
    v.widgets.active.bg_stroke = BTN_STROKE;
    v.widgets.active.fg_stroke = Stroke::new(1.0, HEADER_FG);

    v.widgets.open.bg_fill = HEADER_BG;
    v.widgets.open.weak_bg_fill = HEADER_BG;
    v.widgets.open.bg_stroke = BTN_STROKE;
    v.widgets.open.fg_stroke = Stroke::new(1.0, HEADER_FG);

    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = square;
        w.expansion = 0.0;
    }
    v.selection.bg_fill = HEADER_BG;
    v.selection.stroke = Stroke::new(1.0, HEADER_FG);
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = WARNING_TEXT;
    v.error_fg_color = DANGER_TEXT;
    v
}

/// 起動時に 1 度呼ぶ: 純白・高コントラストライトテーマと文字サイズ・余白を適用する。
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    ctx.set_visuals_of(egui::Theme::Light, visuals());
    ctx.style_mut_of(egui::Theme::Light, |style| {
        style.text_styles.insert(TextStyle::Small, small());
        style.text_styles.insert(TextStyle::Body, body());
        style.text_styles.insert(TextStyle::Button, body());
        style.text_styles.insert(TextStyle::Heading, large());
        style.text_styles.insert(TextStyle::Monospace, mono());
        style.spacing.item_spacing = egui::vec2(SPACE_SM, SPACE_XS);
        style.spacing.button_padding = egui::vec2(SPACE_SM, SPACE_XS);
        style.spacing.window_margin = egui::Margin::same(SPACE_SM as i8);
        style.spacing.menu_margin = egui::Margin::same(SPACE_SM as i8);
        style.spacing.interact_size = egui::vec2(MIN_TOUCH, MIN_TOUCH);
        style.spacing.indent = SPACE_MD;
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
        style.interaction.tooltip_grace_time = 0.25;
    });
}

// ---------------------------------------------------------------------------
// 最小幾何図形アイコン (Close / Play / Pause)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Close,
    Play,
    Pause,
}

impl Icon {
    pub fn name(self) -> &'static str {
        match self {
            Icon::Close => "閉じる",
            Icon::Play => "再生",
            Icon::Pause => "一時停止",
        }
    }
}

/// 幾何図形の基本アイコンを `rect` の中央に描く。
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let c = Pos2::new(c.x.round(), c.y.round());
    let stroke = Stroke::new(ICON_STROKE, color);
    match icon {
        Icon::Close => {
            let d = (rect.width().min(rect.height()) * 0.24).max(3.0);
            painter.line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], stroke);
            painter.line_segment([c + egui::vec2(d, -d), c + egui::vec2(-d, d)], stroke);
        }
        Icon::Play => {
            let h = (rect.height() * 0.55).clamp(6.0, 12.0);
            let half_base = h / 3.0_f32.sqrt();
            let x0 = c.x - h / 3.0;
            let pts = vec![
                Pos2::new(x0, c.y - half_base),
                Pos2::new(x0, c.y + half_base),
                Pos2::new(x0 + h, c.y),
            ];
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Pause => {
            let bar_w = 2.8;
            let bar_h = 9.0;
            let gap = 2.4;
            let left = Rect::from_min_size(Pos2::new(c.x - gap * 0.5 - bar_w, c.y - bar_h * 0.5), egui::vec2(bar_w, bar_h));
            let right = Rect::from_min_size(Pos2::new(c.x + gap * 0.5, c.y - bar_h * 0.5), egui::vec2(bar_w, bar_h));
            painter.rect_filled(left, CornerRadius::ZERO, color);
            painter.rect_filled(right, CornerRadius::ZERO, color);
        }
    }
}

/// 取消の `×` (`Glyph::Geo` 用)。
pub fn paint_cancel_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    paint_icon(painter, rect, Icon::Close, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(c: Color32) -> f32 {
        let ch = |u: u8| {
            let s = f32::from(u) / 255.0;
            if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn apply_sets_pure_white_light_theme_and_text_sizes() {
        let ctx = egui::Context::default();
        apply(&ctx);
        let style = ctx.global_style();
        assert_eq!(style.text_styles[&TextStyle::Body].size, TEXT_BODY);
        assert_eq!(style.text_styles[&TextStyle::Small].size, TEXT_SMALL);
        assert_eq!(style.visuals.panel_fill, SURFACE_BG);
        assert_eq!(style.visuals.window_fill, SURFACE_BG);
        assert!(!style.visuals.dark_mode);
        assert_eq!(style.interaction.tooltip_delay, 0.0);
        assert!(!style.interaction.show_tooltips_only_when_still);
    }

    #[test]
    fn corners_are_square_and_panel_shadows_are_sharp_without_blur() {
        let v = visuals();
        assert_eq!(v.window_corner_radius, CornerRadius::ZERO);
        assert_eq!(v.menu_corner_radius, CornerRadius::ZERO);
        assert_eq!(v.window_shadow, PANEL_SHADOW);
        assert_eq!(v.window_shadow.blur, 0);
        assert_eq!(v.window_shadow.offset, [3, 3]);
        assert_eq!(v.popup_shadow, PANEL_SHADOW);
        for w in [
            &v.widgets.noninteractive,
            &v.widgets.inactive,
            &v.widgets.hovered,
            &v.widgets.active,
            &v.widgets.open,
        ] {
            assert_eq!(w.corner_radius, CornerRadius::ZERO);
        }
        assert_eq!(CORNER_RADIUS, 0.0);
    }

    #[test]
    fn rev2_palette_maintains_high_contrast() {
        assert!(contrast(TEXT_PRIMARY, SURFACE_BG) >= 7.0);
        assert!(contrast(HEADER_FG, HEADER_BG) >= 7.0);
        assert!(contrast(TEXT_SECONDARY, SURFACE_BG) >= 7.0);
        assert!(contrast(POSITIVE, SURFACE_BG) >= 4.5);
        assert!(contrast(ACCENT, SURFACE_BG) >= 4.5);
        assert!(contrast(DANGER, SURFACE_BG) >= 4.5);
        assert!(contrast(SPEED_ACTIVE_FG, SPEED_ACTIVE_BG) >= 4.5);
    }

    #[test]
    fn every_hud_dimension_is_a_multiple_of_the_four_pixel_grid() {
        for (name, v) in [
            ("SPACE_XS", SPACE_XS),
            ("SPACE_SM", SPACE_SM),
            ("SPACE_MD", SPACE_MD),
            ("SPACE_LG", SPACE_LG),
            ("SCREEN_MARGIN", SCREEN_MARGIN),
            ("BAR_H", BAR_H),
            ("STRIP_H", STRIP_H),
            ("SWATCH", SWATCH),
            ("MIN_TOUCH", MIN_TOUCH),
            ("WIN_HEAD_H", WIN_HEAD_H),
            ("CLOSE_BTN", CLOSE_BTN),
            ("FLAG_BOX", FLAG_BOX),
            ("TL_ROW_LEFT", TL_ROW_LEFT),
            ("ROW_H", ROW_H),
            ("TL_ROW2_TOP", TL_ROW2_TOP),
            ("TOP_BAR_H", TOP_BAR_H),
            ("LEFT_TOP", LEFT_TOP),
            ("LEFT_PANEL_W", LEFT_PANEL_W),
            ("COMPACT_PANEL_W", COMPACT_PANEL_W),
            ("COMPACT_PANEL_MAX_H", COMPACT_PANEL_MAX_H),
            ("DIV_ROW_H", DIV_ROW_H),
            ("INFO_ROW_H", INFO_ROW_H),
            ("ACTION_H", ACTION_H),
            ("COMBAT_STRIP_H", COMBAT_STRIP_H),
            ("PICK_HINT_H", PICK_HINT_H),
            ("BADGE_H", BADGE_H),
            ("TR_W", TR_W),
            ("TR_ROW_H", TR_ROW_H),
            ("TR_ROW2_TOP", TR_ROW2_TOP),
            ("SPEED_BTN", SPEED_BTN),
            ("MM_TILE_W", MM_TILE_W),
            ("MM_TILE_H", MM_TILE_H),
            ("TOAST_W", TOAST_W),
            ("TOAST_TOP", TOAST_TOP),
            ("TOAST_W_COMPACT", TOAST_W_COMPACT),
            ("TOAST_TOP_COMPACT", TOAST_TOP_COMPACT),
            ("MENU_W", MENU_W),
            ("MENU_ROW_H", MENU_ROW_H),
            ("MENU_SECTION_H", MENU_SECTION_H),
            ("NATION_ROW_H", NATION_ROW_H),
            ("NATION_START_H", NATION_START_H),
            ("MODAL_BTN_H", MODAL_BTN_H),
            ("MODAL_W", MODAL_W),
            ("MODAL_SCREEN_PAD", MODAL_SCREEN_PAD),
            ("COUNTER_W", COUNTER_W),
            ("COUNTER_W_MULTI", COUNTER_W_MULTI),
            ("COUNTER_H", COUNTER_H),
            ("CHIP_W", CHIP_W),
            ("CHIP_W_MULTI", CHIP_W_MULTI),
            ("CHIP_H", CHIP_H),
            ("HIT_MIN", HIT_MIN),
            ("BATTLE_TAG_W", BATTLE_TAG_W),
            ("BATTLE_TAG_H", BATTLE_TAG_H),
            ("BATTLE_TAG_GAP", BATTLE_TAG_GAP),
        ] {
            assert_eq!(v % U, 0.0, "{name} = {v} は U = {U} の倍数ではない");
        }
        // 最小操作サイズ: 全クリック対象は 32 px 以上。
        for (name, v) in [
            ("CLOSE_BTN", CLOSE_BTN),
            ("SPEED_BTN", SPEED_BTN),
            ("DIV_ROW_H", DIV_ROW_H),
            ("INFO_ROW_H", INFO_ROW_H),
            ("ACTION_H", ACTION_H),
            ("MM_TILE_H", MM_TILE_H),
            ("MENU_ROW_H", MENU_ROW_H),
            ("NATION_ROW_H", NATION_ROW_H),
            ("MODAL_BTN_H", MODAL_BTN_H),
            ("WIN_HEAD_H", WIN_HEAD_H),
        ] {
            assert!(v >= MIN_TOUCH, "{name} = {v} は最小タップ領域 {MIN_TOUCH} 未満");
        }
        // 文字の行高は 4 の倍数 (16 / 20 / 24)。
        assert_eq!(
            (TEXT_SMALL, TEXT_BODY, TEXT_LARGE, TEXT_HEADING, TEXT_DISPLAY),
            (12.0, 14.0, 16.0, 20.0, 32.0)
        );
        const {
            assert!(TL_ROW_LEFT >= FLAG_BOX);
            assert!(LEFT_TOP >= TOP_BAR_H);
            assert!(TR_ROW2_TOP >= TR_ROW_H);
            assert!(MM_TILE_W >= MIN_TOUCH);
        }
    }

    #[test]
    fn micro_text_and_the_off_palette_cyan_path_colour_are_gone() {
        let micro = concat!("TEXT_", "MICRO");
        let micro_fn = concat!("micro", "()");
        let cyan = concat!("UNIT_PATH", "_SELECTED");
        let theme_src = include_str!("theme.rs");
        // 検索語そのものを含むこのテスト自身を除いて確認する。
        let non_test = theme_src.split("#[cfg(test)]").next().unwrap();
        for needle in [micro, micro_fn, cyan] {
            assert!(!non_test.contains(needle), "theme.rs に `{needle}` が残っている");
        }
        for (name, src) in [
            ("hud.rs", include_str!("hud.rs")),
            ("widgets.rs", include_str!("widgets.rs")),
            ("screens.rs", include_str!("screens.rs")),
            ("units.rs", include_str!("units.rs")),
            ("battles.rs", include_str!("battles.rs")),
            ("icons.rs", include_str!("icons.rs")),
            ("mod.rs", include_str!("mod.rs")),
        ] {
            let body = src.split("#[cfg(test)]").next().unwrap();
            for needle in [micro, micro_fn, cyan] {
                assert!(!body.contains(needle), "{name} に `{needle}` が残っている");
            }
            // フォントは 4 段階トークン (theme::small / body / large ...) だけを使い、直書きしない。
            let literal = concat!("FontId", "::new(");
            assert!(!body.contains(literal), "{name} に直書きの {literal} が残っている");
        }
    }

    #[test]
    fn compact_breakpoint_is_a_single_threshold() {
        assert!(!is_compact(egui::vec2(1920.0, 1200.0)));
        assert!(!is_compact(egui::vec2(1280.0, 720.0)));
        assert!(is_compact(egui::vec2(844.0, 390.0)));
        assert!(is_compact(egui::vec2(1280.0, 500.0)));
        assert!(is_compact(egui::vec2(900.0, 800.0)));
    }
}
