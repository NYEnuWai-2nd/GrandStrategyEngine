//! egui UI: 日本語フォント登録、HUD、内部コンソール、共通の詳細表示ヘルパ。

pub mod console;
pub mod hud;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use gsg_core::{format_rgb_hex, CountryId, ProvinceId, World};

/// 日本語グリフを持つシステムフォント候補 (優先順)。`.ttc` は先頭フェイス (index 0) を使う。
const JAPANESE_FONT_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\YuGothM.ttc",
    r"C:\Windows\Fonts\meiryo.ttc",
    r"C:\Windows\Fonts\msgothic.ttc",
    r"C:\Windows\Fonts\YuGothR.ttc",
    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
];

/// 存在する最初の日本語フォントを egui のフォールバックとして登録する。
///
/// 既定の欧文フォントを優先し、その後ろに日本語フォントを追加するので、
/// ASCII の見た目は変えずに都道府県名・国名・日本語エラーが豆腐にならない。
/// 戻り値は登録したフォントのパス (見つからなければ `None`)。
pub fn install_japanese_fonts(ctx: &egui::Context) -> Option<PathBuf> {
    let (path, bytes) = JAPANESE_FONT_CANDIDATES.iter().find_map(|p| {
        let path = Path::new(p);
        std::fs::read(path).ok().map(|b| (path.to_path_buf(), b))
    })?;

    let mut fonts = egui::FontDefinitions::default();
    let name = "gsg_japanese".to_string();
    fonts
        .font_data
        .insert(name.clone(), Arc::new(egui::FontData::from_owned(bytes)));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(family).or_default().push(name.clone());
    }
    ctx.set_fonts(fonts);
    Some(path)
}

/// 国の表示名 `名前 (TAG)`。
pub fn country_label(world: &World, id: CountryId) -> String {
    world
        .country(id)
        .map_or_else(|| format!("国 {id}"), |c| format!("{} ({})", c.name, c.tag))
}

/// 国の表示色。
pub fn country_color(world: &World, id: CountryId) -> egui::Color32 {
    world.country(id).map_or(egui::Color32::GRAY, |c| {
        egui::Color32::from_rgb(c.color[0], c.color[1], c.color[2])
    })
}

/// プロヴィンス詳細 (コンソール `info` 用のテキスト行)。存在しなければ `None`。
pub fn province_info_lines(world: &World, id: ProvinceId) -> Option<Vec<String>> {
    let p = world.province(id)?;
    if id.0 == 0 {
        return Some(vec![format!("プロヴィンス 0: {} (海域)", p.name)]);
    }
    let owner = world.province_owner(id);
    let state = world.state(p.state_id);
    let mut lines = vec![
        format!("プロヴィンス {}: {}", p.id, p.name),
        format!(
            "  ステート: {} ({})",
            state.map_or("?", |s| s.name.as_str()),
            p.state_id
        ),
        format!("  所有国: {}", country_label(world, owner)),
    ];
    if p.controller != owner {
        lines.push(format!("  占領国: {} [占領中]", country_label(world, p.controller)));
    } else {
        lines.push(format!("  占領国: {}", country_label(world, p.controller)));
    }
    lines.push(format!("  RGB: {} {:?}", format_rgb_hex(&p.rgb), p.rgb));
    Some(lines)
}

/// 色見本付きのラベルを 1 行描く。
pub fn color_swatch(ui: &mut egui::Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
    ui.painter().rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(1.0, egui::Color32::from_black_alpha(160)),
        egui::StrokeKind::Inside,
    );
}

/// 「占領中」バッジ。
pub fn occupied_badge(ui: &mut egui::Ui) {
    egui::Frame::new()
        .fill(egui::Color32::from_rgb(150, 30, 30))
        .corner_radius(3.0)
        .inner_margin(egui::Margin::symmetric(4, 0))
        .show(ui, |ui| {
            ui.label(egui::RichText::new("占領中").color(egui::Color32::WHITE).small().strong());
        });
}
