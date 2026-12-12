//! 最小のデザイントークンと、egui の `Style` / `Visuals` への適用。
//!
//! HUD・コンソール・ユニット/戦闘のオーバーレイは、色・余白・角丸・文字サイズを
//! すべてここのトークン経由で参照する (個別のリテラルを書かない)。
//!
//! # 表記ルール (通知文・ラベル)
//! - ラベルは `scenario.labels` の日本語だけを使う (「国家 (Country)」のような日英併記はしない)。
//! - 通知文は「〜しました」「〜されました」「〜できません」で終え、体言止めの `項目: 内容` 形式にしない。
//! - 用語は「ユニット」「戦闘」「退却」「壊滅」「占領」「所有」「宗主」に揃える。
//! - 閉じる・再生・一時停止のアイコンは [`icon_button`] で図形として描き、✕ ▶ ⏸ などの記号文字は使わない。

use eframe::egui::{self, Color32, FontFamily, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, TextStyle};

// ---------------------------------------------------------------------------
// 色
// ---------------------------------------------------------------------------

/// 上部バーなどパネルの背景。
pub const PANEL_BG: Color32 = Color32::from_rgb(248, 250, 252);
/// ウィンドウ・ポップアップの背景。
pub const WINDOW_BG: Color32 = Color32::WHITE;
/// 入力欄などの凹んだ背景。
pub const FIELD_BG: Color32 = Color32::from_rgb(243, 246, 250);
/// マップ描画前 / 非表示領域の背景。
pub const MAP_BG: Color32 = Color32::from_rgb(236, 241, 246);
/// 選択パネル (マップに重なる半透明オーバーレイ) の背景。
pub const OVERLAY_BG: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 242);
/// コンソールウィンドウの背景。
pub const CONSOLE_BG: Color32 = Color32::from_rgba_unmultiplied_const(252, 253, 255, 244);
/// 枠線。
pub const BORDER: Color32 = Color32::from_gray(205);

/// 主テキスト。
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(30, 35, 45);
/// 補助テキスト (注記・単位・ヒント)。
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(95, 102, 115);
/// 強調色 (選択・ヘルプ・リンク的な要素)。
pub const ACCENT: Color32 = Color32::from_rgb(14, 110, 150);
/// 成功。
pub const SUCCESS: Color32 = Color32::from_rgb(22, 130, 58);
/// 警告 (一時停止中・補完ヒントなど)。
pub const WARNING: Color32 = Color32::from_rgb(160, 90, 15);
/// 危険・エラー。
pub const DANGER: Color32 = Color32::from_rgb(200, 38, 38);
/// 成功通知の背景。
pub const SUCCESS_BG: Color32 = Color32::from_rgb(234, 248, 238);
/// 危険通知の背景。
pub const DANGER_BG: Color32 = Color32::from_rgb(255, 236, 236);
/// バッジ (占領中) の背景。
pub const BADGE_DANGER_BG: Color32 = Color32::from_rgb(150, 30, 30);
/// バッジ上の文字。
pub const BADGE_TEXT: Color32 = Color32::WHITE;

// ---- マップ上のオーバーレイ (背景の地図色に依らず読めるよう、暗いハローと白い縁取りを使う) ----

/// 線・マーカーの暗色ハロー。
pub const HALO: Color32 = Color32::from_rgba_premultiplied(10, 20, 40, 170);
/// マーカー上の白い縁取り・文字。
pub const MARKER_OUTLINE: Color32 = Color32::WHITE;
/// 兵力バーの下地・個数バッジの背景。
pub const MARKER_DARK: Color32 = Color32::from_rgb(30, 34, 44);
/// 選択中ユニットのリング。
pub const SELECT_RING: Color32 = Color32::from_rgb(255, 205, 30);
/// 戦闘の強調色 (矢印・輪・バッジ)。
pub const BATTLE: Color32 = Color32::from_rgb(222, 32, 32);
/// 戦闘の輪の塗り。
pub const BATTLE_FILL: Color32 = Color32::from_rgba_unmultiplied_const(222, 32, 32, 70);
/// 交差した剣の柄。
pub const BATTLE_GUARD: Color32 = Color32::from_rgb(255, 214, 120);
/// 兵力ゲージ: 低 / 中 / 高。
pub const GAUGE_LOW: Color32 = Color32::from_rgb(220, 40, 40);
pub const GAUGE_MID: Color32 = Color32::from_rgb(240, 170, 20);
pub const GAUGE_HIGH: Color32 = Color32::from_rgb(60, 180, 75);
/// ユニットの残り経路 (M2 の経路表示 = 金色 と区別する青)。
pub const UNIT_PATH: Color32 = Color32::from_rgb(40, 120, 245);
/// 選択中ユニットの残り経路。
pub const UNIT_PATH_SELECTED: Color32 = Color32::from_rgb(0, 200, 255);
/// 隣接線: 陸路 / 海峡 / 運河。
pub const EDGE_LAND: Color32 = Color32::from_rgb(22, 168, 64);
pub const EDGE_STRAIT: Color32 = Color32::from_rgb(0, 200, 235);
pub const EDGE_CANAL: Color32 = Color32::from_rgb(240, 160, 20);
/// 経路の折れ線と始点・終点。
pub const PATH_LINE: Color32 = Color32::from_rgb(255, 196, 25);
pub const PATH_START: Color32 = Color32::from_rgb(30, 180, 70);
pub const PATH_GOAL: Color32 = Color32::from_rgb(220, 40, 40);

// ---------------------------------------------------------------------------
// 余白・角丸
// ---------------------------------------------------------------------------

/// 余白の段階 (論理ポイント)。
pub const SPACE_XS: f32 = 2.0;
pub const SPACE_SM: f32 = 4.0;
pub const SPACE_MD: f32 = 8.0;
pub const SPACE_LG: f32 = 12.0;
/// 画面端からオーバーレイパネルまでの距離。
pub const SCREEN_MARGIN: f32 = SPACE_LG;
/// 角丸 (通常 / 小さな要素)。
pub const CORNER: f32 = 4.0;
pub const CORNER_SMALL: f32 = 2.0;
/// グリッド (ラベル / 値の表) の列間・行間。
pub const GRID_SPACING: [f32; 2] = [SPACE_LG, SPACE_SM];

// ---------------------------------------------------------------------------
// 文字サイズ (4 段階)
// ---------------------------------------------------------------------------

pub const TEXT_SMALL: f32 = 12.0;
pub const TEXT_BODY: f32 = 14.0;
pub const TEXT_LARGE: f32 = 16.0;
pub const TEXT_HEADING: f32 = 18.0;

// ---------------------------------------------------------------------------
// 適用
// ---------------------------------------------------------------------------

/// トークンを反映した `Visuals` (ライトテーマ)。
pub fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::light();
    v.panel_fill = PANEL_BG;
    v.window_fill = WINDOW_BG;
    v.extreme_bg_color = FIELD_BG;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CORNER.into();
    v.menu_corner_radius = CORNER.into();
    v.widgets.noninteractive.fg_stroke.color = TEXT_PRIMARY;
    v.widgets.noninteractive.bg_stroke.color = BORDER;
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CORNER.into();
    }
    v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = WARNING;
    v.error_fg_color = DANGER;
    v
}

/// 起動時に 1 度呼ぶ: ライトテーマ (OS のダークモード設定に左右されない) と文字サイズ・余白を適用する。
///
/// フォント (日本語フォールバック) の登録は [`super::install_japanese_fonts`] が別に行う。
pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    ctx.set_visuals_of(egui::Theme::Light, visuals());
    ctx.style_mut_of(egui::Theme::Light, |style| {
        let proportional = |size| FontId::new(size, FontFamily::Proportional);
        style.text_styles.insert(TextStyle::Small, proportional(TEXT_SMALL));
        style.text_styles.insert(TextStyle::Body, proportional(TEXT_BODY));
        style.text_styles.insert(TextStyle::Button, proportional(TEXT_BODY));
        style.text_styles.insert(TextStyle::Heading, proportional(TEXT_HEADING));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::new(TEXT_BODY, FontFamily::Monospace));
        style.spacing.item_spacing = egui::vec2(SPACE_MD, SPACE_SM);
        style.spacing.button_padding = egui::vec2(SPACE_MD, SPACE_XS + 1.0);
    });
}

// ---------------------------------------------------------------------------
// 図形で描くアイコン
// ---------------------------------------------------------------------------

/// [`icon_button`] で描けるアイコン。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// 閉じる (×)。
    Close,
    /// 再生 (右向き三角)。
    Play,
    /// 一時停止 (縦棒 2 本)。
    Pause,
}

impl Icon {
    /// アクセシビリティ用の名前。
    pub fn name(self) -> &'static str {
        match self {
            Icon::Close => "閉じる",
            Icon::Play => "再生",
            Icon::Pause => "一時停止",
        }
    }
}

/// アイコンの図形を `rect` (正方形) の中に描く。
pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.5;
    match icon {
        Icon::Close => {
            let d = r * 0.5;
            let stroke = Stroke::new(1.6, color);
            painter.line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], stroke);
            painter.line_segment([c + egui::vec2(d, -d), c + egui::vec2(-d, d)], stroke);
        }
        Icon::Play => {
            let (h, w) = (r * 0.55, r * 0.5);
            // 重心が中央に見えるよう、わずかに右へ寄せる。
            let x = c.x + r * 0.08;
            let pts = vec![
                Pos2::new(x - w * 0.8, c.y - h),
                Pos2::new(x - w * 0.8, c.y + h),
                Pos2::new(x + w * 1.0, c.y),
            ];
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Pause => {
            let (h, w) = (r * 0.55, r * 0.17);
            for dx in [-r * 0.28, r * 0.28] {
                let bar = Rect::from_center_size(c + egui::vec2(dx, 0.0), egui::vec2(w * 2.0, h * 2.0));
                painter.rect_filled(bar, 1.0, color);
            }
        }
    }
}

/// 正方形のアイコンボタン。ホバー・フォーカス時だけ背景を出す。ツールチップは呼び出し側で付ける。
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, size: f32) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), icon.name())
    });
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        if response.hovered() || response.has_focus() {
            ui.painter()
                .rect_filled(rect, CORNER_SMALL, visuals.weak_bg_fill);
        }
        paint_icon(ui.painter(), rect, icon, visuals.fg_stroke.color);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_sets_light_theme_and_text_sizes() {
        let ctx = egui::Context::default();
        apply(&ctx);
        let style = ctx.global_style();
        assert_eq!(style.text_styles[&TextStyle::Body].size, TEXT_BODY);
        assert_eq!(style.text_styles[&TextStyle::Small].size, TEXT_SMALL);
        assert_eq!(style.text_styles[&TextStyle::Heading].size, TEXT_HEADING);
        assert_eq!(style.visuals.panel_fill, PANEL_BG);
        assert!(!style.visuals.dark_mode);
    }

    #[test]
    fn text_sizes_are_strictly_increasing() {
        const { assert!(TEXT_SMALL < TEXT_BODY && TEXT_BODY < TEXT_LARGE && TEXT_LARGE < TEXT_HEADING) };
    }
}
