//! egui UI: 日本語フォント登録、HUD、内部コンソール、共通の詳細表示ヘルパ。

pub mod anchors;
pub mod battles;
pub mod brand;
pub mod breakdown;
pub mod buildings;
pub mod console;
pub mod country_labels;
pub mod diplomacy;
pub mod diplomacy_map;
pub mod errors;
pub mod guide;
pub mod gfx;
pub mod hud;
pub mod icons;
pub mod inspect;
pub mod landmarks;
pub mod loc;
pub mod nation_view;
pub mod outcome;
pub mod peace;
pub mod projects;
pub mod scenario_title;
pub mod screens;
pub mod selection;
pub mod theme;
pub mod units;
pub mod widgets;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use gsg_core::{format_rgb_hex, EdgeKind, Fixed, ProvinceId, ProvinceKind, RealmId, World};

/// UI の表示モード。アプリ層の表示状態で、`World` には持たせない (`state_hash` にも入らない)。
///
/// - `Player` (既定): 内部 ID (`ProvinceId` / `StateId` / `UnitId`)・RGB・国タグ・開発用ボタン・GPU 統計を隠す。
///   コンソール (F1) も開かない。
/// - `Developer`: 従来どおりすべて表示し、上部バーに `state_hash` の短縮表示を足す。
///
/// `--dev` 引数・`F12`・`AppCommand::ToggleDevMode` で切り替える。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiMode {
    #[default]
    Player,
    Developer,
}

impl UiMode {
    pub fn is_developer(self) -> bool {
        self == UiMode::Developer
    }

    pub fn toggled(self) -> Self {
        match self {
            UiMode::Player => UiMode::Developer,
            UiMode::Developer => UiMode::Player,
        }
    }

    /// 表示名。
    pub fn label(self) -> String {
        match self {
            UiMode::Player => loc::t("mode.player", "プレイヤーモード"),
            UiMode::Developer => loc::t("mode.developer", "開発者モード"),
        }
    }
}

/// UI 倍率 (メニュー「表示」の 3 択)。GUI だけの状態で `WorldSave` には保存しない。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiScale {
    #[default]
    X100,
    X125,
    X150,
}

impl UiScale {
    pub const ALL: [UiScale; 3] = [UiScale::X100, UiScale::X125, UiScale::X150];

    /// `egui::Context::set_zoom_factor` に渡す倍率。
    pub fn factor(self) -> f32 {
        match self {
            UiScale::X100 => 1.0,
            UiScale::X125 => 1.25,
            UiScale::X150 => 1.5,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            UiScale::X100 => "100%",
            UiScale::X125 => "125%",
            UiScale::X150 => "150%",
        }
    }
}

/// 小数 1 桁 (0 方向切り捨て) で整形する (`85.1`)。資源・兵力などの表示用。
pub fn format_fixed1(v: Fixed) -> String {
    let tenths = v.raw() / (Fixed::SCALE / 10);
    let sign = if tenths < 0 && tenths / 10 == 0 { "-" } else { "" };
    format!("{sign}{}.{}", tenths / 10, (tenths % 10).abs())
}

/// 割合を百分率の小数 1 桁で整形する (`46.8%`。0 方向切り捨て)。
pub fn format_percent1(ratio: Fixed) -> String {
    let tenths = ratio.raw() * 1000 / Fixed::SCALE;
    format!("{}.{}%", tenths / 10, (tenths % 10).abs())
}

/// tick 数を人間が読みやすい所要時間へ整形する (`2日 5時間` / `6時間` / `3日`)。
pub fn format_duration(ticks: u64, unit: gsg_core::TickUnit) -> String {
    match unit {
        gsg_core::TickUnit::Day => loc::tf("duration.days", "{n}日", &[("n", &ticks.to_string())]),
        gsg_core::TickUnit::Hour => {
            let days = ticks / 24;
            let hours = ticks % 24;
            match (days, hours) {
                (0, h) => loc::tf("duration.hours", "{n}時間", &[("n", &h.to_string())]),
                (d, 0) => loc::tf("duration.days", "{n}日", &[("n", &d.to_string())]),
                (d, h) => loc::tf("duration.days_hours", "{d}日 {h}時間", &[("d", &d.to_string()), ("h", &h.to_string())]),
            }
        }
    }
}

/// 現在の日時を `MM-DD HH:00` (日単位の暦なら `MM-DD`) で返す (ログの `[01-03 12:00]` 用)。
pub fn stamp(world: &World) -> String {
    let d = world.clock().current_date();
    match world.clock().tick_unit {
        gsg_core::TickUnit::Hour => format!("{:02}-{:02} {:02}:00", d.month, d.day, d.hour),
        gsg_core::TickUnit::Day => format!("{:02}-{:02}", d.month, d.day),
    }
}

/// `state_hash` の短縮表示 (上位 32 bit を 8 桁の 16 進数で)。
pub fn short_hash(hash: u64) -> String {
    format!("{:08x}", hash >> 32)
}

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
    // Web 版: 起動時に HTTP で取ってきてメモリ上のファイルとして置く (crate::web)。
    "fonts/ja.otf",
];

/// 存在する最初の日本語フォントを egui のフォールバックとして登録する。
///
/// 既定の欧文フォントを優先し、その後ろに日本語フォントを追加するので、
/// ASCII の見た目は変えずに都道府県名・国名・日本語エラーが豆腐にならない。
/// 戻り値は登録したフォントのパス (見つからなければ `None`)。
pub fn install_japanese_fonts(ctx: &egui::Context) -> Option<PathBuf> {
    let (path, bytes) = JAPANESE_FONT_CANDIDATES.iter().find_map(|p| {
        let path = Path::new(p);
        gsg_core::vfs::read(path).ok().map(|b| (path.to_path_buf(), b))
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

/// エラーとその原因連鎖 (`source()`) を 1 つの文字列にする (重複する文言は省く)。
pub fn error_chain(e: &dyn std::error::Error) -> String {
    let mut msg = e.to_string();
    let mut source = e.source();
    while let Some(s) = source {
        let s_text = s.to_string();
        if !msg.contains(&s_text) {
            msg.push_str(&format!("\n  原因: {s_text}"));
        }
        source = s.source();
    }
    msg
}

/// 国の表示名 `名前 (TAG)`。
pub fn realm_label(world: &World, id: RealmId) -> String {
    world
        .realm(id)
        .map_or_else(|| format!("国 {id}"), |c| format!("{} ({})", c.name, c.tag))
}

/// モードに応じた国の表示名。開発者モードは `名前 (TAG)`、プレイヤーモードは名前だけ。
pub fn realm_display(world: &World, id: RealmId, mode: UiMode) -> String {
    match mode {
        UiMode::Developer => realm_label(world, id),
        UiMode::Player => world
            .realm(id)
            .map_or_else(|| loc::t("realm.unknown", "不明な国"), loc::realm_name_of),
    }
}

/// モードに応じたプロヴィンスの表示名。開発者モードは `名前 (ID)`、プレイヤーモードは名前だけ。
pub fn province_display(world: &World, id: ProvinceId, mode: UiMode) -> String {
    match (world.province(id), mode) {
        (Some(p), UiMode::Developer) => format!("{} ({})", p.name, id),
        (Some(p), UiMode::Player) => loc::province_name_of(p),
        (None, UiMode::Developer) => format!("プロヴィンス {id}"),
        (None, UiMode::Player) => loc::t("place.unknown", "不明な地点"),
    }
}

/// 国の表示色。
pub fn realm_color(world: &World, id: RealmId) -> egui::Color32 {
    world.realm(id).map_or(egui::Color32::GRAY, |c| {
        egui::Color32::from_rgb(c.color[0], c.color[1], c.color[2])
    })
}

/// 国家モードの占領斜線と同じ判定: 陸地で `top_realm(controller) != top_realm(owner)`。
///
/// 宗主国による傀儡国領の駐留 (同じ最上位) は占領扱いにしない。
pub fn is_occupied(world: &World, prov: &gsg_core::Province) -> bool {
    prov.kind == ProvinceKind::Land
        && prov
            .controller
            .is_some_and(|c| !world.same_top_realm(world.province_owner(prov.id), c))
}

/// 数値の内訳を開けるシナリオか (修正値か、M7d-2 の施設の効果がある)。
pub fn has_breakdowns(world: &World) -> bool {
    world.modifiers().is_present() || world.buildings().is_present()
}

/// プロヴィンス種別の表示名。
pub fn province_kind_label(kind: ProvinceKind) -> String {
    match kind {
        ProvinceKind::Land => loc::t("kind.land", "陸地"),
        ProvinceKind::Sea => loc::t("kind.sea", "海域"),
        ProvinceKind::Lake => loc::t("kind.lake", "湖沼"),
        ProvinceKind::Impassable => loc::t("kind.impassable", "通行不可"),
    }
}

/// 直接の所有者と最上位 Realm が異なるときだけ、最上位 Realm を返す (同じなら `None`)。
pub fn suzerain_of(world: &World, owner: RealmId) -> Option<RealmId> {
    let top = world.top_realm(owner);
    (top != owner).then_some(top)
}

/// プロヴィンス詳細 (コンソール `info` 用のテキスト行)。存在しなければ `None`。
pub fn province_info_lines(world: &World, id: ProvinceId) -> Option<Vec<String>> {
    let p = world.province(id)?;
    if id.0 == 0 {
        return Some(vec![format!("プロヴィンス 0: {} (海域)", p.name)]);
    }
    let mut lines = vec![format!(
        "プロヴィンス {}: {} ({})",
        p.id,
        p.name,
        province_kind_label(p.kind)
    )];
    if !p.kind.is_water() {
        if let Some(sid) = p.state_id {
            let state = world.state(sid);
            lines.push(format!(
                "  ステート: {} ({})",
                state.map_or("?", |s| s.name.as_str()),
                sid
            ));
        }
        let owner = world.province_owner(id);
        if p.kind == ProvinceKind::Land || owner.0 != 0 {
            lines.push(format!("  所有国: {}", realm_label(world, owner)));
            if let Some(top) = suzerain_of(world, owner) {
                lines.push(format!("  宗主国: {} (最上位)", realm_label(world, top)));
            }
        }
        if let Some(controller) = p.controller {
            if is_occupied(world, p) {
                lines.push(format!("  占領国: {} [占領中]", realm_label(world, controller)));
            } else {
                lines.push(format!("  占領国: {}", realm_label(world, controller)));
            }
        }
    }
    lines.push(format!("  RGB: {} {:?}", format_rgb_hex(&p.rgb), p.rgb));
    Some(lines)
}

/// 隣接一覧 (コンソール `adj` 用のテキスト行)。存在しない / 海域なら `None`。
pub fn adjacency_lines(world: &World, id: ProvinceId) -> Option<Vec<String>> {
    if id.0 == 0 {
        return None;
    }
    let p = world.province(id)?;
    let edges = world.adjacency().neighbors(id);
    let mut lines = vec![format!("プロヴィンス {}: {} の隣接 {} 件", p.id, p.name, edges.len())];
    for e in edges {
        let name = world.province(e.to).map_or("?", |q| q.name.as_str());
        let kind = match e.kind {
            EdgeKind::Land => "陸路",
            EdgeKind::Strait => "海峡",
            EdgeKind::Canal => "運河",
            EdgeKind::Blocked => "通行止め",
        };
        lines.push(format!("  → {:>5} {:<10} {} ({})  コスト {}", e.to.0, name, kind, e.kind.as_str(), e.cost));
    }
    if edges.is_empty() {
        lines.push("  (隣接なし)".into());
    }
    Some(lines)
}

/// 色見本 (直角の四角と 1 px の枠) を 1 つ描く。
pub fn color_swatch(ui: &mut egui::Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(theme::SWATCH, theme::SWATCH), egui::Sense::hover());
    widgets::paint_swatch(ui.painter(), rect, color, theme::BORDER);
}

/// 「占領中」バッジ (白地・赤枠・赤文字)。
pub fn occupied_badge(ui: &mut egui::Ui) {
    egui::Frame::new()
        .fill(theme::SURFACE_BG)
        .stroke(theme::DANGER_CELL_STROKE)
        .inner_margin(egui::Margin::symmetric(theme::SPACE_XS as i8, 0))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(loc::t("badge.occupied", "占領中")).color(theme::DANGER_TEXT).small());
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_mode_defaults_to_player_and_toggles() {
        assert_eq!(UiMode::default(), UiMode::Player);
        assert_eq!(UiMode::Player.toggled(), UiMode::Developer);
        assert_eq!(UiMode::Developer.toggled(), UiMode::Player);
        assert!(!UiMode::Player.is_developer() && UiMode::Developer.is_developer());
    }

    #[test]
    fn ui_scale_offers_three_choices_with_the_expected_factors() {
        let factors: Vec<f32> = UiScale::ALL.iter().map(|s| s.factor()).collect();
        assert_eq!(factors, vec![1.0, 1.25, 1.5]);
        assert_eq!(UiScale::default(), UiScale::X100);
        assert_eq!(UiScale::X125.label(), "125%");
    }

    #[test]
    fn fixed_and_percent_formatting_truncate_toward_zero() {
        assert_eq!(format_fixed1(Fixed::from_milli(142_599)), "142.5");
        assert_eq!(format_fixed1(Fixed::from_int(60)), "60.0");
        assert_eq!(format_fixed1(Fixed::from_milli(-250)), "-0.2");
        assert_eq!(format_percent1(Fixed::from_milli(468)), "46.8%");
        assert_eq!(format_percent1(Fixed::from_milli(700)), "70.0%");
        assert_eq!(format_percent1(Fixed::ZERO), "0.0%");
    }

    #[test]
    fn short_hash_is_eight_hex_digits_of_the_high_bits() {
        assert_eq!(short_hash(0x1234_5678_9abc_def0), "12345678");
        assert_eq!(short_hash(1), "00000000");
        assert_eq!(short_hash(u64::MAX).len(), 8);
    }

    #[test]
    fn duration_formats_days_and_hours() {
        use gsg_core::TickUnit;
        assert_eq!(format_duration(0, TickUnit::Hour), "0時間");
        assert_eq!(format_duration(5, TickUnit::Hour), "5時間");
        assert_eq!(format_duration(24, TickUnit::Hour), "1日");
        assert_eq!(format_duration(53, TickUnit::Hour), "2日 5時間");
        assert_eq!(format_duration(7, TickUnit::Day), "7日");
    }
}
