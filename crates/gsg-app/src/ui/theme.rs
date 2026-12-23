//! UI Rev4 デザイントークン (3 段階の紙面トーン + 極薄ヘアライン + 機能色) と egui `Style` / `Visuals` 適用。
//!
//! - **3 段階の紙面トーン**: 押せるボタン・浮きカードは `SURFACE_BG` (`#FFFFFF`)、パネル・モーダルの基底は
//!   `SURFACE_BASE` (`#F7F7F7`)、凹み領域・押せない状態タグ・非活性ボタンは `SURFACE_SUNK` (`#EFEFEF`)。
//!   パネルの内側は 360 度の黒枠 (箱イン箱) ではなく、`HAIRLINE_STROKE` (1 px の極薄線) と余白で区切る。
//! - **黒枠は「押せる」の印**: 外枠 `#111111` 2 px、ボタン 1.5 px。セル 1 px の黒枠は枠なしのセル用の予備。
//! - **角は直角**: `CORNER_RADIUS = 0`、ぼかし無し 3×3 オフセット影 (`rgba(17, 17, 17, 0.24)`)。
//! - **黒地反転階層**: ウィンドウ見出し帯・選択中タブ・再生中の速度・選択中マップモードは `#111111` 背景に `#FFFFFF` 文字。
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

/// 3 段階の紙面トーン (1): 押せるボタン・浮きカード・最前面の強調面 (`#FFFFFF`)。
pub const SURFACE_BG: Color32 = Color32::WHITE;
/// 3 段階の紙面トーン (2): パネル・モーダルの基底面。黄みのない中立の紙白 (`#F7F7F7`)。
pub const SURFACE_BASE: Color32 = Color32::from_rgb(0xF7, 0xF7, 0xF7);
/// 3 段階の紙面トーン (3): 凹み領域・押せない状態タグ・非活性ボタン・一時停止中の速度セル (`#EFEFEF`)。
pub const SURFACE_SUNK: Color32 = Color32::from_rgb(0xEF, 0xEF, 0xEF);
/// パネル内の情報行・リスト区切り用の極薄ヘアライン (`#111111` を α 約 14%)。
pub const HAIRLINE: Color32 = Color32::from_rgba_unmultiplied_const(0x11, 0x11, 0x11, 36);
/// ヘアラインの太さ (1.0 px)。外枠 `PANEL_STROKE` (2.0 px)・ボタン枠 `BTN_STROKE` (1.5 px) より弱い。
pub const HAIRLINE_STROKE: Stroke = Stroke { width: 1.0, color: HAIRLINE };
/// 押せる行の右端に添えるシェブロン `›` の幅 (4 px 格子)。
pub const CHEVRON_W: f32 = 8.0;
/// シェブロン `›` の高さ (4 px 格子)。
pub const CHEVRON_H: f32 = 12.0;
/// 選択中の行の左端に立てる黒バーの幅 (4 px 格子)。
pub const SELECT_BAR_W: f32 = 4.0;
/// 見出し帯・選択中マップモード・選択中ボタンの背景 (`#111111`)。
pub const HEADER_BG: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);
/// 黒地反転時の文字・アイコン色 (`#FFFFFF`)。
pub const HEADER_FG: Color32 = Color32::WHITE;
/// 見出し帯の補助文字色 (`#CCCCCC`)。
pub const HEADER_MUTED: Color32 = Color32::from_rgb(0xCC, 0xCC, 0xCC);
/// M7d-2: 建設中の枠の塗り (無彩色の灰色)。
pub const SLOT_PENDING: Color32 = HEADER_MUTED;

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

/// 右上クロノメータ (再生中の速度・再生ボタン) は他の「選択中」と同じ黒反転 (`#111111` 地 + 白文字)。
pub const SPEED_ACTIVE_BG: Color32 = HEADER_BG;
pub const SPEED_ACTIVE_FG: Color32 = HEADER_FG;
/// 一時停止中の選択済み速度: 凹んだ紙色 + 墨文字 (黒く点灯させない。止まっていることを周辺視野で伝える)。
pub const SPEED_PAUSED_BG: Color32 = SURFACE_SUNK;
pub const SPEED_PAUSED_FG: Color32 = TEXT_PRIMARY;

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
// ---- 外交マップ (M7b)。中心の国から見た関係の塗り分け。明るさの順を 中心 < 戦争 < 同盟 < そのほか < 停戦 に離し、
// 戦争は斜線、中心の国は二重輪郭も併用して、色だけに頼らない。----
pub const DIPLO_CENTER: Color32 = Color32::from_rgb(0x2F, 0x6D, 0xB5);
pub const DIPLO_WAR: Color32 = Color32::from_rgb(0xDE, 0x62, 0x56);
/// 戦争中の国の斜線の濃いほう。
pub const DIPLO_WAR_STRIPE: Color32 = Color32::from_rgb(0xA8, 0x2A, 0x22);
pub const DIPLO_ALLY: Color32 = Color32::from_rgb(0x5F, 0xB0, 0x7A);
pub const DIPLO_TRUCE: Color32 = Color32::from_rgb(0xF6, 0xD8, 0x6B);
pub const DIPLO_NEUTRAL: Color32 = Color32::from_rgb(0xC4, 0xC7, 0xCB);
/// 包囲網の枠 (地図の枠は `map.wgsl` の `COALITION_COLOR`)。
pub const DIPLO_COALITION: Color32 = Color32::from_rgb(0x6A, 0x2C, 0x91);
/// 戦争・同盟の線の太さ (中心の国がかかわる線 / ほかの国どうしの線)。
pub const DIPLO_LINE: f32 = 5.0;
pub const DIPLO_LINE_THIN: f32 = 3.0;
/// 線の中ほどに置く記号の 1 辺 (同上)。
pub const DIPLO_BADGE: f32 = 5.0 * U;
pub const DIPLO_BADGE_SMALL: f32 = 4.0 * U;

// ---- ブランド (Step 3: 外側の「表紙」だけで使う。対局中の HUD には置かない) ----

/// ブランド朱色 (`#FF5426`)。用途はロゴマークの首都領域・共有カード下端の `ENGINE` 文字・Web ローディング進捗バーのみ。
/// 禁止 (ブラックリスト): パネル・見出し・ブランド帯の左端などに装飾用の縦バーを描かない。
/// ゲーム内の交戦・危険赤 [`DANGER`] (`#C42820`) とは別の色で、混ぜない。
pub const BRAND_ORANGE: Color32 = Color32::from_rgb(0xFF, 0x54, 0x26);
/// ブランドの純白 (`#FFFFFF`。ロゴ Light 版の地色、Web ローディングの背景)。
pub const BRAND_PAPER: Color32 = Color32::WHITE;

/// 陣営選択ランチャー (地図を隠さず左に寄せる): 画面幅 960 以上の幅 / コンパクトの幅 / ブランド帯の高さ。
pub const LAUNCHER_W: f32 = MODAL_W;
pub const LAUNCHER_W_COMPACT: f32 = 100.0 * U;
pub const LAUNCHER_BAND_H: f32 = 18.0 * U;
pub const LAUNCHER_BAND_H_COMPACT: f32 = 14.0 * U;
/// ランチャーの正方形マークの高さ。
pub const LAUNCHER_LOGO_H: f32 = 14.0 * U;
pub const LAUNCHER_LOGO_H_COMPACT: f32 = 11.0 * U;

/// UI Rev4 Step 2: ブロッキングなモーダル (出来事・終局・結果共有・確認) の背面の暗幕 (`rgba(14,16,22,115)`)。
pub const SCRIM: Color32 = Color32::from_rgba_unmultiplied_const(14, 16, 22, 115);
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
/// シナリオ切替ボタン (名前 20 + バージョン 16 の 2 行) の高さ。
pub const SCENARIO_BTN_H: f32 = 10.0 * U;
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
/// 右下の帯の外寸の高さ (タイル + 上下の余白 2 px + 枠 2 px)。
pub const MM_STRIP_H: f32 = MM_TILE_H + 2.0 * U;

// ---- トースト ----
pub const TOAST_W: f32 = 120.0 * U;
pub const TOAST_TOP: f32 = U;
pub const TOAST_W_COMPACT: f32 = 100.0 * U;
pub const TOAST_TOP_COMPACT: f32 = LEFT_TOP;
pub const TOAST_SECS: f64 = 4.0;
/// UI Rev4 Step 2: 出来事モーダルが現れてからこの秒数のあいだ、Space (一時停止の切替) を無視する
/// (表示の瞬間の連打・押しっぱなしが、モーダルを即座に閉じたり再開させたりしないように)。
pub const EVENT_SPACE_GUARD_SECS: f64 = 0.3;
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

// ---- スマートフォンの丸角・ノッチ安全領域 ----

/// 画面四辺の安全領域余白 (論理 pt、4 px 格子に切り上げ)。地図は全画面のまま、HUD と窓だけを内側へ寄せる。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SafeInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl SafeInsets {
    pub const ZERO: Self = Self { top: 0.0, right: 0.0, bottom: 0.0, left: 0.0 };

    /// ブラウザが報告した `env(safe-area-inset-*)` を 4 px 格子に切り上げる。
    /// タッチ端末 (`coarse == true`) では、丸角が 0 と報告される Android/iOS でも隅の UI が
    /// 潰れないよう最低余白 (上下 12 px・左右 20 px) を確保する。
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn for_mobile(top: f32, right: f32, bottom: f32, left: f32, coarse: bool) -> Self {
        let round4 = |v: f32| {
            let v = if v.is_finite() { v.max(0.0) } else { 0.0 };
            (v / U).ceil() * U
        };
        let (min_tb, min_lr) = if coarse { (3.0 * U, 5.0 * U) } else { (0.0, 0.0) };
        Self {
            top: round4(top).max(min_tb),
            right: round4(right).max(min_lr),
            bottom: round4(bottom).max(min_tb),
            left: round4(left).max(min_lr),
        }
    }

    /// `anchor` に張り付く `Area` の offset に足す安全領域のずらし量。
    pub fn offset_for(self, anchor: egui::Align2) -> egui::Vec2 {
        let dx = match anchor.x() {
            egui::Align::Min => self.left,
            egui::Align::Max => -self.right,
            egui::Align::Center => (self.left - self.right) * 0.5,
        };
        let dy = match anchor.y() {
            egui::Align::Min => self.top,
            egui::Align::Max => -self.bottom,
            egui::Align::Center => (self.top - self.bottom) * 0.5,
        };
        egui::vec2(dx, dy)
    }
}

const SAFE_INSETS_KEY: &str = "gsg_safe_insets";

#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn set_safe_insets(ctx: &egui::Context, insets: SafeInsets) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(SAFE_INSETS_KEY), insets));
}

pub fn safe_insets(ctx: &egui::Context) -> SafeInsets {
    ctx.data(|d| d.get_temp::<SafeInsets>(egui::Id::unique(SAFE_INSETS_KEY))).unwrap_or(SafeInsets::ZERO)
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
        assert!(contrast(SPEED_ACTIVE_FG, SPEED_ACTIVE_BG) >= 7.0);
        assert!(contrast(SPEED_PAUSED_FG, SPEED_PAUSED_BG) >= 7.0);
    }

    #[test]
    fn brand_orange_is_a_separate_cover_colour_from_the_danger_red() {
        assert_eq!(BRAND_ORANGE, Color32::from_rgb(0xFF, 0x54, 0x26));
        assert_eq!(BRAND_PAPER, Color32::WHITE);
        assert_ne!(BRAND_ORANGE, DANGER);
        // 色相も別 (橙 ≈ 14°、危険赤 ≈ 3°) で、並べて見分けられるだけ離れている。
        let dist = |a: Color32, b: Color32| {
            let d = |x: u8, y: u8| (f32::from(x) - f32::from(y)).powi(2);
            (d(a.r(), b.r()) + d(a.g(), b.g()) + d(a.b(), b.b())).sqrt()
        };
        assert!(dist(BRAND_ORANGE, DANGER) > 60.0, "{}", dist(BRAND_ORANGE, DANGER));
        // 紙色の上でも朱色の面が見える (面の識別 3:1 以上)。
        assert!(contrast(BRAND_ORANGE, BRAND_PAPER) >= 2.5, "{}", contrast(BRAND_ORANGE, BRAND_PAPER));
        assert!(contrast(TEXT_PRIMARY, BRAND_PAPER) >= 7.0);
    }

    #[test]
    fn three_surface_tones_keep_text_readable_and_stay_distinct() {
        assert_eq!(SURFACE_BG, Color32::from_rgb(0xFF, 0xFF, 0xFF));
        assert_eq!(SURFACE_BASE, Color32::from_rgb(0xF7, 0xF7, 0xF7));
        assert_eq!(SURFACE_SUNK, Color32::from_rgb(0xEF, 0xEF, 0xEF));
        for (name, bg) in [
            ("BRAND_PAPER", BRAND_PAPER),
            ("SURFACE_BG", SURFACE_BG),
            ("SURFACE_BASE", SURFACE_BASE),
            ("SURFACE_SUNK", SURFACE_SUNK),
        ] {
            assert!(bg.r() == bg.g() && bg.g() == bg.b(), "{name} は無彩色であること: {bg:?}");
        }
        for (name, bg) in [("SURFACE_BG", SURFACE_BG), ("SURFACE_BASE", SURFACE_BASE), ("SURFACE_SUNK", SURFACE_SUNK)] {
            assert!(contrast(TEXT_PRIMARY, bg) >= 15.0, "{name} 上の TEXT_PRIMARY が 15:1 未満");
            assert!(contrast(TEXT_SECONDARY, bg) >= 7.0, "{name} 上の TEXT_SECONDARY が 7:1 未満");
        }
        // 段差は明るさの順 (白 > 基底 > 凹み)。
        assert!(relative_luminance(SURFACE_BG) > relative_luminance(SURFACE_BASE));
        assert!(relative_luminance(SURFACE_BASE) > relative_luminance(SURFACE_SUNK));
    }

    #[test]
    fn hairline_is_weaker_than_the_button_and_panel_strokes() {
        assert_eq!(HAIRLINE_STROKE.width, 1.0);
        const {
            assert!(HAIRLINE_STROKE.width < BTN_STROKE.width && BTN_STROKE.width < PANEL_STROKE.width);
        }
        assert_eq!(HAIRLINE.a(), 36);
    }

    #[test]
    fn the_speed_bar_is_black_inverted_not_olive_green() {
        assert_eq!(SPEED_ACTIVE_BG, HEADER_BG);
        assert_eq!(SPEED_ACTIVE_FG, HEADER_FG);
        assert_ne!(SPEED_ACTIVE_BG, Color32::from_rgb(0x46, 0x78, 0x18));
        assert_eq!(SPEED_PAUSED_BG, SURFACE_SUNK);
    }

    #[test]
    fn every_hud_dimension_is_a_multiple_of_the_four_pixel_grid() {
        for (name, v) in [
            ("CHEVRON_W", CHEVRON_W),
            ("CHEVRON_H", CHEVRON_H),
            ("SELECT_BAR_W", SELECT_BAR_W),
            ("SPACE_XS", SPACE_XS),
            ("SPACE_SM", SPACE_SM),
            ("SPACE_MD", SPACE_MD),
            ("SPACE_LG", SPACE_LG),
            ("SCREEN_MARGIN", SCREEN_MARGIN),
            ("BAR_H", BAR_H),
            ("STRIP_H", STRIP_H),
            ("SWATCH", SWATCH),
            ("MIN_TOUCH", MIN_TOUCH),
            ("SCENARIO_BTN_H", SCENARIO_BTN_H),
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
            ("LAUNCHER_W", LAUNCHER_W),
            ("LAUNCHER_W_COMPACT", LAUNCHER_W_COMPACT),
            ("LAUNCHER_BAND_H", LAUNCHER_BAND_H),
            ("LAUNCHER_BAND_H_COMPACT", LAUNCHER_BAND_H_COMPACT),
            ("LAUNCHER_LOGO_H", LAUNCHER_LOGO_H),
            ("LAUNCHER_LOGO_H_COMPACT", LAUNCHER_LOGO_H_COMPACT),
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
            ("SCENARIO_BTN_H", SCENARIO_BTN_H),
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
        let brand_bar = concat!("BRAND_BAR", "_W");
        let op_bar = concat!("OP_BAR", "_W");
        let white_sq = concat!("draw_nation", "_focus");
        let theme_src = include_str!("theme.rs");
        // 検索語そのものを含むこのテスト自身を除いて確認する。
        let non_test = theme_src.split("#[cfg(test)]").next().unwrap();
        for needle in [micro, micro_fn, cyan, brand_bar, op_bar, white_sq] {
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
            ("peace.rs", include_str!("peace.rs")),
            ("guide.rs", include_str!("guide.rs")),
            ("breakdown.rs", include_str!("breakdown.rs")),
            ("inspect.rs", include_str!("inspect.rs")),
            ("errors.rs", include_str!("errors.rs")),
            ("brand.rs", include_str!("brand.rs")),
        ] {
            let body = src.split("#[cfg(test)]").next().unwrap();
            for needle in [micro, micro_fn, cyan, brand_bar, op_bar, white_sq] {
                assert!(!body.contains(needle), "{name} に `{needle}` が残っている");
            }
            // フォントは 4 段階トークン (theme::small / body / large ...) だけを使い、直書きしない。
            let literal = concat!("FontId", "::new(");
            assert!(!body.contains(literal), "{name} に直書きの {literal} が残っている");
        }
    }

    #[test]
    fn scrim_is_the_spec_colour_and_the_space_guard_is_300ms() {
        assert_eq!(SCRIM, Color32::from_rgba_unmultiplied(14, 16, 22, 115));
        assert_eq!(SCRIM.a(), 115);
        assert_eq!(EVENT_SPACE_GUARD_SECS, 0.3);
    }

    #[test]
    fn safe_insets_round_to_grid_and_reserve_mobile_corner_clearance() {
        assert_eq!(SafeInsets::for_mobile(0.0, 0.0, 0.0, 0.0, false), SafeInsets::ZERO);
        assert_eq!(
            SafeInsets::for_mobile(0.0, 0.0, 0.0, 0.0, true),
            SafeInsets { top: 12.0, right: 20.0, bottom: 12.0, left: 20.0 }
        );
        let iphone = SafeInsets::for_mobile(0.0, 47.0, 21.0, 47.0, true);
        assert_eq!(iphone, SafeInsets { top: 12.0, right: 48.0, bottom: 24.0, left: 48.0 });
        assert_eq!(iphone.offset_for(egui::Align2::LEFT_TOP), egui::vec2(48.0, 12.0));
        assert_eq!(iphone.offset_for(egui::Align2::RIGHT_BOTTOM), egui::vec2(-48.0, -24.0));
        assert_eq!(iphone.offset_for(egui::Align2::CENTER_BOTTOM), egui::vec2(0.0, -24.0));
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
