//! デザイントークン (Neon 案) と、egui の `Style` / `Visuals` への適用。
//!
//! 「数学的に美しい」ことを方針に、装飾ではなく規則で見た目を決める。
//!
//! 1. **角は直角**: 角丸 0・影なし・グラデーションなし。境界は 1 px の線で、線は画素の格子にそろえる。
//! 2. **基本単位 `U = 4 px`**: 余白・寸法は `U` の倍数だけ (`U, 2U, 4U, 8U` = 4 / 8 / 16 / 32)。
//! 3. **文字サイズはほぼ等比 (比 ≈ 1.2)**: 12 / 14 / 17 / 20。行の高さは `U` の倍数 (16 / 20 / 24 / 28)。
//! 4. **色はこの表だけ** (高コントラストの白地 + 黒文字 + 濃色反転)。陣営色・地図の色は別 (`MAP_*` / 戦闘・ユニットのオーバーレイ)。
//! 5. **アイコンは幾何学図形**: 直線と 45° / 90° の角だけ。線の太さは全アイコンで共通 ([`ICON_STROKE`])。
//! 6. パネル内の項目は左揃えの列 (ラベル列・値列) にそろえ、数値は右揃え・等幅数字。
//!
//! # 表記ルール (通知文・ラベル)
//! - ラベルは `scenario.labels` の日本語だけを使う (「国家 (Country)」のような日英併記はしない)。
//! - 通知文は「〜しました」「〜されました」「〜できません」で終え、体言止めの `項目: 内容` 形式にしない。
//! - 用語は「ユニット」「戦闘」「退却」「壊滅」「占領」「所有」「宗主」に揃える。
//! - 閉じる・再生・一時停止のアイコンは [`paint_icon`] / [`icon_button`] で図形として描き、✕ ▶ ⏸ などの記号文字は使わない。

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Shape, Stroke, TextStyle,
};

// ---------------------------------------------------------------------------
// 色 (Neon 案)
// ---------------------------------------------------------------------------

/// 外枠・セグメント境界の色。
pub const BORDER: Color32 = Color32::from_rgb(0x0B, 0x0F, 0x14);
/// 外枠・セグメント境界 (1 px)。
pub const BORDER_STROKE: Stroke = Stroke { width: 1.0, color: BORDER };
/// 表の行区切りの色。
pub const DIVIDER: Color32 = Color32::from_rgb(0xCB, 0xD5, 0xE1);
/// 表の行区切り (1 px)。
pub const DIVIDER_STROKE: Stroke = Stroke { width: 1.0, color: DIVIDER };

/// インスペクタ本文・非選択ボタン。
pub const SURFACE_BG: Color32 = Color32::WHITE;
/// 上部バー・ログ帯。
pub const BAR_BG: Color32 = Color32::from_rgb(0xF4, 0xF5, 0xF7);
/// 非選択タブ・メニュー / 初期化ボタン。
pub const SUBTLE_BG: Color32 = Color32::from_rgb(0xE5, 0xE8, 0xEE);
/// 見出し帯・選択中の速度 / マップモード。
pub const HEADER_BG: Color32 = Color32::from_rgb(0x11, 0x18, 0x27);
pub const HEADER_FG: Color32 = Color32::WHITE;

/// 本文・数値。
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0x0B, 0x0F, 0x14);
/// ラベル。
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0x33, 0x41, 0x55);

/// 日収などのプラス値・成功。
pub const POSITIVE: Color32 = Color32::from_rgb(0x0F, 0x6B, 0x3A);
/// 支配率などの強調数値。
pub const ACCENT: Color32 = Color32::from_rgb(0x1D, 0x4E, 0xD8);

/// 一時停止表示。
pub const PAUSE_BG: Color32 = Color32::from_rgb(0xFE, 0xF3, 0xC7);
pub const PAUSE_FG: Color32 = Color32::from_rgb(0x92, 0x40, 0x0E);

/// 交戦中表示・戦闘見出し。
pub const DANGER_BG: Color32 = Color32::from_rgb(0xB9, 0x1C, 0x1C);
pub const DANGER_FG: Color32 = Color32::WHITE;
/// 戦闘ボックス本文。
pub const DANGER_SOFT_BG: Color32 = Color32::from_rgb(0xFE, 0xF2, 0xF2);

// 同じ値の別名 (用途で名前を分けるだけで、表にない色は増やさない)。
/// 白地の上に置く成功の文字色。
pub const SUCCESS_TEXT: Color32 = POSITIVE;
/// 白地の上に置く危険・エラーの文字色。
pub const DANGER_TEXT: Color32 = DANGER_BG;
/// 白地の上に置く警告 (一時停止など) の文字色。
pub const WARNING_TEXT: Color32 = PAUSE_FG;

// ---- 地図の層 (陣営色・地図の色・マップ上のオーバーレイ。UI クロームのトークン表とは別) ----

/// マップ描画前 / 非表示領域の背景 (モックの海の色)。
pub const MAP_BG: Color32 = Color32::from_rgb(0xBA, 0xD4, 0xE8);
/// 線・マーカーの暗色ハロー。
pub const HALO: Color32 = Color32::from_rgba_premultiplied(10, 20, 40, 170);
/// マーカー上の白い縁取り・文字。
pub const MARKER_OUTLINE: Color32 = Color32::WHITE;
/// 兵力バーの下地。
pub const MARKER_TRACK: Color32 = DIVIDER;
/// 個数バッジの背景。
pub const MARKER_DARK: Color32 = HEADER_BG;
/// 選択中ユニットの四隅の括弧。
pub const SELECT_RING: Color32 = Color32::from_rgb(0xFA, 0xCC, 0x15);
/// 範囲選択 (箱選択) の矩形の塗りと 1 px の枠線。長押しの待機完了を示す小さな正方形にも使う。
pub const BOX_SELECT: Color32 = ACCENT;
pub const BOX_SELECT_FILL: Color32 = Color32::from_rgba_unmultiplied_const(0x1D, 0x4E, 0xD8, 40);
pub const BOX_SELECT_STROKE: Stroke = Stroke { width: 1.0, color: BOX_SELECT };
/// 範囲選択の待機完了を示す正方形の一辺 (4U)。
pub const BOX_SELECT_ARMED_SIDE: f32 = 4.0 * U;
/// 戦闘の強調色 (矢印・バッジ)。
pub const BATTLE: Color32 = DANGER_BG;
/// 戦場の枠の塗り。
pub const BATTLE_FILL: Color32 = Color32::from_rgba_unmultiplied_const(0xB9, 0x1C, 0x1C, 41);
/// 戦場の枠線。
pub const BATTLE_EDGE: Color32 = Color32::from_rgb(0x99, 0x1B, 0x1B);
/// 兵力ゲージ: 低 / 中 / 高。
pub const GAUGE_LOW: Color32 = DANGER_BG;
pub const GAUGE_MID: Color32 = Color32::from_rgb(0xD9, 0x77, 0x06);
pub const GAUGE_HIGH: Color32 = Color32::from_rgb(0x15, 0x80, 0x3D);
/// ユニットの残り経路 (M2 の経路表示 = 金色 と区別する青)。
pub const UNIT_PATH: Color32 = Color32::from_rgb(40, 120, 245);
/// 選択中ユニットの残り経路。
pub const UNIT_PATH_SELECTED: Color32 = Color32::from_rgb(0, 200, 255);
/// 隣接線: 陸路 / 海峡 / 運河 (開発者モードのみ)。
pub const EDGE_LAND: Color32 = Color32::from_rgb(22, 168, 64);
pub const EDGE_STRAIT: Color32 = Color32::from_rgb(0, 200, 235);
pub const EDGE_CANAL: Color32 = Color32::from_rgb(240, 160, 20);
/// 経路の折れ線と始点・終点 (コンソールの `path`、開発者モードのみ)。
pub const PATH_LINE: Color32 = Color32::from_rgb(255, 196, 25);
pub const PATH_START: Color32 = Color32::from_rgb(30, 180, 70);
pub const PATH_GOAL: Color32 = Color32::from_rgb(220, 40, 40);

// ---------------------------------------------------------------------------
// 寸法 (すべて基本単位 U = 4 px の倍数)
// ---------------------------------------------------------------------------

/// 基本単位 (論理ポイント)。
pub const U: f32 = 4.0;
/// 余白の段階 (等比 `U, 2U, 4U, 8U`)。
pub const SPACE_XS: f32 = U;
pub const SPACE_SM: f32 = 2.0 * U;
pub const SPACE_MD: f32 = 4.0 * U;
pub const SPACE_LG: f32 = 8.0 * U;
/// 画面端からオーバーレイウィンドウまでの距離。
pub const SCREEN_MARGIN: f32 = SPACE_MD;
/// 角丸 (常に 0)。
pub const CORNER_RADIUS: f32 = 0.0;

/// 上部バーの高さ (32 px)。
pub const BAR_H: f32 = 8.0 * U;
/// ログ帯・マップモード切替・開発者 2 段目・タブの高さ (24 px)。
pub const STRIP_H: f32 = 6.0 * U;
/// 表の行の高さ。
pub const ROW_H: f32 = STRIP_H;
/// インスペクタの幅 (288 px)。
pub const INSPECTOR_W: f32 = 72.0 * U;
/// ログ帯の幅 (464 px)。
pub const LOG_W: f32 = 116.0 * U;
/// 表のラベル列の幅。
pub const LABEL_W: f32 = 20.0 * U;
/// セルの左右の余白。
pub const CELL_PAD: f32 = 3.0 * U;
/// 色見本 (四角) の一辺。
pub const SWATCH: f32 = 3.0 * U;
/// アイコンボタンの一辺。
pub const ICON_BOX: f32 = STRIP_H;
/// アイコンの線の太さ (全アイコンで共通)。
pub const ICON_STROKE: f32 = 2.0;

// ---------------------------------------------------------------------------
// 文字サイズ (比 ≈ 1.2 の 4 段階) と行の高さ
// ---------------------------------------------------------------------------

pub const TEXT_SMALL: f32 = 12.0;
pub const TEXT_BODY: f32 = 14.0;
pub const TEXT_LARGE: f32 = 17.0;
pub const TEXT_HEADING: f32 = 20.0;

pub fn small() -> FontId {
    FontId::new(TEXT_SMALL, FontFamily::Proportional)
}
pub fn body() -> FontId {
    FontId::new(TEXT_BODY, FontFamily::Proportional)
}
pub fn large() -> FontId {
    FontId::new(TEXT_LARGE, FontFamily::Proportional)
}
/// 数値用の等幅フォント (本文サイズ)。
pub fn mono() -> FontId {
    FontId::new(TEXT_BODY, FontFamily::Monospace)
}
/// 数値用の等幅フォント (小サイズ)。
pub fn mono_small() -> FontId {
    FontId::new(TEXT_SMALL, FontFamily::Monospace)
}

// ---------------------------------------------------------------------------
// 適用
// ---------------------------------------------------------------------------

/// トークンを反映した `Visuals` (ライトテーマ。角丸 0・影なし・1 px の枠)。
pub fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::light();
    let square = CornerRadius::ZERO;
    v.panel_fill = BAR_BG;
    v.window_fill = SURFACE_BG;
    v.faint_bg_color = SUBTLE_BG;
    v.extreme_bg_color = SURFACE_BG;
    v.window_stroke = BORDER_STROKE;
    v.window_corner_radius = square;
    v.menu_corner_radius = square;
    v.window_shadow = egui::Shadow::NONE;
    v.popup_shadow = egui::Shadow::NONE;
    v.resize_corner_size = U;
    v.override_text_color = None;

    v.widgets.noninteractive.bg_fill = BAR_BG;
    v.widgets.noninteractive.weak_bg_fill = BAR_BG;
    v.widgets.noninteractive.bg_stroke = DIVIDER_STROKE;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);

    v.widgets.inactive.bg_fill = SURFACE_BG;
    v.widgets.inactive.weak_bg_fill = SURFACE_BG;
    v.widgets.inactive.bg_stroke = BORDER_STROKE;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);

    v.widgets.hovered.bg_fill = SUBTLE_BG;
    v.widgets.hovered.weak_bg_fill = SUBTLE_BG;
    v.widgets.hovered.bg_stroke = BORDER_STROKE;
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);

    v.widgets.active.bg_fill = HEADER_BG;
    v.widgets.active.weak_bg_fill = HEADER_BG;
    v.widgets.active.bg_stroke = BORDER_STROKE;
    v.widgets.active.fg_stroke = Stroke::new(1.0, HEADER_FG);

    v.widgets.open.bg_fill = SUBTLE_BG;
    v.widgets.open.weak_bg_fill = SUBTLE_BG;
    v.widgets.open.bg_stroke = BORDER_STROKE;
    v.widgets.open.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);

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
    // 選択中 (速度・マップモード・選択ラベル) は濃色反転。
    v.selection.bg_fill = HEADER_BG;
    v.selection.stroke = Stroke::new(1.0, HEADER_FG);
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = WARNING_TEXT;
    v.error_fg_color = DANGER_TEXT;
    v
}

/// 起動時に 1 度呼ぶ: ライトテーマ (OS のダークモード設定に左右されない) と文字サイズ・余白を適用する。
///
/// フォント (日本語フォールバック) の登録は [`super::install_japanese_fonts`] が別に行う。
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
        style.spacing.interact_size = egui::vec2(SPACE_LG, STRIP_H);
        style.spacing.indent = SPACE_MD;
    });
}

// ---------------------------------------------------------------------------
// 図形で描くアイコン (直線と 45° / 90° の角、線の太さは共通)
// ---------------------------------------------------------------------------

/// [`icon_button`] で描けるアイコン。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// 閉じる (対角線 2 本)。
    Close,
    /// 再生 (右向きの正三角形)。
    Play,
    /// 一時停止 (縦線 2 本)。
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
    let c = Pos2::new(c.x.round(), c.y.round());
    let stroke = Stroke::new(ICON_STROKE, color);
    match icon {
        Icon::Close => {
            let d = U;
            painter.line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], stroke);
            painter.line_segment([c + egui::vec2(d, -d), c + egui::vec2(-d, d)], stroke);
        }
        Icon::Play => {
            // 正三角形 (高さ 12、底辺 = 高さ × 2 / √3 ≈ 14)。重心が中央に来るよう左へ寄せる。
            let h = 3.0 * U;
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
            let (h, dx) = (1.5 * U, 1.0 * U);
            for s in [-1.0, 1.0] {
                let x = c.x + s * dx;
                painter.line_segment([Pos2::new(x, c.y - h), Pos2::new(x, c.y + h)], stroke);
            }
        }
    }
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
        assert_eq!(style.visuals.panel_fill, BAR_BG);
        assert!(!style.visuals.dark_mode);
    }

    #[test]
    fn corners_are_square_and_shadows_are_absent() {
        let v = visuals();
        assert_eq!(v.window_corner_radius, CornerRadius::ZERO);
        assert_eq!(v.menu_corner_radius, CornerRadius::ZERO);
        assert_eq!(v.window_shadow, egui::Shadow::NONE);
        assert_eq!(v.popup_shadow, egui::Shadow::NONE);
        for w in [&v.widgets.noninteractive, &v.widgets.inactive, &v.widgets.hovered, &v.widgets.active, &v.widgets.open] {
            assert_eq!(w.corner_radius, CornerRadius::ZERO);
        }
        assert_eq!(CORNER_RADIUS, 0.0);
    }

    #[test]
    fn text_sizes_are_strictly_increasing_with_a_near_constant_ratio() {
        const { assert!(TEXT_SMALL < TEXT_BODY && TEXT_BODY < TEXT_LARGE && TEXT_LARGE < TEXT_HEADING) };
        for w in [TEXT_SMALL, TEXT_BODY, TEXT_LARGE, TEXT_HEADING].windows(2) {
            let ratio = w[1] / w[0];
            assert!((1.1..=1.3).contains(&ratio), "{} → {}: {ratio}", w[0], w[1]);
        }
    }

    #[test]
    fn dimensions_sit_on_the_four_pixel_grid() {
        for (name, v) in [
            ("SPACE_XS", SPACE_XS),
            ("SPACE_SM", SPACE_SM),
            ("SPACE_MD", SPACE_MD),
            ("SPACE_LG", SPACE_LG),
            ("SCREEN_MARGIN", SCREEN_MARGIN),
            ("BAR_H", BAR_H),
            ("STRIP_H", STRIP_H),
            ("ROW_H", ROW_H),
            ("INSPECTOR_W", INSPECTOR_W),
            ("LOG_W", LOG_W),
            ("LABEL_W", LABEL_W),
            ("CELL_PAD", CELL_PAD),
            ("SWATCH", SWATCH),
            ("ICON_BOX", ICON_BOX),
        ] {
            assert_eq!(v % U, 0.0, "{name} = {v} は U = {U} の倍数ではない");
        }
        assert_eq!((BAR_H, STRIP_H, INSPECTOR_W), (32.0, 24.0, 288.0));
        assert_eq!([SPACE_XS, SPACE_SM, SPACE_MD, SPACE_LG], [4.0, 8.0, 16.0, 32.0]);
    }
}
