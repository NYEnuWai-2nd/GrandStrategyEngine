//! 画面全体・モーダルオーバーレイ: 国選択・終局画面・メニュー・確認ダイアログ。
//!
//! UI Rev3 (4 px グリッド・最小タップ 32 px・文字 12/14/16/20/32) に準拠: 純白背景 (`#FFFFFF`)・2 px `#111111` 外枠・鋭角 3×3 シャドウ・
//! 黒地反転見出し帯・機能色のみ (グレーやパステル塗りは使わない)。

use std::path::PathBuf;

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Sense, StrokeKind, Vec2};
use gsg_core::{Fixed, MatchOutcome, RealmId, World};

use super::brand;
use super::gfx;
use super::icons;
use super::loc::{self, Lang, LangPref};
use super::outcome::{self, EndReport};
use super::scenario_title::ScenarioTitle;
use super::theme;
use super::widgets::{self, ButtonStyle};
use super::{format_fixed1, format_percent1, realm_color, UiMode, UiScale};
use crate::audio::AudioSettings;
use crate::saves::SaveEntry;

/// Rev2 共通枠 (`#FFFFFF` + `2 px #111111` + `3×3` シャドウ) 付き中央・隅パネル。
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
        .anchor(anchor, offset + theme::safe_insets(ctx).offset_for(anchor))
        .show(ctx, |ui| {
            widgets::bw_panel_frame().show(ui, |ui| {
                // `width` は枠 (2 px × 2) を含む外寸。
                ui.set_width(width - 2.0 * theme::PANEL_BORDER_WIDTH);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                content(ui);
            });
        });
}

/// メニューの領域 ID (トーストなどが避けるために使う)。
pub fn menu_area_id() -> egui::Id {
    egui::Id::unique("gsg_menu")
}

/// 「決定」ポップアップの領域 ID。
pub fn decisions_popup_id() -> egui::Id {
    egui::Id::unique("gsg_decisions_popup")
}

/// ブロッキングなモーダルの領域 ID (背面のスクリムの上へ毎フレーム並べ直すために使う)。
pub fn event_modal_id() -> egui::Id {
    egui::Id::unique("gsg_event_modal")
}

pub fn end_screen_id() -> egui::Id {
    egui::Id::unique("gsg_end_screen")
}

pub fn share_modal_id() -> egui::Id {
    egui::Id::unique("gsg_share_modal")
}

pub fn confirm_id() -> egui::Id {
    egui::Id::unique("gsg_confirm")
}

/// 中央モーダルの幅: 画面幅 − 左右 16 px を上限に `max` まで。
fn modal_width(ctx: &egui::Context, max: f32) -> f32 {
    (ctx.content_rect().width() - 2.0 * theme::MODAL_SCREEN_PAD).clamp(200.0, max)
}

/// 見出し帯 (塗りと左の文字、高さ 32 px)。右端に `32×32` の閉じるボタンを置ける。
fn header(ui: &mut egui::Ui, fill: Color32, fg: Color32, title: &str, close: bool) -> bool {
    let rect = widgets::snap_rect(widgets::full_width_rect(ui, theme::WIN_HEAD_H));
    ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
    ui.painter().rect_stroke(rect, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
    widgets::paint_text_left(ui.painter(), rect, rect.left() + theme::SPACE_MD, title, &theme::large(), fg);
    let mut clicked = false;
    if close {
        let r = Rect::from_min_size(
            Pos2::new(rect.right() - theme::CLOSE_BTN, rect.top()),
            Vec2::splat(theme::CLOSE_BTN),
        );
        let resp = ui.interact(r, ui.scope_id().with("header_close"), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, theme::Icon::Close.name()));
        let (bg, icon) = if resp.hovered() { (theme::SURFACE_BG, theme::TEXT_PRIMARY) } else { (fill, fg) };
        ui.painter().rect_filled(r, CornerRadius::ZERO, bg);
        ui.painter().rect_stroke(r, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);
        theme::paint_icon(ui.painter(), r, theme::Icon::Close, icon);
        clicked = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(loc::t("common.close", "閉じる"))
            .clicked();
    }
    clicked
}

// ---------------------------------------------------------------------------
// 順位表 (国選択・終局画面で共用)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub realm: RealmId,
    pub name: String,
    pub color: Color32,
    pub land: u32,
    pub ratio: Fixed,
    pub stockpile: Fixed,
    pub units: usize,
}

pub fn standings(world: &World) -> Vec<Standing> {
    let counts = world.side_land_counts();
    let mut out: Vec<Standing> = world
        .realms
        .iter()
        .filter(|r| r.id.0 != 0 && r.parent.is_none())
        .map(|r| Standing {
            realm: r.id,
            name: loc::realm_name_of(r),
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

const COL_UNITS_W: f32 = 16.0 * theme::U;
const COL_LAND_W: f32 = 32.0 * theme::U;
const COL_RES_W: f32 = 20.0 * theme::U;
const COL_LAND_COMPACT_W: f32 = 18.0 * theme::U;
/// 旗 (24 px) + 隙間 (8 px) + 陣営名の最小幅。`844×390` (幅 400 px) では全列を残し、縦持ち等の狭幅でのみ列を畳む。
const MIN_NAME_AREA_W: f32 = 22.0 * theme::U;
/// 英語の列幅 (`Units` / `Held Pref.` / `Supplies`)。数字が収まる最小限にして、陣営名の幅を残す。
const EN_COL_UNITS_W: f32 = 10.0 * theme::U;
const EN_COL_LAND_W: f32 = 26.0 * theme::U;
const EN_COL_RES_W: f32 = 16.0 * theme::U;

/// 勢力表を縦スクロールに収める (狭い画面・勢力の多いシナリオでモーダルが画面からはみ出さないように)。
/// 見出し・ボタンなど表以外の分として、画面高から `MODAL_TABLE_RESERVE` を差し引いた高さまで使う。
fn scrolled_standings<R>(ui: &mut egui::Ui, reserve: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let safe = theme::safe_insets(ui.ctx());
    let screen_h = ui.ctx().content_rect().height() - safe.top - safe.bottom;
    let max_h = (screen_h - reserve).max(theme::MIN_TOUCH * 2.0);
    egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, add).inner
}

/// 国選択・終局モーダルで勢力表以外 (見出し・説明・ボタン・余白) が占める高さ。
const MODAL_TABLE_RESERVE: f32 = 48.0 * theme::U;

fn standings_table(
    ui: &mut egui::Ui,
    world: &World,
    rows: &[Standing],
    selected: Option<RealmId>,
    clickable: bool,
    click_row_h: f32,
) -> Option<RealmId> {
    let gfx = gfx::current(ui.ctx());
    // 英語は陣営名 (`Central Japan` など) が長いので、数字の列を詰めて名前の幅を取る (日本語の列幅は従来のまま)。
    let (col_units_w, col_land_w, col_res_w) = if loc::active_lang() == Lang::En {
        (EN_COL_UNITS_W, EN_COL_LAND_W, EN_COL_RES_W)
    } else {
        (COL_UNITS_W, COL_LAND_W, COL_RES_W)
    };
    let label_realm = loc::label_realm(world);
    let label_province = loc::label_province(world);
    let head = widgets::full_width_rect(ui, theme::STRIP_H);
    let inner_w = head.width() - 2.0 * theme::SPACE_MD;
    let show_resource = world.resources_enabled() && inner_w >= MIN_NAME_AREA_W + col_units_w + col_land_w + col_res_w;
    let show_units = inner_w >= MIN_NAME_AREA_W + col_units_w + col_land_w;
    let compact_land = inner_w < MIN_NAME_AREA_W + col_land_w;
    let land_w = if compact_land { COL_LAND_COMPACT_W } else { col_land_w };
    let cols_w = (if show_units { col_units_w } else { 0.0 }) + land_w + (if show_resource { col_res_w } else { 0.0 });
    let p = ui.painter();
    let mut right = head.right() - theme::SPACE_MD;
    let resource_label = loc::label_resource(world);
    let land_label = if compact_land {
        loc::t("nation.col.land_compact", "支配率")
    } else {
        loc::tf("nation.col.land", "支配{province}", &[("province", &label_province)])
    };
    let units_label = loc::t("nation.col.units", "ユニット");
    let heads: Vec<(&str, bool, f32)> = vec![
        (units_label.as_str(), show_units, col_units_w),
        (land_label.as_str(), true, land_w),
        (resource_label.as_str(), show_resource, col_res_w),
    ];
    for (text, on, width) in heads {
        if on {
            widgets::paint_text_right(p, head, right, text, &theme::small(), theme::TEXT_SECONDARY);
            right -= width;
        }
    }
    widgets::paint_text_left(p, head, head.left() + theme::SPACE_MD, &label_realm, &theme::small(), theme::TEXT_SECONDARY);
    let line = head.bottom() - 0.5;
    p.line_segment([Pos2::new(head.left(), line), Pos2::new(head.right(), line)], theme::CELL_STROKE);

    let mut clicked = None;
    let row_h = if clickable { click_row_h } else { theme::BAR_H };
    for (i, s) in rows.iter().enumerate() {
        let rect = widgets::full_width_rect(ui, row_h);
        let resp = clickable.then(|| {
            let r = ui.interact(rect, ui.scope_id().with(("standing", s.realm.0)), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &s.name));
            r
        });
        let is_sel = selected == Some(s.realm);
        let hovered = resp.as_ref().is_some_and(|r| r.hovered());
        let (fill, fg) = if is_sel {
            (theme::HEADER_BG, theme::HEADER_FG)
        } else {
            (theme::SURFACE_BG, theme::TEXT_PRIMARY)
        };
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::ZERO, fill);
        if hovered && !is_sel {
            p.rect_stroke(rect, CornerRadius::ZERO, theme::PANEL_STROKE, StrokeKind::Inside);
        }
        if i + 1 < rows.len() {
            let y = rect.bottom() - 0.5;
            p.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], theme::DIVIDER_STROKE);
        }
        let mut x = rect.left() + theme::SPACE_MD;
        let flag_r = Rect::from_center_size(Pos2::new(x + 12.0, rect.center().y), Vec2::new(24.0, 16.0));
        let flag = world.realm(s.realm).and_then(|r| gfx.flag(&r.tag));
        widgets::paint_realm_flag_tex(p, flag_r, s.color, s.realm.0, flag);
        x = flag_r.right() + theme::SPACE_SM;
        let name_max_w = (rect.right() - theme::SPACE_MD - cols_w - theme::SPACE_XS - x).max(16.0);
        let galley = widgets::layout_truncated(p, &s.name, &theme::body(), fg, name_max_w);
        p.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - galley.size().y / 2.0)), galley, fg);
        let mut right = rect.right() - theme::SPACE_MD;
        if show_units {
            widgets::paint_text_right(p, rect, right, &s.units.to_string(), &theme::mono(), fg);
            right -= col_units_w;
        }
        let land = if compact_land {
            format_percent1(s.ratio)
        } else {
            format!("{} ({})", s.land, format_percent1(s.ratio))
        };
        widgets::paint_text_right(p, rect, right, &land, &theme::mono(), fg);
        right -= land_w;
        if show_resource {
            widgets::paint_text_right(p, rect, right, &format_fixed1(s.stockpile), &theme::mono(), fg);
        }
        if let Some(r) = resp {
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked = Some(s.realm);
            }
        }
    }
    clicked
}

/// Web 版で切り替え可能な同梱シナリオ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebScenario {
    /// `assets/japan_regions` (8 陣営・57 県。Web の既定)。
    JapanRegions,
    /// `assets/prototype` (既存の 4 陣営。「シンプルモード」)。
    Simple,
    /// `assets/examples/fictional_continent`。
    Fictional,
}

impl WebScenario {
    /// 画面に並べる順。
    pub const ALL: [WebScenario; 3] = [WebScenario::JapanRegions, WebScenario::Simple, WebScenario::Fictional];

    /// アセットのフォルダ (リポジトリ・Web の配信元の直下からの相対パス)。
    pub fn assets_path(self) -> &'static str {
        match self {
            WebScenario::JapanRegions => "assets/japan_regions",
            WebScenario::Simple => "assets/prototype",
            WebScenario::Fictional => "assets/examples/fictional_continent",
        }
    }

    /// URL ハッシュに置くシナリオの語。
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn hash_token(self) -> &'static str {
        match self {
            WebScenario::JapanRegions => "regions",
            WebScenario::Simple => "simple",
            WebScenario::Fictional => "fictional",
        }
    }
}

/// シナリオの切替欄 (Web 版だけ) に出すもの。
#[derive(Clone, Copy)]
pub struct WebScenarios<'a> {
    pub current: WebScenario,
    /// [`WebScenario::ALL`] の順の名前。
    pub titles: &'a [ScenarioTitle; 3],
}

/// URL ハッシュをコンマ区切りの語に分ける (先頭の `#` を除き、前後の空白を落として小文字にする。空の語は捨てる)。
/// `fictional` のような語の一部に `en` が入っていても言語指定とは取り違えないよう、語の完全一致で見る。
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn hash_tokens(hash: &str) -> Vec<String> {
    hash.trim()
        .trim_start_matches('#')
        .split(',')
        .map(|t| t.trim().to_ascii_lowercase())
        .filter(|t| !t.is_empty())
        .collect()
}

/// URL ハッシュの言語指定 (語が `en` / `ja` のどちらか。両方あれば先に書いた方。`index.html` の判定と同じ)。
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn hash_lang(hash: &str) -> Option<Lang> {
    hash_tokens(hash).iter().find_map(|t| match t.as_str() {
        "en" => Some(Lang::En),
        "ja" => Some(Lang::Ja),
        _ => None,
    })
}

/// URL ハッシュから言語トークン (`en` / `ja` の完全一致) だけを外す。
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn strip_hash_lang(hash: &str) -> String {
    hash_tokens(hash)
        .into_iter()
        .filter(|t| t != "en" && t != "ja")
        .collect::<Vec<_>>()
        .join(",")
}

/// Web 版の URL ハッシュを切り替える（`dev` / `webgl` フラグと `en` / `ja` の言語指定は保持する）。
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub fn build_web_scenario_hash(current_hash: &str, target: WebScenario) -> String {
    let tokens = hash_tokens(current_hash);
    let mut parts = vec![target.hash_token()];
    if tokens.iter().any(|t| t == "dev") {
        parts.push("dev");
    }
    if tokens.iter().any(|t| t == "webgl") {
        parts.push("webgl");
    }
    if let Some(lang) = hash_lang(current_hash) {
        parts.push(lang.code());
    }
    parts.join(",")
}

// ---------------------------------------------------------------------------
// 国選択
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NationAction {
    Choose(RealmId),
    Start(RealmId),
    Spectate,
    SwitchScenario(WebScenario),
    ToggleFullscreen,
    SetLang(LangPref),
}

/// 起動ランチャー (陣営選択) の左パネルの幅。地図を右に残すため、画面幅の 62% までに収める。
pub fn launcher_width(screen: Vec2) -> f32 {
    let base = if theme::is_compact(screen) { theme::LAUNCHER_W_COMPACT } else { theme::LAUNCHER_W };
    // 下限 200 px は、画面の外へはみ出さない範囲でだけ守る (とても狭い画面では画面幅に合わせる)。
    let w = base.min((screen.x * 0.62).floor()).max(200.0).min(screen.x - 2.0 * theme::MODAL_SCREEN_PAD);
    (w / theme::U).floor() * theme::U
}

/// 陣営選択のあいだ、地図が左に空ける幅 (パネル + 左右の余白)。地図はこの右側の領域に全体が収まる。
pub fn launcher_inset(screen: Vec2) -> f32 {
    launcher_width(screen) + 2.0 * theme::MODAL_SCREEN_PAD
}

/// 起動ランチャーに添えるシナリオの情報。
pub struct LauncherInfo<'a> {
    pub title: &'a ScenarioTitle,
    /// 現在の表示言語 (右上 JA/EN トグルの選択表示に使う)。
    pub lang: Lang,
}

/// ブランド帯: 純白の地に左から六角形マークのみ、右にシナリオ名 (と「手軽 v1.0」) と勝利条件 (シナリオのルールから)。
/// 右上の半段に 1 タップの一体型 `[日本語|EN]` セグメントトグルを置き、押されたら `Some(LangPref)` を返す。
/// 左端のオレンジ色等の縦装飾バーは付けない (UI ブラックリスト)。
fn launcher_band(ui: &mut egui::Ui, world: &World, info: &LauncherInfo<'_>, compact: bool) -> Option<LangPref> {
    let band_h = if compact { theme::LAUNCHER_BAND_H_COMPACT } else { theme::LAUNCHER_BAND_H };
    let logo_h = if compact { theme::LAUNCHER_LOGO_H_COMPACT } else { theme::LAUNCHER_LOGO_H };
    let band = widgets::full_width_rect(ui, band_h);
    let max_right = band.right() - theme::SPACE_MD;
    let btn_h = if compact { 6.0 * theme::U } else { 7.0 * theme::U };
    let ja_w = 14.0 * theme::U;
    let en_w = 10.0 * theme::U;
    let toggle_w = ja_w + en_w; // gap = 0px (一体型セグメント)
    let top_y = widgets::snap(band.top() + (band.height() * 0.5 - btn_h) * 0.5).max(band.top() + 2.0);
    let toggle_r = widgets::snap_rect(Rect::from_min_size(
        Pos2::new(max_right - toggle_w, top_y),
        Vec2::new(toggle_w, btn_h),
    ));
    let split_x = widgets::snap(toggle_r.left() + ja_w);
    let ja_r = Rect::from_min_max(toggle_r.min, Pos2::new(split_x, toggle_r.bottom()));
    let en_r = Rect::from_min_max(Pos2::new(split_x, toggle_r.top()), toggle_r.max);

    let mut text_x = band.left() + theme::SPACE_MD;
    let brand_tex = brand::textures(ui.ctx());
    if brand_tex.is_some() {
        text_x += logo_h + theme::SPACE_MD;
    }
    let toggle_shown = toggle_r.left() > text_x + 12.0 * theme::U;
    let top_max_right = if toggle_shown { toggle_r.left() - theme::SPACE_SM } else { max_right };

    {
        let p = ui.painter();
        p.rect_filled(band, CornerRadius::ZERO, theme::BRAND_PAPER);
        widgets::paint_edges(p, band, [false, false, true, false], theme::BORDER);
        if let Some(tex) = brand_tex {
            let r = Rect::from_min_size(
                Pos2::new(band.left() + theme::SPACE_MD, band.center().y - logo_h / 2.0),
                Vec2::splat(logo_h),
            );
            brand::paint_mark(p, &tex, r);
        }
        let top = Rect::from_min_max(band.min, Pos2::new(band.right(), band.center().y));
        let bottom = Rect::from_min_max(Pos2::new(band.left(), band.center().y), band.max);
        // パネルの外や右上の言語切替へはみ出さないよう、入りきらない文字は末尾を「…」で省く。
        let left_truncated = |rect: Rect, x: f32, right_limit: f32, text: &str, font: &egui::FontId, color: Color32| -> f32 {
            let galley = widgets::layout_truncated(p, text, font, color, (right_limit - x).max(0.0));
            let w = galley.size().x;
            let h = galley.size().y;
            p.galley(widgets::snap_pos(Pos2::new(x, rect.center().y - h / 2.0)), galley, color);
            w
        };
        // 幅が足りなければ短い名前を使い、それでも入らなければ名前の末尾を「…」で省く。区分とバージョンは残す。
        let title_row = top.translate(Vec2::new(0.0, theme::SPACE_XS));
        let badge = info.title.badge();
        let badge_w = badge.as_ref().map_or(0.0, |b| {
            theme::SPACE_SM + widgets::layout(p, b, &theme::small(), theme::TEXT_SECONDARY).size().x
        });
        let name_right = top_max_right - badge_w;
        let full_w = widgets::layout(p, &info.title.name, &theme::large(), theme::TEXT_PRIMARY).size().x;
        let name = if text_x + full_w <= name_right { &info.title.name } else { &info.title.short_name };
        let name_w = left_truncated(title_row, text_x, name_right, name, &theme::large(), theme::TEXT_PRIMARY);
        if let Some(badge) = badge {
            left_truncated(title_row, text_x + name_w + theme::SPACE_SM, top_max_right, &badge, &theme::small(), theme::TEXT_SECONDARY);
        }
        let w = left_truncated(bottom, text_x, max_right, &loc::t("nation.victory", "勝利条件"), &theme::small(), theme::TEXT_SECONDARY);
        left_truncated(
            bottom,
            text_x + w + theme::SPACE_SM,
            max_right,
            &outcome::victory_condition(world),
            &theme::small(),
            theme::TEXT_PRIMARY,
        );
    }

    let mut picked = None;
    if toggle_shown {
        let ja_resp = ui.interact(ja_r, ui.scope_id().with("nation_lang_ja"), Sense::click());
        ja_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "日本語"));
        let en_resp = ui.interact(en_r, ui.scope_id().with("nation_lang_en"), Sense::click());
        en_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "EN"));

        {
            let p = ui.painter();
            for (r, active, resp, label) in [
                (ja_r, info.lang == Lang::Ja, &ja_resp, "日本語"),
                (en_r, info.lang == Lang::En, &en_resp, "EN"),
            ] {
                let (fill, fg) = if active {
                    (theme::HEADER_BG, theme::HEADER_FG)
                } else if resp.hovered() || resp.is_pointer_button_down_on() {
                    (theme::SURFACE_BG, theme::TEXT_PRIMARY)
                } else {
                    (theme::SURFACE_SUNK, theme::TEXT_SECONDARY)
                };
                p.rect_filled(r, CornerRadius::ZERO, fill);
                widgets::paint_text_center(p, r, label, &theme::body(), fg);
            }
            p.line_segment(
                [Pos2::new(split_x - 0.5, toggle_r.top()), Pos2::new(split_x - 0.5, toggle_r.bottom())],
                theme::DIVIDER_STROKE,
            );
            let outer_stroke = if ja_resp.hovered() || en_resp.hovered() {
                theme::PANEL_STROKE
            } else {
                theme::BTN_STROKE
            };
            p.rect_stroke(toggle_r, CornerRadius::ZERO, outer_stroke, StrokeKind::Inside);
        }

        if ja_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            picked = Some(LangPref::Ja);
        }
        if en_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            picked = Some(LangPref::En);
        }
    }
    picked
}

/// 陣営選択のシナリオ切替 3 ボタンの幅 (左から順)。`avail` はボタン 3 つと間 2 つに使える幅。
/// 文字の幅に左右 16 px の余白を足した幅で並べ、入らなければ余白を 8 px に詰め、それでも入らない狭い画面だけ 3 等分にする。
fn scenario_button_widths(avail: f32, text_w: [f32; 3]) -> [f32; 3] {
    let gaps = 2.0 * theme::SPACE_XS;
    let fit = |pad: f32| text_w.map(|w| widgets::ceil4(w + 2.0 * pad));
    let total = |ws: [f32; 3]| ws.iter().sum::<f32>() + gaps;
    // 余裕があれば 3 つとも同じ幅 (最小 28 単位) にそろえる。
    let widest = fit(theme::SPACE_MD).into_iter().fold(24.0 * theme::U, f32::max);
    if widest * 3.0 + gaps <= avail {
        return [widest; 3];
    }
    for pad in [theme::SPACE_MD, theme::SPACE_SM] {
        let ws = fit(pad);
        if total(ws) <= avail {
            return ws;
        }
    }
    let each = ((avail - gaps) / 3.0).floor().max(16.0);
    [each; 3]
}

/// 陣営選択のランチャー。地図を隠さないよう左に寄せ、上部にブランド・シナリオ名・勝利条件を出す。
pub fn nation_select(
    ctx: &egui::Context,
    world: &World,
    choice: Option<RealmId>,
    mode: UiMode,
    web_scenario: Option<WebScenarios<'_>>,
    web_fullscreen: bool,
    info: &LauncherInfo<'_>,
) -> Vec<NationAction> {
    let mut actions = Vec::new();
    let rows = standings(world);
    let screen = ctx.content_rect().size();
    let compact = theme::is_compact(screen);
    let width = launcher_width(screen);
    let band_h = if compact { theme::LAUNCHER_BAND_H_COMPACT } else { theme::LAUNCHER_BAND_H };
    let row_h = if compact { theme::MIN_TOUCH } else { theme::NATION_ROW_H };
    let scen_h = if web_scenario.is_some() { theme::SCENARIO_BTN_H + 2.0 * theme::SPACE_XS } else { 0.0 };
    let foot_h = theme::NATION_START_H + 2.0 * theme::SPACE_SM;
    // 表以外 (ブランド帯・見出し・シナリオ切替・開始ボタン・外枠と上下の余白) が占める高さ。
    let reserve = band_h + theme::WIN_HEAD_H + scen_h + foot_h + 2.0 * theme::PANEL_BORDER_WIDTH + 2.0 * theme::MODAL_SCREEN_PAD;
    panel(
        ctx,
        "gsg_nation_select",
        egui::Order::Foreground,
        egui::Align2::LEFT_CENTER,
        Vec2::new(theme::MODAL_SCREEN_PAD, 0.0),
        width,
        |ui| {
            if let Some(pref) = launcher_band(ui, world, info, compact) {
                actions.push(NationAction::SetLang(pref));
            }
            let head = widgets::snap_rect(widgets::full_width_rect(ui, theme::WIN_HEAD_H));
            ui.painter().rect_filled(head, CornerRadius::ZERO, theme::HEADER_BG);
            widgets::paint_text_left(ui.painter(), head, head.left() + theme::SPACE_MD, &loc::t("nation.title", "陣営を選択"), &theme::large(), theme::HEADER_FG);
            if head.width() >= 80.0 * theme::U {
                widgets::paint_text_right(
                    ui.painter(),
                    head,
                    head.right() - theme::SPACE_MD,
                    &loc::t("nation.ai_note", "ほかの陣営は AI が担当"),
                    &theme::small(),
                    theme::HEADER_MUTED,
                );
            }
            if let Some(web) = web_scenario {
                let bar = widgets::full_width_rect(ui, scen_h);
                ui.painter().rect_filled(bar, CornerRadius::ZERO, theme::SURFACE_BG);
                widgets::paint_edges(ui.painter(), bar, [false, false, true, false], theme::BORDER);
                let scen_label = loc::t("nation.scenario", "シナリオ");
                widgets::paint_text_left(
                    ui.painter(),
                    bar,
                    bar.left() + theme::SPACE_MD,
                    &scen_label,
                    &theme::small(),
                    theme::TEXT_SECONDARY,
                );
                let label_w = ui
                    .painter()
                    .layout_no_wrap(scen_label, theme::small(), theme::TEXT_SECONDARY)
                    .size()
                    .x;
                // 1 行目に短い名前、2 行目にバージョン。幅は長い方の行に合わせる。
                let text_w = web.titles.each_ref().map(|title| {
                    let width = |text: String, font| ui.painter().layout_no_wrap(text, font, theme::TEXT_PRIMARY).size().x;
                    let name_w = width(title.short_name.clone(), theme::body());
                    title.version_text().map_or(name_w, |v| name_w.max(width(v, theme::small())))
                });
                let inner = bar.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_XS));
                let avail = (inner.width() - label_w - theme::SPACE_SM).max(48.0);
                let widths = scenario_button_widths(avail, text_w);
                let mut right = inner.right();
                for ((target, title), w) in WebScenario::ALL.into_iter().zip(web.titles).zip(widths).rev() {
                    let r = Rect::from_min_size(Pos2::new(right - w, inner.top()), egui::vec2(w, inner.height()));
                    right = r.left() - theme::SPACE_XS;
                    let style = if web.current == target { ButtonStyle::PRIMARY } else { ButtonStyle::NORMAL };
                    let id = ("nation_scen", target.hash_token());
                    let resp = match title.version_text() {
                        Some(version) => widgets::button_two_line(ui, r, id, &title.short_name, &version, style),
                        None => widgets::button(ui, r, id, &title.short_name, style),
                    };
                    if resp.clicked() && web.current != target {
                        actions.push(NationAction::SwitchScenario(target));
                    }
                }
            }
            if rows.is_empty() {
                let r = widgets::full_width_rect(ui, theme::BAR_H);
                widgets::paint_text_left(ui.painter(), r, r.left() + theme::SPACE_MD, &loc::t("nation.none", "選べる陣営がありません"), &theme::body(), theme::TEXT_SECONDARY);
            }
            if let Some(r) = scrolled_standings(ui, reserve, |ui| standings_table(ui, world, &rows, choice, true, row_h)) {
                actions.push(NationAction::Choose(r));
            }
            let foot = widgets::full_width_rect(ui, foot_h);
            ui.painter().rect_filled(foot, CornerRadius::ZERO, theme::SURFACE_BG);
            widgets::paint_edges(ui.painter(), foot, [true, false, false, false], theme::BORDER);
            let inner = foot.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_SM));
            let base_start_w = (40.0 * theme::U).min(inner.width());
            let sec_base_w = if mode.is_developer() {
                Some(("nation_spectate", loc::t("menu.spectate", "観戦 (全陣営 AI)"), 36.0 * theme::U))
            } else if web_scenario.is_some() {
                Some((
                    "nation_fullscreen",
                    if web_fullscreen {
                        loc::t("nation.fullscreen_exit", "全画面を終了")
                    } else {
                        loc::t("nation.fullscreen", "全画面表示")
                    },
                    32.0 * theme::U,
                ))
            } else {
                None
            };
            let (start_w, sec_w) = match sec_base_w {
                Some((_, _, sw)) if base_start_w + sw + theme::SPACE_SM > inner.width() => {
                    let avail = (inner.width() - theme::SPACE_SM).max(0.0);
                    let w2 = (avail * 0.44).floor();
                    (avail - w2, Some(w2))
                }
                Some((_, _, sw)) => (base_start_w, Some(sw)),
                None => (base_start_w, None),
            };
            let label = match choice.and_then(|c| world.realm(c)) {
                Some(r) => loc::tf("nation.start_as", "{realm}で開始", &[("realm", &loc::realm_name_of(r))]),
                None => loc::t("nation.start", "開始"),
            };
            let style = if choice.is_some() { ButtonStyle::PRIMARY } else { ButtonStyle::SUBTLE };
            let start = Rect::from_min_size(Pos2::new(inner.right() - start_w, inner.top()), egui::vec2(start_w, inner.height()));
            if widgets::button(ui, start, "nation_start", &label, style).clicked() {
                if let Some(c) = choice {
                    actions.push(NationAction::Start(c));
                }
            }
            if let (Some((id, text, _)), Some(sw)) = (sec_base_w, sec_w) {
                let r = Rect::from_min_size(inner.min, egui::vec2(sw, inner.height()));
                if widgets::button(ui, r, id, &text, ButtonStyle::NORMAL).clicked() {
                    actions.push(if id == "nation_spectate" {
                        NationAction::Spectate
                    } else {
                        NationAction::ToggleFullscreen
                    });
                }
            }
        },
    );
    actions
}

// ---------------------------------------------------------------------------
// 終局画面
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndAction {
    Restart,
    Continue,
    Share,
}

fn render_end_modal(ctx: &egui::Context, world: &World, report: &EndReport) -> Vec<EndAction> {
    let mut actions = Vec::new();
    let (fill, fg) = report.colors();
    let (headline, subtitle) = (report.headline.as_str(), report.subtitle.as_str());
    let rows = standings(world);
    panel(
        ctx,
        "gsg_end_screen",
        egui::Order::Foreground,
        egui::Align2::CENTER_CENTER,
        Vec2::ZERO,
        modal_width(ctx, theme::MODAL_W),
        |ui| {
            // 見出しと 1 行説明が 1 行に収まるときは右端に並べ、狭い画面では説明を見出しの下の段に移す。
            let head_w = ui.painter().layout_no_wrap(headline.to_owned(), theme::display(), fg).size().x;
            let sub_w = ui.painter().layout_no_wrap(subtitle.to_owned(), theme::small(), fg).size().x;
            let stacked = head_w + sub_w + 3.0 * theme::SPACE_MD > ui.available_width();
            let rect = widgets::full_width_rect(ui, if stacked { 18.0 * theme::U } else { 2.0 * theme::BAR_H });
            ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
            if stacked {
                let head = Rect::from_min_size(rect.min, egui::vec2(rect.width(), 12.0 * theme::U));
                let sub = Rect::from_min_max(Pos2::new(rect.left(), head.bottom()), rect.max);
                widgets::paint_text_left(ui.painter(), head, rect.left() + theme::SPACE_MD, headline, &theme::display(), fg);
                widgets::paint_text_left(ui.painter(), sub, rect.left() + theme::SPACE_MD, subtitle, &theme::small(), fg);
            } else {
                widgets::paint_text_left(ui.painter(), rect, rect.left() + theme::SPACE_MD, headline, &theme::display(), fg);
                widgets::paint_text_right(ui.painter(), rect, rect.right() - theme::SPACE_MD, subtitle, &theme::small(), fg);
            }
            let info = widgets::full_width_rect(ui, theme::BAR_H);
            ui.painter().rect_filled(info, CornerRadius::ZERO, theme::SURFACE_BG);
            widgets::paint_edges(ui.painter(), info, [false, false, true, false], theme::BORDER);
            widgets::paint_text_left(ui.painter(), info, info.left() + theme::SPACE_MD, &loc::t("end.result", "結果"), &theme::small(), theme::TEXT_SECONDARY);
            widgets::paint_text_right(ui.painter(), info, info.right() - theme::SPACE_MD, &report.result_label, &theme::mono(), theme::TEXT_PRIMARY);
            scrolled_standings(ui, MODAL_TABLE_RESERVE, |ui| standings_table(ui, world, &rows, None, false, theme::BAR_H));
            let inner_w = ui.available_width() - 2.0 * theme::SPACE_MD;
            let (restart_w, cont_w) = (40.0 * theme::U, 32.0 * theme::U);
            let share_space = inner_w - restart_w - cont_w - 2.0 * theme::SPACE_SM;
            let inline_share = share_space >= 22.0 * theme::U;
            if !inline_share {
                let row = widgets::full_width_rect(ui, theme::MODAL_BTN_H + theme::SPACE_SM);
                ui.painter().rect_filled(row, CornerRadius::ZERO, theme::SURFACE_BG);
                widgets::paint_edges(ui.painter(), row, [true, false, false, false], theme::BORDER);
                let b = row.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_XS));
                if widgets::button(ui, b, "end_share", &loc::t("end.share", "結果を共有"), ButtonStyle::NORMAL)
                    .on_hover_text(loc::t("end.share.hint", "戦果カードの確認・X 投稿・画像保存を開きます"))
                    .clicked()
                {
                    actions.push(EndAction::Share);
                }
            }
            let foot = widgets::full_width_rect(ui, theme::MODAL_BTN_H + 2.0 * theme::SPACE_SM);
            ui.painter().rect_filled(foot, CornerRadius::ZERO, theme::SURFACE_BG);
            widgets::paint_edges(ui.painter(), foot, [true, false, false, false], theme::BORDER);
            let inner = foot.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_SM));
            // Rev3: 左 = 通常 (最初からやり直す → 確認ダイアログ) / 右 = 主操作 (観戦を続ける)。
            let restart = Rect::from_min_size(inner.min, egui::vec2(restart_w, inner.height()));
            let cont = Rect::from_min_size(
                Pos2::new(inner.right() - cont_w, inner.top()),
                egui::vec2(cont_w, inner.height()),
            );
            if widgets::button(ui, restart, "end_restart", &loc::t("menu.restart", "最初からやり直す"), ButtonStyle::NORMAL).clicked() {
                actions.push(EndAction::Restart);
            }
            if inline_share {
                let share_r = Rect::from_center_size(
                    Pos2::new((restart.right() + cont.left()) * 0.5, inner.center().y),
                    egui::vec2(share_space, inner.height()),
                );
                if widgets::button(ui, share_r, "end_share", &loc::t("end.share", "結果を共有"), ButtonStyle::NORMAL)
                    .on_hover_text(loc::t("end.share.hint", "戦果カードの確認・X 投稿・画像保存を開きます"))
                    .clicked()
                {
                    actions.push(EndAction::Share);
                }
            }
            if widgets::button(ui, cont, "end_continue", &loc::t("end.continue", "観戦を続ける"), ButtonStyle::PRIMARY).clicked() {
                actions.push(EndAction::Continue);
            }
        },
    );
    actions
}

pub fn end_screen(
    ctx: &egui::Context,
    world: &World,
    outcome: &MatchOutcome,
    player: Option<RealmId>,
    territory: &str,
) -> Vec<EndAction> {
    render_end_modal(ctx, world, &outcome::classify(world, Some(outcome), player, territory))
}

/// 決着前に操作中の陣営が脱落したときの画面 (見出しは「滅亡」)。
pub fn defeat_screen(ctx: &egui::Context, world: &World, player: Option<RealmId>, territory: &str) -> Vec<EndAction> {
    render_end_modal(ctx, world, &outcome::classify(world, None, player, territory))
}

// ---------------------------------------------------------------------------
// メニュー
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    QuickSave,
    QuickLoad,
    SaveNew,
    LoadFile(PathBuf),
    Restart,
    /// 「ゲームを終了」(確認ダイアログを経由する)。
    Quit,
    SetUiScale(UiScale),
    /// 表示言語の選び方 (自動 / 日本語 / English)。
    SetLang(LangPref),
    ToggleAutoPause,
    /// 効果音のオン / オフ。
    ToggleSfx,
    /// 効果音の音量 (%。`audio::VOLUME_STEPS` のどれか)。
    SetSfxVolume(u8),
    /// 開発者モード中だけ表示する「開発者モードを終了」。
    ToggleDevMode,
    Close,
    Spectate,
    PlayAs(RealmId),
    SwitchScenario(WebScenario),
    ToggleFullscreen,
    /// M5c: 「操作ガイド」(メニューを閉じて初回操作ガイドの 1 枚目を開く)。
    OpenGuide,
}

pub struct MenuCtx<'a> {
    pub world: &'a World,
    pub mode: UiMode,
    pub player: Option<RealmId>,
    pub saves: &'a [SaveEntry],
    pub has_quicksave: bool,
    pub ui_scale: UiScale,
    /// 表示言語の選び方 (メニュー「言語」)。
    pub lang_pref: LangPref,
    pub auto_pause: bool,
    /// 効果音の設定 (オン / オフと音量 %)。
    pub sfx: AudioSettings,
    pub top_offset: f32,
    pub web_scenario: Option<WebScenarios<'a>>,
    pub web_fullscreen: bool,
}

fn menu_row(ui: &mut egui::Ui, key: &str, label: &str, hint: &str, enabled: bool, selected: bool) -> bool {
    let rect = widgets::full_width_rect(ui, theme::MENU_ROW_H);
    let resp = ui.interact(rect, ui.scope_id().with(key), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let (fill, fg, sub) = if selected {
        (theme::HEADER_BG, theme::HEADER_FG, theme::HEADER_FG)
    } else {
        (theme::SURFACE_BG, if enabled { theme::TEXT_PRIMARY } else { theme::TEXT_SECONDARY }, theme::TEXT_SECONDARY)
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::ZERO, fill);
    if enabled && resp.hovered() && !selected {
        p.rect_stroke(rect, CornerRadius::ZERO, theme::PANEL_STROKE, StrokeKind::Inside);
    }
    let y = rect.bottom() - 0.5;
    p.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], theme::DIVIDER_STROKE);
    widgets::paint_text_left(p, rect, rect.left() + theme::SPACE_MD, label, &theme::body(), fg);
    if !hint.is_empty() {
        widgets::paint_text_right(p, rect, rect.right() - theme::SPACE_MD, hint, &theme::small(), sub);
    }
    enabled && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn menu_section(ui: &mut egui::Ui, title: &str) {
    let rect = widgets::full_width_rect(ui, theme::MENU_SECTION_H);
    ui.painter().rect_filled(rect, CornerRadius::ZERO, theme::HEADER_BG);
    widgets::paint_edges(ui.painter(), rect, [false, false, true, false], theme::BORDER);
    widgets::paint_text_left(ui.painter(), rect, rect.left() + theme::SPACE_MD, title, &theme::small(), theme::HEADER_FG);
}

fn menu_note(ui: &mut egui::Ui, text: &str) {
    let r = widgets::full_width_rect(ui, theme::MENU_SECTION_H);
    widgets::paint_text_left(ui.painter(), r, r.left() + theme::SPACE_MD, text, &theme::small(), theme::TEXT_SECONDARY);
}

/// UI 倍率の 3 択セグメント (高さ 32 px)。
fn ui_scale_segment(ui: &mut egui::Ui, current: UiScale) -> Option<UiScale> {
    let row = widgets::full_width_rect(ui, theme::MIN_TOUCH + 2.0 * theme::SPACE_XS);
    let inner = row.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_XS));
    let gap = theme::SPACE_XS;
    let w = widgets::snap((inner.width() - 2.0 * gap) / 3.0);
    let mut picked = None;
    for (i, s) in UiScale::ALL.into_iter().enumerate() {
        let x = inner.left() + i as f32 * (w + gap);
        let r = Rect::from_min_size(Pos2::new(x, inner.top()), egui::vec2(w, inner.height()));
        let style = if s == current { ButtonStyle::PRIMARY } else { ButtonStyle::NORMAL };
        if widgets::button(ui, r, ("ui_scale", i), s.label(), style).clicked() {
            picked = Some(s);
        }
    }
    picked
}

/// 表示言語の 3 択セグメント (高さ 32 px)。「日本語」「English」は、いまの表示言語に関わらず見つけられるよう自国語の表記のまま。
fn lang_segment(ui: &mut egui::Ui, current: LangPref) -> Option<LangPref> {
    let row = widgets::full_width_rect(ui, theme::MIN_TOUCH + 2.0 * theme::SPACE_XS);
    let inner = row.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_XS));
    let gap = theme::SPACE_XS;
    let w = widgets::snap((inner.width() - 2.0 * gap) / 3.0);
    let mut picked = None;
    for (i, pref) in LangPref::ALL.into_iter().enumerate() {
        let x = inner.left() + i as f32 * (w + gap);
        let r = Rect::from_min_size(Pos2::new(x, inner.top()), egui::vec2(w, inner.height()));
        let style = if pref == current { ButtonStyle::PRIMARY } else { ButtonStyle::NORMAL };
        let label = match pref {
            LangPref::Auto => loc::t("menu.lang.auto", "自動"),
            LangPref::Ja => "日本語".to_string(),
            LangPref::En => "English".to_string(),
        };
        if widgets::button(ui, r, ("lang_pref", i), &label, style).clicked() {
            picked = Some(pref);
        }
    }
    picked
}

/// 効果音の音量の 5 択セグメント (高さ 32 px。選べる値は `audio::VOLUME_STEPS`)。
fn volume_segment(ui: &mut egui::Ui, current: u8) -> Option<u8> {
    let steps = crate::audio::VOLUME_STEPS;
    let row = widgets::full_width_rect(ui, theme::MIN_TOUCH + 2.0 * theme::SPACE_XS);
    let inner = row.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_XS));
    let gap = theme::SPACE_XS;
    let n = steps.len() as f32;
    let w = widgets::snap((inner.width() - (n - 1.0) * gap) / n);
    let mut picked = None;
    for (i, v) in steps.into_iter().enumerate() {
        let x = inner.left() + i as f32 * (w + gap);
        let r = Rect::from_min_size(Pos2::new(x, inner.top()), egui::vec2(w, inner.height()));
        let style = if v == current { ButtonStyle::PRIMARY } else { ButtonStyle::NORMAL };
        if widgets::button(ui, r, ("sfx_volume", i), &format!("{v}%"), style).clicked() {
            picked = Some(v);
        }
    }
    picked
}

pub const MENU_SAVE_ROWS: usize = 5;

pub fn menu(ctx: &egui::Context, c: &MenuCtx<'_>) -> Vec<MenuAction> {
    let mut actions = Vec::new();
    let screen = ctx.content_rect().size();
    let safe = theme::safe_insets(ctx);
    let width = (screen.x - safe.left - safe.right - 2.0 * theme::MODAL_SCREEN_PAD).clamp(200.0, theme::MENU_W);
    // 圧縮レイアウトでは右下のマップモード帯に重ならないよう、その高さぶん下端を空ける。
    let bottom_reserve = if theme::is_compact(screen) { theme::MM_TILE_H + 2.0 * theme::U + 4.0 } else { 0.0 };
    let max_h =
        (screen.y - safe.top - safe.bottom - c.top_offset - theme::MODAL_SCREEN_PAD - theme::WIN_HEAD_H - 8.0 - bottom_reserve).max(96.0);
    panel(
        ctx,
        "gsg_menu",
        egui::Order::Foreground,
        egui::Align2::RIGHT_TOP,
        egui::vec2(0.0, c.top_offset),
        width,
        |ui| {
            // Area は前フレームの大きさを引き継ぐので、窓を広げ直したときに残りの高さも明示して伸ばす (見出しの前で指定)。
            ui.set_max_height(max_h + theme::WIN_HEAD_H);
            if header(ui, theme::HEADER_BG, theme::HEADER_FG, &loc::t("menu.title", "メニュー"), true) {
                actions.push(MenuAction::Close);
            }
            egui::ScrollArea::vertical()
                .max_height(max_h)
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                menu_section(ui, &loc::t("menu.section.save", "セーブ・ロード"));
                let quick_hint =
                    if c.web_scenario.is_some() { loc::t("menu.quick_save.web_hint", "メニュー操作") } else { "F5".to_string() };
                if menu_row(ui, "quick_save", &loc::t("menu.quick_save", "クイックセーブ"), &quick_hint, true, false) {
                    actions.push(MenuAction::QuickSave);
                }
                if c.web_scenario.is_some() {
                    menu_note(ui, &loc::t("menu.note.f5", "※F5はブラウザ更新のためここから保存"));
                }
                if c.has_quicksave {
                    if menu_row(ui, "quick_load", &loc::t("menu.quick_load", "クイックロード"), "F9", true, false) {
                        actions.push(MenuAction::QuickLoad);
                    }
                } else {
                    menu_note(ui, &loc::t("menu.note.no_quicksave", "クイックセーブなし"));
                }
                if menu_row(ui, "save_new", &loc::t("menu.save_new", "新しいセーブを作る"), "", true, false) {
                    actions.push(MenuAction::SaveNew);
                }
                if c.saves.is_empty() {
                    menu_note(ui, &loc::t("menu.note.no_saves", "セーブはまだありません"));
                }
                let load_hint = loc::t("menu.load", "ロード");
                for (i, s) in c.saves.iter().take(MENU_SAVE_ROWS).enumerate() {
                    if menu_row(ui, &format!("save_{i}"), &s.name, &load_hint, true, false) {
                        actions.push(MenuAction::LoadFile(s.path.clone()));
                    }
                }
                let on_off = |on: bool| if on { loc::t("menu.on", "オン") } else { loc::t("menu.off", "オフ") };
                menu_section(ui, &loc::t("menu.section.display", "表示"));
                let label_r = widgets::full_width_rect(ui, theme::MENU_SECTION_H);
                widgets::paint_text_left(ui.painter(), label_r, label_r.left() + theme::SPACE_MD, &loc::t("menu.ui_scale", "UI 倍率"), &theme::small(), theme::TEXT_SECONDARY);
                if let Some(s) = ui_scale_segment(ui, c.ui_scale) {
                    actions.push(MenuAction::SetUiScale(s));
                }
                let label_r = widgets::full_width_rect(ui, theme::MENU_SECTION_H);
                widgets::paint_text_left(ui.painter(), label_r, label_r.left() + theme::SPACE_MD, &loc::t("menu.language", "言語"), &theme::small(), theme::TEXT_SECONDARY);
                if let Some(pref) = lang_segment(ui, c.lang_pref) {
                    actions.push(MenuAction::SetLang(pref));
                }
                if c.web_scenario.is_some() {
                    let fs_hint = on_off(c.web_fullscreen);
                    if menu_row(ui, "web_fullscreen", &loc::t("menu.fullscreen", "全画面表示（横画面）"), &fs_hint, true, c.web_fullscreen) {
                        actions.push(MenuAction::ToggleFullscreen);
                    }
                }
                // 効果音: オン / オフの行 (右に音量)。下の 5 択で音量を変える (どちらも設定に残る)。
                menu_section(ui, &loc::t("menu.section.sound", "サウンド"));
                let sfx_hint = if c.sfx.enabled {
                    loc::tf("menu.sfx.on_volume", "オン  {volume}%", &[("volume", &c.sfx.volume.to_string())])
                } else {
                    on_off(false)
                };
                if menu_row(ui, "sfx_toggle", &loc::t("menu.sfx", "効果音"), &sfx_hint, true, false) {
                    actions.push(MenuAction::ToggleSfx);
                }
                if let Some(v) = volume_segment(ui, c.sfx.volume) {
                    actions.push(MenuAction::SetSfxVolume(v));
                }
                menu_section(ui, &loc::t("menu.section.match", "対局"));
                let ap_hint = on_off(c.auto_pause);
                if menu_row(ui, "auto_pause", &loc::t("menu.auto_pause", "重要イベントで自動一時停止"), &ap_hint, true, false) {
                    actions.push(MenuAction::ToggleAutoPause);
                }
                // 操作ガイドは「最初からやり直す」「ゲームを終了」の上 (危険な操作を一番下に離す)。
                if menu_row(ui, "guide", &loc::t("menu.guide", "操作ガイド"), "", true, false) {
                    actions.push(MenuAction::OpenGuide);
                }
                if menu_row(ui, "restart", &loc::t("menu.restart", "最初からやり直す"), "", true, false) {
                    actions.push(MenuAction::Restart);
                }
                if c.web_scenario.is_none() && menu_row(ui, "quit", &loc::t("menu.quit", "ゲームを終了"), "", true, false) {
                    actions.push(MenuAction::Quit);
                }
                if let Some(web) = c.web_scenario {
                    menu_section(ui, &loc::t("menu.section.scenario", "シナリオ"));
                    let (selected, switch) =
                        (loc::t("menu.scenario.selected", "選択中"), loc::t("menu.scenario.switch", "切替"));
                    for (target, title) in WebScenario::ALL.into_iter().zip(web.titles) {
                        let is_current = web.current == target;
                        if menu_row(
                            ui,
                            &format!("web_scen_{}", target.hash_token()),
                            &title.menu_label(),
                            if is_current { &selected } else { &switch },
                            !is_current,
                            is_current,
                        ) {
                            actions.push(MenuAction::SwitchScenario(target));
                        }
                    }
                }
                if c.mode.is_developer() {
                    menu_section(ui, &loc::t("menu.section.dev", "開発者モード"));
                    if menu_row(ui, "dev_toggle", &loc::t("menu.dev_exit", "開発者モードを終了"), "F12", true, false) {
                        actions.push(MenuAction::ToggleDevMode);
                    }
                    if menu_row(ui, "spectate", &loc::t("menu.spectate", "観戦 (全陣営 AI)"), "", true, c.player.is_none()) {
                        actions.push(MenuAction::Spectate);
                    }
                    for s in standings(c.world) {
                        if menu_row(ui, &format!("play_as_{}", s.realm.0), &s.name, "", true, c.player == Some(s.realm)) {
                            actions.push(MenuAction::PlayAs(s.realm));
                        }
                    }
                }
            });
        },
    );
    actions
}

// ---------------------------------------------------------------------------
// 確認ダイアログ
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmResult {
    Yes,
    No,
}

pub fn confirm_dialog(
    ctx: &egui::Context,
    title: &str,
    message: &str,
    yes_label: &str,
    no_label: &str,
    danger: bool,
) -> Option<ConfirmResult> {
    let mut result = None;
    let width = modal_width(ctx, 96.0 * theme::U);
    panel(ctx, "gsg_confirm", egui::Order::Foreground, egui::Align2::CENTER_CENTER, Vec2::ZERO, width, |ui| {
        let (fill, fg) = if danger { (theme::DANGER_BG, theme::DANGER_FG) } else { (theme::HEADER_BG, theme::HEADER_FG) };
        if header(ui, fill, fg, title, true) {
            result = Some(ConfirmResult::No);
        }
        // 本文の高さは文の長さに合わせて伸ばす (自動参戦の予告などで 4 行を超えてもフッターへ重ねない)。
        // 短い文は従来の `3 * BAR_H` のまま。画面に収まらない長さのときだけ本文をスクロールにする。
        let galley = ui.painter().layout(message.to_owned(), theme::body(), theme::TEXT_PRIMARY, ui.available_width() - 2.0 * theme::SPACE_MD);
        let min_h = 3.0 * theme::BAR_H;
        let body_h = widgets::ceil4((galley.size().y + 2.0 * theme::SPACE_MD).max(min_h));
        let max_body_h = (ctx.content_rect().height() - theme::WIN_HEAD_H - theme::MODAL_BTN_H - 2.0 * theme::SPACE_SM - theme::MODAL_SCREEN_PAD).max(min_h);
        if body_h <= max_body_h {
            let body = widgets::full_width_rect(ui, body_h);
            ui.painter().galley(widgets::snap_pos(body.min + egui::vec2(theme::SPACE_MD, theme::SPACE_MD)), galley, theme::TEXT_PRIMARY);
        } else {
            egui::ScrollArea::vertical().max_height(max_body_h).auto_shrink([false, true]).show(ui, |ui| {
                let body = widgets::full_width_rect(ui, body_h);
                ui.painter().galley(widgets::snap_pos(body.min + egui::vec2(theme::SPACE_MD, theme::SPACE_MD)), galley, theme::TEXT_PRIMARY);
            });
        }
        let foot = widgets::full_width_rect(ui, theme::MODAL_BTN_H + 2.0 * theme::SPACE_SM);
        ui.painter().rect_filled(foot, CornerRadius::ZERO, theme::SURFACE_BG);
        widgets::paint_edges(ui.painter(), foot, [true, false, false, false], theme::BORDER);
        let inner = foot.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_SM));
        let bw = 28.0 * theme::U;
        let yes = Rect::from_min_size(Pos2::new(inner.right() - bw, inner.top()), egui::vec2(bw, inner.height()));
        let no = Rect::from_min_size(Pos2::new(inner.right() - 2.0 * bw - theme::SPACE_SM, inner.top()), egui::vec2(bw, inner.height()));
        let style = if danger { ButtonStyle::DANGER } else { ButtonStyle::PRIMARY };
        if widgets::button(ui, yes, "confirm_yes", yes_label, style).clicked() {
            result = Some(ConfirmResult::Yes);
        }
        if widgets::button(ui, no, "confirm_no", no_label, ButtonStyle::NORMAL).clicked() {
            result = Some(ConfirmResult::No);
        }
    });
    result
}

// ---------------------------------------------------------------------------
// M4b-2: 政策 (決定) の一覧と、出来事 (イベント) の選択窓
// ---------------------------------------------------------------------------

/// 政策ポップアップから返る操作。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecisionAction {
    Close,
    Execute(String),
    /// 後回しにした出来事を開き直す (保留 ID)。
    OpenEvent(u32),
}

/// 出来事の窓から返る操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventAction {
    Choose { pending: u32, option: u8 },
    /// 「あとで決める」。期限までは政策ポップアップから開き直せる。
    Later(u32),
}

/// 折り返した文を全幅の行として描く (左右に `SPACE_MD` の余白)。
fn wrapped_text(ui: &mut egui::Ui, text: &str, font: egui::FontId, color: Color32) {
    if text.is_empty() {
        return;
    }
    let width = ui.available_width() - 2.0 * theme::SPACE_MD;
    let galley = ui.painter().layout(text.to_owned(), font, color, width.max(1.0));
    let rect = widgets::full_width_rect(ui, galley.size().y + theme::SPACE_XS);
    ui.painter().galley(widgets::snap_pos(rect.min + egui::vec2(theme::SPACE_MD, 0.0)), galley, color);
}

/// 費用の表示 (`物資 40`、複数資源は `・` でつなぐ。0 なら「無料」)。
pub fn cost_text(world: &World, cost: &[Fixed]) -> String {
    let parts: Vec<String> = cost
        .iter()
        .enumerate()
        .filter(|(_, v)| **v > Fixed::ZERO)
        .map(|(i, &v)| {
            let name = loc::resource_name_of(world, i).unwrap_or_default();
            format!("{name} {}", format_fixed1(v))
        })
        .collect();
    if parts.is_empty() {
        loc::t("cost.free", "無料")
    } else {
        parts.join(&loc::t("cost.sep", "・"))
    }
}

/// `[政策]` で開く一覧 (`open == true` のときのみ表示)。自陣営から見える決定と、後回しにした出来事を並べる。
pub fn decisions_popup(ctx: &egui::Context, world: &World, player: Option<RealmId>, open: bool, compact: bool) -> Vec<DecisionAction> {
    let mut actions = Vec::new();
    if !open {
        return actions;
    }
    let left = if compact { theme::TL_ROW_LEFT_COMPACT } else { theme::TL_ROW_LEFT };
    let screen = ctx.content_rect();
    let safe = theme::safe_insets(ctx);
    let width = widgets::ceil4((screen.width() - safe.left - safe.right - theme::MODAL_SCREEN_PAD).min(96.0 * theme::U));
    let max_h = (screen.height() - safe.top - safe.bottom - theme::TOP_BAR_H - theme::WIN_HEAD_H - theme::SPACE_LG).max(theme::NATION_ROW_H * 2.0);
    panel(ctx, "gsg_decisions_popup", egui::Order::Foreground, egui::Align2::LEFT_TOP, egui::vec2(left, theme::LEFT_TOP), width, |ui| {
        if header(ui, theme::HEADER_BG, theme::HEADER_FG, &loc::t("decisions.title", "政策と出来事"), true) {
            actions.push(DecisionAction::Close);
        }
        let Some(player) = player else {
            wrapped_text(ui, &loc::t("decisions.spectating", "観戦中は政策を実行できません。"), theme::body(), theme::TEXT_SECONDARY);
            return;
        };
        let data = world.scripted();
        let atlas = icons::atlas(ctx);
        egui::ScrollArea::vertical().max_height(max_h).auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, theme::SPACE_XS);
            let pending: Vec<_> = world.pending_events().iter().filter(|p| p.realm == player).copied().collect();
            if !pending.is_empty() {
                // 一覧の最初の見出しだけでなく、前の塊 (政策の行) との間にも余白を取る。
                ui.add_space(theme::SPACE_SM);
                wrapped_text(ui, &loc::t("decisions.pending", "決めていない出来事"), theme::body(), theme::TEXT_PRIMARY);
                for p in pending {
                    let ev = &data.events[usize::from(p.event)];
                    let left_days = (p.day + u64::from(ev.timeout_days)).saturating_sub(world.clock().day_index());
                    let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::NATION_ROW_H));
                    widgets::paint_bw_cell(ui.painter(), row, theme::DANGER, 1.5);
                    let label = loc::tf("decisions.pending.left", "{title} (あと {days} 日)", &[("title", &loc::event_title(ev)), ("days", &left_days.to_string())]);
                    widgets::paint_text_left(ui.painter(), row, row.left() + theme::SPACE_MD, &label, &theme::body(), theme::TEXT_PRIMARY);
                    let bw = 20.0 * theme::U;
                    let b = Rect::from_min_max(Pos2::new(row.right() - bw - theme::SPACE_XS, row.top() + 4.0), Pos2::new(row.right() - theme::SPACE_XS, row.bottom() - 4.0));
                    if widgets::button(ui, b, ("dec_open_event", p.id), &loc::t("decisions.open", "開く"), ButtonStyle::PRIMARY).clicked() {
                        actions.push(DecisionAction::OpenEvent(p.id));
                    }
                }
            }
            let mut any = false;
            for (k, d) in data.decisions.iter().enumerate() {
                if !world.decision_visible(player, k) {
                    continue;
                }
                any = true;
                let check = world.decision_check(player, k);
                let row = widgets::snap_rect(widgets::full_width_rect(ui, theme::NATION_ROW_H));
                widgets::paint_hair_cell(ui.painter(), row);
                // 操作 UI のアイコンは単色ピクトグラムのみ (20 px の行にカラー PNG は置かない)。
                let ic_r = Rect::from_center_size(
                    Pos2::new(row.left() + theme::SPACE_SM + widgets::GLYPH_PX * 0.5, row.center().y),
                    Vec2::splat(widgets::GLYPH_PX),
                );
                icons::paint_icon(ui.painter(), &atlas, icons::Icon::Policy, ic_r, theme::TEXT_PRIMARY);
                let label_x = ic_r.right() + theme::SPACE_SM;
                widgets::paint_text_left(ui.painter(), row, label_x, &loc::decision_name(d), &theme::body(), theme::TEXT_PRIMARY);
                let bw = 20.0 * theme::U;
                let b = Rect::from_min_max(Pos2::new(row.right() - bw - theme::SPACE_XS, row.top() + 4.0), Pos2::new(row.right() - theme::SPACE_XS, row.bottom() - 4.0));
                widgets::paint_text_right(ui.painter(), row, b.left() - theme::SPACE_SM, &cost_text(world, &d.cost), &theme::mono_small(), theme::TEXT_SECONDARY);
                match &check {
                    Ok(()) => {
                        if widgets::button(ui, b, ("dec_exec", k), &loc::t("decisions.execute", "実行"), ButtonStyle::PRIMARY).clicked() {
                            actions.push(DecisionAction::Execute(d.id.clone()));
                        }
                    }
                    Err(_) => {
                        // 非活性 (④): 白+濃黒枠の実行ボタンと見分けがつくよう、凹んだ紙色 + 極薄線 + 薄い文字に落とす。
                        widgets::paint_disabled_cell(ui.painter(), b, &loc::t("decisions.unavailable", "不可"), &theme::small());
                    }
                }
                wrapped_text(ui, &loc::decision_desc(d), theme::small(), theme::TEXT_SECONDARY);
                if let Err(reason) = check {
                    // コアの文言 (`国 1 の資源が足りません ... / insufficient stockpile`) をそのまま出さず、プレイヤー向けに整える。
                    let text = super::errors::decision_block_text(world, player, &d.cost, &reason);
                    wrapped_text(ui, &loc::tf("decisions.blocked", "実行できない理由: {reason}", &[("reason", &text)]), theme::small(), theme::TEXT_SECONDARY);
                }
            }
            if !any {
                wrapped_text(ui, &loc::t("decisions.none", "いま実行できる政策はありません。"), theme::body(), theme::TEXT_SECONDARY);
            }
        });
    });
    actions
}

/// 出来事の選択窓 (画面中央)。`pending` は自陣営の保留中の出来事。
pub fn event_modal(ctx: &egui::Context, world: &World, pending: gsg_core::PendingEvent) -> Option<EventAction> {
    let data = world.scripted();
    let ev = data.events.get(usize::from(pending.event))?;
    let mut result = None;
    let width = modal_width(ctx, 112.0 * theme::U);
    panel(ctx, "gsg_event_modal", egui::Order::Foreground, egui::Align2::CENTER_CENTER, Vec2::ZERO, width, |ui| {
        if header(ui, theme::HEADER_BG, theme::HEADER_FG, &loc::event_title(ev), true) {
            result = Some(EventAction::Later(pending.id));
        }
        if let Some(banner) = gfx::current(ctx).event(&ev.id) {
            ui.add_space(theme::SPACE_SM);
            let w = (ui.available_width() - 2.0 * theme::SPACE_MD).max(60.0);
            let h = (w * 180.0 / 480.0)
                .min(156.0)
                .min((ctx.content_rect().height() * 0.24).max(64.0));
            let row = widgets::full_width_rect(ui, h);
            let img_r = Rect::from_min_max(
                Pos2::new(row.left() + theme::SPACE_MD, row.top()),
                Pos2::new(row.right() - theme::SPACE_MD, row.bottom()),
            );
            gfx::paint_cover(ui.painter(), banner, img_r, Some(theme::CELL_STROKE));
        }
        ui.add_space(theme::SPACE_SM);
        wrapped_text(ui, &loc::event_desc(ev), theme::body(), theme::TEXT_PRIMARY);
        let left_days = (pending.day + u64::from(ev.timeout_days)).saturating_sub(world.clock().day_index());
        let first = loc::event_option_name(ev, 0).unwrap_or_default();
        wrapped_text(
            ui,
            &loc::tf("event.deadline", "あと {days} 日で期限です。期限までに決めないと「{option}」になります。", &[("days", &left_days.to_string()), ("option", &first)]),
            theme::small(),
            theme::TEXT_SECONDARY,
        );
        ui.add_space(theme::SPACE_SM);
        for (i, o) in ev.options.iter().enumerate() {
            let row = widgets::full_width_rect(ui, theme::MODAL_BTN_H + theme::SPACE_XS);
            let b = row.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_XS * 0.5));
            let style = if i == 0 { ButtonStyle::PRIMARY } else { ButtonStyle::NORMAL };
            if widgets::button(ui, b, ("event_option", pending.id, i), &loc::event_option_name(ev, i).unwrap_or_else(|| o.name.clone()), style).clicked() {
                result = Some(EventAction::Choose { pending: pending.id, option: i as u8 });
            }
        }
        let foot = widgets::full_width_rect(ui, theme::MODAL_BTN_H + 2.0 * theme::SPACE_SM);
        let inner = foot.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_SM));
        let bw = 32.0 * theme::U;
        let later = Rect::from_min_size(Pos2::new(inner.right() - bw, inner.top()), egui::vec2(bw, inner.height()));
        if widgets::button(ui, later, ("event_later", pending.id), &loc::t("event.later", "あとで決める"), ButtonStyle::SUBTLE).clicked() {
            result = Some(EventAction::Later(pending.id));
        }
    });
    result
}

// ---------------------------------------------------------------------------
// 結果共有モーダル (X 投稿・投稿文コピー・戦果カード PNG)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareAction {
    Close,
    OpenX,
    OpenRepo,
    CopyText,
    CopyImage,
    SaveImage,
    NativeShare,
}

pub struct ShareModalOut {
    pub actions: Vec<ShareAction>,
    pub card_rect: Option<Rect>,
}

fn paint_share_map(
    ui: &mut egui::Ui,
    summary: &crate::share::ShareSummary,
    map_tex: Option<&egui::TextureHandle>,
    col_w: f32,
) {
    let map_h = (col_w * 0.68).clamp(136.0, 232.0);
    let (map_r, _) = ui.allocate_exact_size(egui::vec2(col_w, map_h), Sense::hover());
    let map_r = widgets::snap_rect(map_r);
    ui.painter().rect_filled(map_r, CornerRadius::ZERO, theme::MAP_BG);
    if let Some(tex) = map_tex {
        let inner = map_r.shrink(2.0);
        gfx::paint_contain(ui.painter(), tex, inner);
        // M5c: 最終勢力図に国名 (地図の上と同じ字形・ハロー。部隊が無いので大きめ、極小の残党は省く)。
        if let Some(fit) = gfx::contain_rect(tex, inner) {
            let painter = ui.painter().with_clip_rect(inner);
            for l in &summary.map_labels {
                let Some(px) = crate::share::share_label_px_scaled(l, fit.height()) else {
                    continue;
                };
                let at = |u: f32, v: f32| Pos2::new(fit.left() + u * fit.width(), fit.top() + v * fit.height());
                let center = at(l.u, l.v);
                if l.glyphs.is_empty() {
                    super::country_labels::paint_label(&painter, &l.name, center, l.angle_rad, px, 1.0);
                    continue;
                }
                // 小さく描くモーダルで 12 px に切り上げたときは、字の間隔も同じ割合で広げて重ならないようにする。
                let nominal = crate::share::share_label_px(l, crate::share::SHARE_CARD_MAP_H)
                    .map_or(px, |p| p * fit.height() / crate::share::SHARE_CARD_MAP_H);
                let spread = (px / nominal.max(1.0)).max(1.0);
                for g in &l.glyphs {
                    let c = center + (at(g.u, g.v) - center) * spread;
                    super::country_labels::paint_glyph(&painter, g.ch, c, g.angle_rad, px, 1.0, None);
                }
            }
        }
    }
    ui.painter().rect_stroke(map_r, CornerRadius::ZERO, theme::CELL_STROKE, StrokeKind::Inside);

    let cap = widgets::full_width_rect(ui, theme::STRIP_H);
    widgets::paint_text_left(
        ui.painter(),
        cap,
        cap.left(),
        &summary.map_caption(),
        &theme::small(),
        theme::TEXT_SECONDARY,
    );
}

fn paint_share_standings(ui: &mut egui::Ui, summary: &crate::share::ShareSummary) {
    let head = widgets::full_width_rect(ui, theme::STRIP_H);
    widgets::paint_text_left(ui.painter(), head, head.left(), &summary.standings_title(), &theme::small(), theme::TEXT_SECONDARY);
    let y = head.bottom() - 0.5;
    ui.painter()
        .line_segment([Pos2::new(head.left(), y), Pos2::new(head.right(), y)], theme::CELL_STROKE);

    for s in summary.standings.iter().take(5) {
        let row = widgets::full_width_rect(ui, theme::NATION_ROW_H - theme::SPACE_XS);
        let p = ui.painter();
        let color = Color32::from_rgb(s.color[0], s.color[1], s.color[2]);
        let swatch = Rect::from_center_size(Pos2::new(row.left() + 6.0, row.center().y - 3.0), Vec2::splat(10.0));
        widgets::paint_swatch(p, swatch, color, theme::TEXT_PRIMARY);
        let label = if s.is_player {
            format!("{} ★", s.name)
        } else {
            s.name.clone()
        };
        widgets::paint_text_left(
            p,
            Rect::from_min_max(row.min, Pos2::new(row.right(), row.bottom() - 6.0)),
            swatch.right() + theme::SPACE_SM,
            &label,
            &theme::body(),
            theme::TEXT_PRIMARY,
        );
        widgets::paint_text_right(
            p,
            Rect::from_min_max(row.min, Pos2::new(row.right(), row.bottom() - 6.0)),
            row.right(),
            &s.ratio_text,
            &theme::mono_small(),
            theme::TEXT_PRIMARY,
        );
        let bar_bg = Rect::from_min_max(
            Pos2::new(row.left(), row.bottom() - 5.0),
            Pos2::new(row.right(), row.bottom() - 1.0),
        );
        p.rect_filled(bar_bg, CornerRadius::ZERO, Color32::from_rgb(232, 232, 232));
        let fill_w = (bar_bg.width() * s.ratio_01.clamp(0.0, 1.0)).max(2.0);
        let bar_fg = Rect::from_min_size(bar_bg.min, egui::vec2(fill_w, bar_bg.height()));
        p.rect_filled(bar_fg, CornerRadius::ZERO, color);
    }
}

pub(crate) fn paint_share_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    summary: &crate::share::ShareSummary,
    map_tex: Option<&egui::TextureHandle>,
) -> Rect {
    let gfx = gfx::current(ctx);
    let accent = Color32::from_rgb(summary.accent[0], summary.accent[1], summary.accent[2]);
    let resp = egui::Frame::new()
        .fill(theme::SURFACE_BG)
        .stroke(theme::PANEL_STROKE)
        .inner_margin(0.0)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let banner = widgets::full_width_rect(ui, 14.0 * theme::U);
            ui.painter().rect_filled(banner, CornerRadius::ZERO, accent);
            let top_band = Rect::from_min_max(banner.min, Pos2::new(banner.right(), banner.top() + 8.0 * theme::U));
            let sub_band = Rect::from_min_max(Pos2::new(banner.left(), top_band.bottom()), banner.max);
            let mut left_x = banner.left() + theme::SPACE_MD;
            if let Some(tag) = &summary.player_tag {
                if let Some(flag) = gfx.flag(tag) {
                    let flag_r = Rect::from_center_size(
                        Pos2::new(left_x + 12.0, top_band.center().y),
                        Vec2::new(24.0, 16.0),
                    );
                    gfx::paint_flag_in_box(ui.painter(), flag, flag_r);
                    left_x = flag_r.right() + theme::SPACE_SM;
                }
            }
            widgets::paint_text_left(ui.painter(), top_band, left_x, &summary.headline, &theme::large(), theme::HEADER_FG);
            widgets::paint_text_right(
                ui.painter(),
                top_band,
                banner.right() - theme::SPACE_MD,
                &summary.scenario_name,
                &theme::small(),
                theme::HEADER_FG,
            );
            widgets::paint_text_left(
                ui.painter(),
                sub_band,
                banner.left() + theme::SPACE_MD,
                &summary.subtitle,
                &theme::small(),
                theme::HEADER_FG,
            );

            ui.add_space(theme::SPACE_SM);
            let avail = (ui.available_width() - 2.0 * theme::SPACE_MD).max(160.0);
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(theme::SPACE_MD as i8, 0))
                .show(ui, |ui| {
                    ui.set_width(avail);
                    if avail >= 460.0 {
                        let gap = theme::SPACE_MD;
                        let left_w = ((avail - gap) * 0.56).floor();
                        let right_w = (avail - gap - left_w).max(120.0);
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
                            ui.allocate_ui_with_layout(
                                egui::vec2(left_w, 10.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| paint_share_map(ui, summary, map_tex, left_w),
                            );
                            ui.allocate_ui_with_layout(
                                egui::vec2(right_w, 10.0),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| paint_share_standings(ui, summary),
                            );
                        });
                    } else {
                        paint_share_map(ui, summary, map_tex, avail);
                        ui.add_space(theme::SPACE_XS);
                        paint_share_standings(ui, summary);
                    }
                });
            ui.add_space(theme::SPACE_XS);

            let foot = widgets::full_width_rect(ui, theme::STRIP_H);
            ui.painter().rect_filled(foot, CornerRadius::ZERO, theme::SURFACE_BG);
            widgets::paint_edges(ui.painter(), foot, [true, false, false, false], theme::BORDER);
            // 左: 透過六角形マーク + ロゴタイプ (GRAND STRATEGY は墨、ENGINE はブランド朱色。Web 版の canvas と同じ並び)。
            let mut logo_x = foot.left() + theme::SPACE_MD;
            if let Some(tex) = brand::textures(ui.ctx()) {
                let mark = Rect::from_center_size(Pos2::new(logo_x + 10.0, foot.center().y), Vec2::splat(20.0));
                brand::paint_mark(ui.painter(), &tex, mark);
                logo_x = mark.right() + theme::SPACE_SM;
            }
            let w = widgets::paint_text_left(ui.painter(), foot, logo_x, "GRAND STRATEGY", &theme::mono_small(), theme::TEXT_PRIMARY);
            let eng_w = widgets::paint_text_left(
                ui.painter(),
                foot,
                logo_x + w + theme::SPACE_SM,
                "ENGINE",
                &theme::mono_small(),
                theme::BRAND_ORANGE,
            );
            let logo_end = logo_x + w + theme::SPACE_SM + eng_w;
            let tag_text = "#GrandStrategyEngine";
            let tag_right = foot.right() - theme::SPACE_MD;
            let tag_w = ui
                .painter()
                .layout_no_wrap(tag_text.to_string(), theme::mono_small(), theme::TEXT_SECONDARY)
                .size()
                .x;
            let tag_start = tag_right - tag_w;
            let repo_text = crate::share::REPO_SHORT;
            let repo_w = ui
                .painter()
                .layout_no_wrap(repo_text.to_string(), theme::mono_small(), theme::TEXT_SECONDARY)
                .size()
                .x;
            let avail_mid = tag_start - logo_end - 2.0 * theme::SPACE_MD;
            if avail_mid >= repo_w {
                let mid_rect = Rect::from_min_max(
                    Pos2::new(logo_end + theme::SPACE_MD, foot.top()),
                    Pos2::new(tag_start - theme::SPACE_MD, foot.bottom()),
                );
                widgets::paint_text_center(
                    ui.painter(),
                    mid_rect,
                    repo_text,
                    &theme::mono_small(),
                    theme::TEXT_SECONDARY,
                );
            }
            widgets::paint_text_right(
                ui.painter(),
                foot,
                tag_right,
                tag_text,
                &theme::mono_small(),
                theme::TEXT_SECONDARY,
            );
        });
    resp.response.rect
}

/// 終局・敗北後の「結果を共有」モーダル。
pub fn share_modal(
    ctx: &egui::Context,
    _world: &World,
    summary: &crate::share::ShareSummary,
    map_tex: Option<&egui::TextureHandle>,
    status: Option<&(String, bool)>,
    is_web: bool,
    can_native_share: bool,
) -> ShareModalOut {
    let mut actions = Vec::new();
    let mut card_rect = None;
    let width = modal_width(ctx, 168.0 * theme::U);
    let max_h = (ctx.content_rect().height() - 120.0).max(200.0);

    panel(
        ctx,
        "gsg_share_modal",
        egui::Order::Foreground,
        egui::Align2::CENTER_CENTER,
        Vec2::ZERO,
        width,
        |ui| {
            if header(ui, theme::HEADER_BG, theme::HEADER_FG, &loc::t("end.share", "結果を共有"), true) {
                actions.push(ShareAction::Close);
            }
            egui::ScrollArea::vertical()
                .max_height(max_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    ui.add_space(theme::SPACE_SM);
                    let margin_w = (ui.available_width() - 2.0 * theme::SPACE_MD).max(160.0);
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(theme::SPACE_MD as i8, 0))
                        .show(ui, |ui| {
                            ui.set_width(margin_w);
                            card_rect = Some(paint_share_card(ui, ctx, summary, map_tex));
                        });
                    ui.add_space(theme::SPACE_SM);

                    let preview_box = egui::Frame::new()
                        .fill(theme::SURFACE_BG)
                        .stroke(theme::CELL_STROKE)
                        .inner_margin(egui::Margin::same(theme::SPACE_SM as i8));
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(theme::SPACE_MD as i8, 0))
                        .show(ui, |ui| {
                            ui.set_width(margin_w);
                            preview_box.show(ui, |ui| {
                                ui.set_width((margin_w - 2.0 * theme::SPACE_SM - 2.0).max(120.0));
                                wrapped_text(ui, &summary.copy_bundle_text(), theme::small(), theme::TEXT_PRIMARY);
                            });
                            ui.add_space(theme::SPACE_XS);
                            let link_label = loc::tf(
                                "share.repo_link",
                                "ソースコード (GitHub): {repo}",
                                &[("repo", crate::share::REPO_SHORT)],
                            );
                            let (link_r, link_resp) =
                                ui.allocate_exact_size(egui::vec2(margin_w, 6.0 * theme::U), Sense::click());
                            let link_r = widgets::snap_rect(link_r);
                            let fg = if link_resp.hovered() {
                                theme::TEXT_PRIMARY
                            } else {
                                theme::TEXT_SECONDARY
                            };
                            let text_w = widgets::paint_text_left(
                                ui.painter(),
                                link_r,
                                link_r.left(),
                                &link_label,
                                &theme::small(),
                                fg,
                            );
                            let underline_color = if link_resp.hovered() { fg } else { theme::BORDER };
                            let y = link_r.bottom() - theme::SPACE_XS;
                            ui.painter().line_segment(
                                [
                                    Pos2::new(link_r.left(), y),
                                    Pos2::new((link_r.left() + text_w).min(link_r.right()), y),
                                ],
                                egui::Stroke::new(1.0, underline_color),
                            );
                            link_resp.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Link, true, link_label.clone())
                            });
                            if link_resp
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(crate::share::REPO_URL)
                                .clicked()
                            {
                                actions.push(ShareAction::OpenRepo);
                            }
                        });
                    ui.add_space(theme::SPACE_XS);

                    if let Some((msg, is_err)) = status {
                        let color = if *is_err { theme::DANGER } else { theme::POSITIVE };
                        wrapped_text(ui, msg, theme::small(), color);
                    }
                });

            let mut buttons = vec![
                (loc::t("share.btn.post_x", "X で投稿"), ShareAction::OpenX, ButtonStyle::PRIMARY, "share_open_x"),
                (loc::t("share.btn.copy_text", "文をコピー"), ShareAction::CopyText, ButtonStyle::NORMAL, "share_copy_text"),
            ];
            if is_web {
                buttons.push((loc::t("share.btn.copy_image", "画像をコピー"), ShareAction::CopyImage, ButtonStyle::NORMAL, "share_copy_img"));
            }
            buttons.push((loc::t("share.btn.save_image", "画像を保存"), ShareAction::SaveImage, ButtonStyle::NORMAL, "share_save_img"));
            if is_web && can_native_share {
                buttons.push((loc::t("share.btn.share_image", "画像ごと共有"), ShareAction::NativeShare, ButtonStyle::NORMAL, "share_native"));
            }

            let cols = if ui.available_width() >= 440.0 { 3 } else { 2 };
            let foot_border = widgets::full_width_rect(ui, 1.0);
            ui.painter().rect_filled(foot_border, CornerRadius::ZERO, theme::BORDER);
            for chunk in buttons.chunks(cols) {
                let row = widgets::full_width_rect(ui, theme::MODAL_BTN_H + theme::SPACE_SM);
                ui.painter().rect_filled(row, CornerRadius::ZERO, theme::SURFACE_BG);
                let inner = row.shrink2(egui::vec2(theme::SPACE_MD, theme::SPACE_XS));
                let n = chunk.len() as f32;
                let gap = theme::SPACE_SM;
                let bw = ((inner.width() - (n - 1.0) * gap) / n).max(60.0);
                for (i, (label, act, style, key)) in chunk.iter().enumerate() {
                    let r = Rect::from_min_size(
                        Pos2::new(inner.left() + i as f32 * (bw + gap), inner.top()),
                        egui::vec2(bw, inner.height()),
                    );
                    if widgets::button(ui, r, key, label.as_str(), *style).clicked() {
                        actions.push(*act);
                    }
                }
            }
            ui.add_space(theme::SPACE_XS);
        },
    );

    ShareModalOut { actions, card_rect }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::scenario_title::tests::bundled_titles;
    use gsg_core::MatchEndReason;

    #[test]
    fn end_headline_depends_on_who_won() {
        let mut world = World::empty([1, 2, 3]);
        world.realms.push(gsg_core::Realm { id: RealmId(1), tag: "AAA".into(), name: "甲".into(), color: [1, 2, 3], parent: None });
        world.realms.push(gsg_core::Realm { id: RealmId(2), tag: "BBB".into(), name: "乙".into(), color: [4, 5, 6], parent: None });
        let out = |winner| MatchOutcome { winner, reason: MatchEndReason::TimeLimit, tick: 0 };
        let head = |o: MatchOutcome, p| outcome::classify(&world, Some(&o), p, "全土").headline;
        assert_eq!(head(out(Some(RealmId(1))), Some(RealmId(1))), "判定勝ち");
        // 領土も部隊も無い陣営は 判定負け ではなく 滅亡。
        assert_eq!(head(out(Some(RealmId(2))), Some(RealmId(1))), "滅亡");
        assert_eq!(head(out(Some(RealmId(2))), None), "判定");
        assert_eq!(head(out(None), Some(RealmId(1))), "勝者なし");
    }

    // ---------------------------------------------------------------------------
    // 結果共有モーダル用の純粋関数テストは下にまとめて置く。
    // ---------------------------------------------------------------------------

    /// 描画した文字列とその矩形を集める。
    fn collect_text_rects(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), Rect::from_min_size(t.pos, t.galley.size()))),
            egui::Shape::Vec(v) => v.iter().for_each(|s| collect_text_rects(s, out)),
            _ => {}
        }
    }

    fn render_texts(ctx: &egui::Context, draw: impl FnMut(&egui::Context)) -> String {
        fn collect(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let mut draw = draw;
        let raw = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
            ..Default::default()
        };
        let mut first = ctx.run_ui(raw(), |ui| draw(ui.ctx()));
        first.textures_delta.clear();
        let mut out = ctx.run_ui(raw(), |ui| draw(ui.ctx()));
        out.textures_delta.clear();
        let mut texts = Vec::new();
        out.shapes.iter().for_each(|cs| collect(&cs.shape, &mut texts));
        texts.join("\n")
    }

    #[test]
    fn build_web_scenario_hash_preserves_flags() {
        use WebScenario::{Fictional, JapanRegions, Simple};
        assert_eq!(build_web_scenario_hash("", Fictional), "fictional");
        assert_eq!(build_web_scenario_hash("", Simple), "simple");
        assert_eq!(build_web_scenario_hash("", JapanRegions), "regions");
        assert_eq!(build_web_scenario_hash("#fictional", Simple), "simple");
        assert_eq!(build_web_scenario_hash("#simple", JapanRegions), "regions");
        assert_eq!(build_web_scenario_hash("#webgl", Fictional), "fictional,webgl");
        assert_eq!(build_web_scenario_hash("#fictional,dev,webgl", Simple), "simple,dev,webgl");
        assert_eq!(build_web_scenario_hash("#prototype,dev", JapanRegions), "regions,dev");
    }

    #[test]
    fn build_web_scenario_hash_preserves_exact_language_tokens() {
        use WebScenario::{Fictional, JapanRegions, Simple};
        assert_eq!(build_web_scenario_hash("#en", Fictional), "fictional,en");
        assert_eq!(build_web_scenario_hash("#fictional,ja", Simple), "simple,ja");
        assert_eq!(build_web_scenario_hash("#EN,Dev,WebGL", Fictional), "fictional,dev,webgl,en");
        assert_eq!(build_web_scenario_hash("#webgl,en", Simple), "simple,webgl,en");
        assert_eq!(build_web_scenario_hash("#simple,ja,webgl", JapanRegions), "regions,webgl,ja");
        // 語の一部に en / ja / dev が入っていても言語指定・フラグとは見なさない。
        assert_eq!(build_web_scenario_hash("#fictional", Fictional), "fictional");
        assert_eq!(build_web_scenario_hash("#fictional", Simple), "simple");
        assert_eq!(build_web_scenario_hash("#fictionalen,devx,webglja", Simple), "simple");
        assert_eq!(build_web_scenario_hash("#regionsen,simpleja", JapanRegions), "regions");
        assert_eq!(build_web_scenario_hash("#en,ja", Fictional), "fictional,en", "両方あれば先に書いた方");
    }

    #[test]
    fn hash_language_is_read_from_exact_comma_separated_tokens() {
        assert_eq!(hash_lang(""), None);
        assert_eq!(hash_lang("#"), None);
        assert_eq!(hash_lang("#en"), Some(Lang::En));
        assert_eq!(hash_lang("#JA"), Some(Lang::Ja));
        assert_eq!(hash_lang("#fictional,en"), Some(Lang::En));
        assert_eq!(hash_lang("#fictional, ja ,dev"), Some(Lang::Ja));
        assert_eq!(hash_lang("#ja,en"), Some(Lang::Ja));
        assert_eq!(hash_lang("#fictional"), None, "fictional に en は含まれない扱い");
        assert_eq!(hash_lang("#prototype,webgl,dev"), None);
        assert_eq!(hash_lang("#regions,simple,fictional"), None);
        assert_eq!(hash_lang("#english"), None);
        assert_eq!(hash_lang("#en-US"), None);
        assert_eq!(hash_tokens("#a,,b ,"), vec!["a".to_string(), "b".to_string()]);
        assert_eq!(strip_hash_lang("#fictional,en,dev"), "fictional,dev");
        assert_eq!(strip_hash_lang("#regions,ja,webgl"), "regions,webgl");
        assert_eq!(strip_hash_lang("#simple,EN"), "simple");
        assert_eq!(strip_hash_lang("#ja,webgl"), "webgl");
        assert_eq!(strip_hash_lang("#en"), "");
        assert_eq!(strip_hash_lang("##fictional,EN,ja"), "fictional");
    }

    #[test]
    fn web_menu_hides_quit_shows_f5_note_and_scenario_rows() {
        let world = World::empty([0, 0, 0]);
        let titles = bundled_titles(Lang::Ja);
        let run_menu = |web_scenario: Option<WebScenario>| {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            render_texts(&ctx, |c| {
                let _ = menu(
                    c,
                    &MenuCtx {
                        world: &world,
                        mode: UiMode::Player,
                        player: None,
                        saves: &[],
                        has_quicksave: false,
                        ui_scale: UiScale::default(),
                        lang_pref: LangPref::default(),
                        auto_pause: true,
                        sfx: AudioSettings::default(),
                        top_offset: 64.0,
                        web_scenario: web_scenario.map(|current| WebScenarios { current, titles: &titles }),
                        web_fullscreen: false,
                    },
                );
            })
        };

        let web_text = run_menu(Some(WebScenario::Simple));
        assert!(!web_text.contains("ゲームを終了"), "Web メニューに終了は出さない:\n{web_text}");
        assert!(web_text.contains("※F5はブラウザ更新のためここから保存"), "{web_text}");
        assert!(web_text.contains("全画面表示（横画面）"), "{web_text}");
        for title in &titles {
            let want = title.menu_label();
            assert!(want.contains(" v") && want.ends_with("（手軽）") && web_text.contains(&want), "`{want}`:\n{web_text}");
        }

        let native_text = run_menu(None);
        assert!(native_text.contains("ゲームを終了"), "{native_text}");
        assert!(native_text.contains("F5"), "{native_text}");
        assert!(!native_text.contains("架空の大陸"), "{native_text}");
        assert!(!native_text.contains("全画面表示（横画面）"), "{native_text}");
    }

    #[test]
    fn menu_shows_the_language_segment_and_turns_english_when_the_language_is_english() {
        let world = World::empty([0, 0, 0]);
        let run_menu = |lang: Lang, pref: LangPref, web_scenario: Option<WebScenario>| {
            let titles = bundled_titles(lang);
            loc::set_active(lang, &std::sync::Arc::new(std::collections::BTreeMap::new()));
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let text = render_texts(&ctx, |c| {
                let _ = menu(
                    c,
                    &MenuCtx {
                        world: &world,
                        mode: UiMode::Player,
                        player: None,
                        saves: &[],
                        has_quicksave: false,
                        ui_scale: UiScale::default(),
                        lang_pref: pref,
                        auto_pause: true,
                        sfx: AudioSettings::default(),
                        top_offset: 64.0,
                        web_scenario: web_scenario.map(|current| WebScenarios { current, titles: &titles }),
                        web_fullscreen: false,
                    },
                );
            });
            loc::set_active(Lang::Ja, &std::sync::Arc::new(std::collections::BTreeMap::new()));
            text
        };

        let ja = run_menu(Lang::Ja, LangPref::Auto, None);
        for want in ["メニュー", "言語", "自動", "日本語", "English", "UI 倍率", "ゲームを終了"] {
            assert!(ja.contains(want), "日本語のメニューに `{want}` がない:\n{ja}");
        }

        let en = run_menu(Lang::En, LangPref::En, Some(WebScenario::Simple));
        for want in [
            "Menu", "Language", "Auto", "日本語", "English", "UI Scale", "Display", "Sound", "Quick Save", "How to Play",
            "Restart from Beginning", "Scenario", "Japan 8 Regions v", "Simple Mode v", "Fictional Continent v",
            "(Casual)", "Selected", "Switch",
            "Fullscreen (landscape)", "F5 reloads the browser, so save from here",
        ] {
            assert!(en.contains(want), "英語のメニューに `{want}` がない:\n{en}");
        }
        for gone in ["メニュー", "言語", "UI 倍率", "クイックセーブ", "操作ガイド", "試作シナリオ", "架空の大陸", "日本 8 地方", "シンプル"] {
            assert!(!en.contains(gone), "英語のメニューに日本語 `{gone}` が残っている:\n{en}");
        }
        let en_native = run_menu(Lang::En, LangPref::Auto, None);
        assert!(en_native.contains("Quit Game") && en_native.contains("No quick save"), "{en_native}");
    }

    /// 同梱シナリオの名前は、日英どの画面でも「…」で省かれない (入らなければ短い名前になる)。
    #[test]
    fn launcher_band_never_cuts_the_bundled_scenario_names() {
        let world = World::empty([0, 0, 0]);
        for lang in [Lang::Ja, Lang::En] {
            for title in &bundled_titles(lang) {
                for screen in [egui::vec2(1280.0, 720.0), egui::vec2(844.0, 390.0), egui::vec2(740.0, 360.0)] {
                    loc::set_active(lang, &std::sync::Arc::default());
                    let ctx = egui::Context::default();
                    theme::apply(&ctx);
                    let mut texts = Vec::new();
                    for _ in 0..2 {
                        texts.clear();
                        let raw = egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
                            ..Default::default()
                        };
                        let mut out = ctx.run_ui(raw, |ui| {
                            let info = LauncherInfo { title, lang };
                            let _ = nation_select(ui.ctx(), &world, None, UiMode::Player, None, false, &info);
                        });
                        out.textures_delta.clear();
                        out.shapes.iter().for_each(|cs| collect_text_rects(&cs.shape, &mut texts));
                    }
                    let badge = title.badge().unwrap();
                    loc::set_active(Lang::Ja, &std::sync::Arc::default());
                    let badge_r = texts.iter().find(|(s, _)| *s == badge).unwrap_or_else(|| panic!("`{badge}`: {texts:?}")).1;
                    let name = texts
                        .iter()
                        .find(|(s, _)| *s == title.name || *s == title.short_name)
                        .unwrap_or_else(|| panic!("{screen:?} {lang:?} {title:?}: {texts:?}"));
                    // 「…」で省いた字組みも元の文字列を返すので、幅でも確かめる。
                    let natural = ctx.fonts_mut(|f| f.layout_no_wrap(name.0.clone(), theme::large(), theme::TEXT_PRIMARY)).size().x;
                    assert!((name.1.width() - natural).abs() <= 1.0, "{screen:?} {lang:?}: `{}` が切れている", name.0);
                    assert!(name.1.right() <= badge_r.left(), "{screen:?} {lang:?}: {name:?} / {badge_r:?}");
                }
            }
        }
    }

    /// メニューのシナリオ欄は、日英どちらでも名前が右端の「選択中」「切替」と重ならない。
    #[test]
    fn web_menu_scenario_rows_do_not_overlap_their_hints() {
        let world = World::empty([0, 0, 0]);
        for (lang, hint) in [(Lang::Ja, "切替"), (Lang::En, "Switch")] {
            loc::set_active(lang, &std::sync::Arc::default());
            let titles = bundled_titles(lang);
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let mut texts = Vec::new();
            for _ in 0..2 {
                texts.clear();
                let raw = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(844.0, 1600.0))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw, |ui| {
                    let _ = menu(
                        ui.ctx(),
                        &MenuCtx {
                            world: &world,
                            mode: UiMode::Player,
                            player: None,
                            saves: &[],
                            has_quicksave: false,
                            ui_scale: UiScale::default(),
                            lang_pref: LangPref::default(),
                            auto_pause: true,
                            sfx: AudioSettings::default(),
                            top_offset: 64.0,
                            web_scenario: Some(WebScenarios { current: WebScenario::Simple, titles: &titles }),
                            web_fullscreen: false,
                        },
                    );
                });
                out.textures_delta.clear();
                out.shapes.iter().for_each(|cs| collect_text_rects(&cs.shape, &mut texts));
            }
            loc::set_active(Lang::Ja, &std::sync::Arc::default());
            for title in [&titles[0], &titles[2]] {
                loc::set_active(lang, &std::sync::Arc::default());
                let label = title.menu_label();
                loc::set_active(Lang::Ja, &std::sync::Arc::default());
                let row = texts.iter().find(|(s, _)| *s == label).unwrap_or_else(|| panic!("`{label}`: {texts:?}")).1;
                let hint = texts
                    .iter()
                    .find(|(s, r)| s == hint && (r.center().y - row.center().y).abs() < 4.0)
                    .unwrap_or_else(|| panic!("`{label}` の右端に `{hint}` がない: {texts:?}"))
                    .1;
                assert!(row.right() + theme::SPACE_SM <= hint.left(), "{lang:?} `{label}`: {row:?} / {hint:?}");
            }
        }
    }

    #[test]
    fn web_nation_select_shows_scenario_toggle() {
        let world = World::empty([0, 0, 0]);
        let titles = bundled_titles(Lang::Ja);
        let run_select = |web_scenario: Option<WebScenario>| {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            render_texts(&ctx, |c| {
                let _ = nation_select(
                    c,
                    &world,
                    None,
                    UiMode::Player,
                    web_scenario.map(|current| WebScenarios { current, titles: &titles }),
                    false,
                    &LauncherInfo { title: &titles[1], lang: Lang::Ja },
                );
            })
        };

        let web_text = run_select(Some(WebScenario::Simple));
        assert!(web_text.contains("シナリオ"), "{web_text}");
        for want in ["日本 8 地方", "シンプル", "架空の大陸", "全画面表示", &titles[1].badge().unwrap()] {
            assert!(web_text.contains(want), "`{want}`:\n{web_text}");
        }
        for title in &titles {
            assert!(web_text.lines().any(|l| Some(l) == title.version_text().as_deref()), "{title:?}:\n{web_text}");
        }

        let native_text = run_select(None);
        assert!(!native_text.contains("架空の大陸"), "{native_text}");
        assert!(!native_text.contains("全画面表示"), "{native_text}");
    }

    #[test]
    fn nation_select_lang_toggle_fits_without_overlapping_title_or_victory_row() {
        fn collect_texts_and_rects(shape: &egui::Shape, texts: &mut Vec<(String, Rect)>, rects: &mut Vec<(Rect, f32)>) {
            match shape {
                egui::Shape::Text(t) => {
                    texts.push((t.galley.text().to_string(), Rect::from_min_size(t.pos, t.galley.size())));
                }
                egui::Shape::Rect(r) => rects.push((r.rect, r.stroke.width)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect_texts_and_rects(s, texts, rects)),
                _ => {}
            }
        }
        let toggle_rect_of = |ja: Rect, en: Rect| ja.union(en).expand(theme::SPACE_XS);
        let approx_eq_rect = |a: Rect, b: Rect| {
            (a.left() - b.left()).abs() <= 0.5
                && (a.right() - b.right()).abs() <= 0.5
                && (a.top() - b.top()).abs() <= 0.5
                && (a.bottom() - b.bottom()).abs() <= 0.5
        };
        let world = World::empty([0, 0, 0]);
        // 名前は「…」で省かれ、区分とバージョンは残る。
        let mut named = World::empty([0, 0, 0]);
        named.scenario.display = Some(gsg_core::ScenarioDisplay {
            name: "とても長い架空の大陸シナリオ名称テストのとても長い名前がまだまだ続く場合".into(),
            version: Some("12.34".into()),
            category: Some(gsg_core::ScenarioCategory::Full),
            sea_color: None,
        });
        let title = ScenarioTitle::current(&named, None);
        let victory = outcome::victory_condition(&world);
        for screen in [egui::vec2(1280.0, 720.0), egui::vec2(844.0, 390.0)] {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let raw = || egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
                ..Default::default()
            };
            let mut first = ctx.run_ui(raw(), |ui| {
                let _ = nation_select(
                    ui.ctx(),
                    &world,
                    None,
                    UiMode::Player,
                    None,
                    false,
                    &LauncherInfo { title: &title, lang: Lang::Ja },
                );
            });
            first.textures_delta.clear();
            let mut out = ctx.run_ui(raw(), |ui| {
                let _ = nation_select(
                    ui.ctx(),
                    &world,
                    None,
                    UiMode::Player,
                    None,
                    false,
                    &LauncherInfo { title: &title, lang: Lang::Ja },
                );
            });
            out.textures_delta.clear();

            let mut texts = Vec::new();
            let mut rects = Vec::new();
            out.shapes.iter().for_each(|cs| collect_texts_and_rects(&cs.shape, &mut texts, &mut rects));

            let find_text = |pred: &dyn Fn(&str) -> bool| -> Rect {
                texts.iter().find(|(s, _)| pred(s)).map(|(_, r)| *r).unwrap_or_else(|| panic!("missing text on {screen:?}: {texts:?}"))
            };
            let ja_text = find_text(&|s| s == "日本語");
            let en_text = find_text(&|s| s == "EN");
            let title_rect = find_text(&|s| s.starts_with("とても長い"));
            let badge_rect = find_text(&|s| s == "本格 v12.34");
            assert!(
                title_rect.right() <= badge_rect.left() && !toggle_rect_of(ja_text, en_text).intersects(badge_rect),
                "{screen:?}: name {title_rect:?} / badge {badge_rect:?}"
            );
            let victory_label_rect = find_text(&|s| s == "勝利条件");
            let victory_val_rect = find_text(&|s| s.starts_with(&victory.chars().take(4).collect::<String>()));

            // 各セルの塗り矩形 (テキストを含む最小の矩形) を取得し、隙間の無い一体型かつ内側が重ならないことを確認する。
            let cell_rect = |inner: Rect| -> Rect {
                rects
                    .iter()
                    .copied()
                    .filter(|(r, _)| r.contains_rect(inner) && r.height() <= 32.0)
                    .min_by(|(a, _), (b, _)| (a.width() * a.height()).total_cmp(&(b.width() * b.height())))
                    .map(|(r, _)| r)
                    .unwrap_or(inner)
            };
            let ja_rect = cell_rect(ja_text);
            let en_rect = cell_rect(en_text);
            assert!((ja_rect.right() - en_rect.left()).abs() <= 0.5, "{screen:?}: ja={ja_rect:?} en={en_rect:?}");
            assert!((ja_rect.top() - en_rect.top()).abs() <= 0.5, "{screen:?}: ja={ja_rect:?} en={en_rect:?}");
            assert!((ja_rect.bottom() - en_rect.bottom()).abs() <= 0.5, "{screen:?}: ja={ja_rect:?} en={en_rect:?}");
            assert!(!ja_rect.shrink(1.0).intersects(en_rect.shrink(1.0)), "{screen:?}: ja={ja_rect:?} en={en_rect:?}");

            let toggle_rect = ja_rect.union(en_rect);
            let has_shared_outer_border = rects.iter().any(|&(r, sw)| {
                sw > 0.0 && (approx_eq_rect(r, toggle_rect) || approx_eq_rect(r.expand(sw * 0.5), toggle_rect))
            });
            assert!(has_shared_outer_border, "{screen:?}: missing shared outer border for {toggle_rect:?} in {rects:?}");

            assert!(!toggle_rect.intersects(title_rect), "{screen:?}: toggle {toggle_rect:?} overlaps title {title_rect:?}");
            assert!(
                !toggle_rect.intersects(victory_label_rect),
                "{screen:?}: toggle {toggle_rect:?} overlaps victory label {victory_label_rect:?}"
            );
            assert!(
                !toggle_rect.intersects(victory_val_rect),
                "{screen:?}: toggle {toggle_rect:?} overlaps victory val {victory_val_rect:?}"
            );
        }
    }

    /// シナリオ切替の 3 ボタンは、日英どの言語・どの画面でも文字が切れず、ラベルとも互いにも重ならない。
    #[test]
    fn web_nation_select_scenario_buttons_fit_text_in_both_languages() {
        fn collect(shape: &egui::Shape, texts: &mut Vec<(String, Rect)>, rects: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Text(t) => {
                    texts.push((t.galley.text().to_string(), Rect::from_min_size(t.pos, t.galley.size())));
                }
                egui::Shape::Rect(r) => rects.push(r.rect),
                egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, texts, rects)),
                _ => {}
            }
        }
        struct ResetLang;
        impl Drop for ResetLang {
            fn drop(&mut self) {
                loc::set_active(Lang::Ja, &std::sync::Arc::default());
            }
        }
        let _reset = ResetLang;
        let world = World::empty([0, 0, 0]);
        let launcher = ScenarioTitle::current(&world, Some(std::path::Path::new("Launcher Scenario Name")));
        let cases = [
            (Lang::En, "Scenario", ["8 Regions", "Simple", "Fictional"]),
            (Lang::Ja, "シナリオ", ["日本 8 地方", "シンプル", "架空の大陸"]),
        ];
        for (lang, scen_label, names) in cases {
            loc::set_active(lang, &std::sync::Arc::default());
            let titles = bundled_titles(lang);
            for screen in [egui::vec2(1280.0, 720.0), egui::vec2(844.0, 390.0), egui::vec2(740.0, 360.0)] {
                for current in [WebScenario::JapanRegions, WebScenario::Simple, WebScenario::Fictional] {
                    let ctx = egui::Context::default();
                    theme::apply(&ctx);
                    let raw = || egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
                        ..Default::default()
                    };
                    let run = |ctx: &egui::Context| {
                        ctx.run_ui(raw(), |ui| {
                            let _ = nation_select(
                                ui.ctx(),
                                &world,
                                None,
                                UiMode::Player,
                                Some(WebScenarios { current, titles: &titles }),
                                true,
                                &LauncherInfo { title: &launcher, lang },
                            );
                        })
                    };
                    let mut first = run(&ctx);
                    first.textures_delta.clear();
                    let mut out = run(&ctx);
                    out.textures_delta.clear();

                    let mut texts = Vec::new();
                    let mut rects = Vec::new();
                    out.shapes.iter().for_each(|cs| collect(&cs.shape, &mut texts, &mut rects));

                    let find_text = |needle: &str| -> Rect {
                        texts
                            .iter()
                            .find(|(s, _)| s == needle)
                            .map(|(_, r)| *r)
                            .unwrap_or_else(|| panic!("missing `{needle}` on {screen:?} {lang:?}: {texts:?}"))
                    };
                    let scen_text = find_text(scen_label);
                    let btn_rect = |inner: Rect| -> Rect {
                        rects
                            .iter()
                            .copied()
                            .filter(|r| r.height() <= theme::SCENARIO_BTN_H + 2.0 && r.contains_rect(inner))
                            .min_by(|a, b| (a.width() * a.height()).total_cmp(&(b.width() * b.height())))
                            .unwrap_or_else(|| panic!("missing button rect for {inner:?} on {screen:?} {lang:?}"))
                    };
                    let mut btns = Vec::new();
                    for (name, title) in names.into_iter().zip(&titles) {
                        let version = title.version_text().expect("同梱シナリオにはバージョンがある");
                        let text = find_text(name);
                        let btn = btn_rect(text);
                        assert_eq!(btn.height(), theme::SCENARIO_BTN_H, "{screen:?} {lang:?}: `{name}`");
                        // バージョンは同じボタンの 2 行目 (名前と重ならない)。
                        let sub = texts
                            .iter()
                            .find(|(s, r)| *s == version && btn.contains_rect(*r))
                            .map(|(_, r)| *r)
                            .unwrap_or_else(|| panic!("{screen:?} {lang:?}: `{name}` のボタンに {version} がない: {texts:?}"));
                        assert!(text.bottom() <= sub.top() + 0.5, "{screen:?} {lang:?}: `{name}` {text:?} / {sub:?}");
                        for line in [text, sub] {
                            assert!(
                                btn.left() + 4.0 <= line.left() && line.right() <= btn.right() - 4.0,
                                "{screen:?} {lang:?}: `{name}` text {line:?} overflows button {btn:?}"
                            );
                        }
                        assert!(
                            !btn.intersects(scen_text),
                            "{screen:?} {lang:?}: `{name}` {btn:?} overlaps {scen_label} {scen_text:?}"
                        );
                        assert!(btn.right() <= screen.x && btn.left() >= 0.0, "{screen:?} {lang:?}: `{name}` {btn:?} off screen");
                        btns.push(btn);
                    }
                    // 左から 地方 → シンプル → 架空。どの 2 つも重ならない。
                    assert!(btns[0].right() <= btns[1].left() && btns[1].right() <= btns[2].left(), "{screen:?} {lang:?}: {btns:?}");
                }
            }
        }
    }

    /// 8 陣営の順位表は `844×390` でもパネルの見出し・開始ボタンを画面の外へ押し出さず (表がスクロールする)、
    /// 先頭の陣営から表示される。
    #[test]
    fn nation_select_with_eight_realms_keeps_header_and_footer_on_844x390() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/japan_regions");
        let world = gsg_core::load_from_dir(&root).expect("assets/japan_regions を読み込めること");
        let rows = standings(&world);
        assert_eq!(rows.len(), 8, "8 陣営");
        let titles = bundled_titles(Lang::Ja);
        for screen in [egui::vec2(844.0, 390.0), egui::vec2(740.0, 360.0)] {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let raw = || egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
                ..Default::default()
            };
            let run = |ctx: &egui::Context| {
                ctx.run_ui(raw(), |ui| {
                    let _ = nation_select(
                        ui.ctx(),
                        &world,
                        None,
                        UiMode::Player,
                        Some(WebScenarios { current: WebScenario::JapanRegions, titles: &titles }),
                        false,
                        &LauncherInfo { title: &titles[0], lang: Lang::Ja },
                    );
                })
            };
            let mut first = run(&ctx);
            first.textures_delta.clear();
            let mut out = run(&ctx);
            out.textures_delta.clear();
            let mut texts = Vec::new();
            out.shapes.iter().for_each(|cs| collect_text_rects(&cs.shape, &mut texts));
            let find = |needle: &str| {
                texts
                    .iter()
                    .find(|(s, _)| s == needle)
                    .map(|(_, r)| *r)
                    .unwrap_or_else(|| panic!("missing `{needle}` on {screen:?}: {texts:?}"))
            };
            let head = find("陣営を選択");
            let start = find("開始");
            let first_realm = find(&rows[0].name);
            assert!(head.top() >= 0.0, "{screen:?}: 見出しが画面の上へはみ出す {head:?}");
            assert!(start.bottom() <= screen.y, "{screen:?}: 開始ボタンが画面の下へはみ出す {start:?}");
            assert!(head.bottom() <= first_realm.top() && first_realm.bottom() <= start.top(), "{screen:?}: 表が見出し・フッターに重なる");
        }
    }

    #[test]
    fn end_screen_has_share_button_and_share_modal_renders_summary() {
        let mut world = World::empty([10, 20, 30]);
        world.realms.push(gsg_core::Realm {
            id: RealmId(1),
            tag: "EJP".into(),
            name: "東日本連邦".into(),
            color: [40, 100, 200],
            parent: None,
        });
        let outcome = MatchOutcome {
            winner: Some(RealmId(1)),
            reason: MatchEndReason::LandControl,
            tick: 24 * 5,
        };
        let summary = crate::share::ShareSummary::from_world(
            &world,
            Some(&outcome),
            Some(RealmId(1)),
            Some(std::path::Path::new("assets/prototype")),
        );

        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let end_text = render_texts(&ctx, |c| {
            let _ = end_screen(c, &world, &outcome, Some(RealmId(1)), "日本全土");
        });
        assert!(end_text.contains("結果を共有"), "{end_text}");

        let share_text = render_texts(&ctx, |c| {
            let out = share_modal(c, &world, &summary, None, None, true, false);
            assert!(out.card_rect.is_some());
        });
        assert!(share_text.contains("勝利"), "{share_text}");
        assert!(share_text.contains("X で投稿"), "{share_text}");
        assert!(share_text.contains("画像をコピー"), "{share_text}");
        assert!(share_text.contains("#GrandStrategyEngine"), "{share_text}");
    }
}
