//! 終局・敗北時の結果共有 (X Web Intent・投稿文コピー・最終勢力図付き結果カード)。
//!
//! コア (`gsg-core`) には一切依存を追加せず、UI 側で最終勢力図のスナップショットと要約を生成する。

use std::fmt::Write as _;
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex};

use eframe::egui;
use gsg_core::{MapMode, MatchOutcome, ProvinceKind, RealmId, World};

use crate::ui::loc;
use crate::ui::outcome::{self, OutcomeKind, Stance};
use crate::ui::scenario_title::ScenarioTitle;
use crate::ui::screens;

/// Web デモの基本 URL。
pub const DEMO_BASE_URL: &str = "https://nyenuwai-2nd.github.io/GrandStrategyEngine/";
/// 公開リポジトリの URL。
pub const REPO_URL: &str = "https://github.com/NYEnuWai-2nd/GrandStrategyEngine";
/// 公開リポジトリの短縮表記 (共有カード・リンク行用)。
pub const REPO_SHORT: &str = "github.com/NYEnuWai-2nd/GrandStrategyEngine";

const OCEAN_FALLBACK: [u8; 3] = [142, 164, 184];
const COASTLINE_RGB: [u8; 3] = [34, 40, 48];
const BORDER_RGB: [u8; 3] = [24, 24, 24];
const FRONTLINE_RGB: [u8; 3] = [140, 28, 28];

/// 結果カードに表示する 1 陣営の成績。
#[derive(Clone, Debug, PartialEq)]
pub struct ShareStanding {
    pub name: String,
    pub tag: String,
    pub color: [u8; 3],
    pub land: u32,
    pub ratio_text: String,
    pub ratio_01: f32,
    pub units: usize,
    pub is_player: bool,
    pub is_winner: bool,
}

/// M5c: 結果カードの地図に印字する国名 1 つ。座標は地図スナップショットの切り抜き範囲で正規化 (`0..1`)。
#[derive(Clone, Debug, PartialEq)]
pub struct ShareMapLabel {
    pub name: String,
    /// 中心 (切り抜き範囲の横の割合)。
    pub u: f32,
    /// 中心 (切り抜き範囲の縦の割合)。
    pub v: f32,
    /// 時計回りの回転 (ラジアン)。
    pub angle_rad: f32,
    /// 文字の高さ (切り抜き範囲の高さに対する割合)。
    pub uv_height: f32,
    /// 1 字ずつの位置と回転 (地図の上と同じ背骨に沿う配置)。空なら 1 行で描く。
    pub glyphs: Vec<ShareGlyph>,
}

/// 共有カードの国名の 1 字。
#[derive(Clone, Debug, PartialEq)]
pub struct ShareGlyph {
    pub ch: char,
    /// 中心 (切り抜き範囲の割合)。
    pub u: f32,
    pub v: f32,
    /// 時計回りの回転 (ラジアン)。
    pub angle_rad: f32,
}

/// 共有カードの地図ペインには部隊が無いので、文字を地図の上より大きめにする倍率。
pub const SHARE_LABEL_SCALE: f32 = 1.5;
/// 共有カードの国名の文字の大きさの範囲 (px)。
pub const SHARE_LABEL_MIN_PX: f32 = 12.0;
pub const SHARE_LABEL_MAX_PX: f32 = 34.0;
/// これより小さくなる国名 (極小の残党) は出さない (倍率を掛けた生の大きさ、px)。
pub const SHARE_LABEL_CUTOFF_PX: f32 = 7.5;

/// 地図の画像を `image_h` px の高さで描くときの国名の文字の大きさ。小さすぎれば `None`。
pub fn share_label_px(label: &ShareMapLabel, image_h: f32) -> Option<f32> {
    let raw = label.uv_height * image_h * SHARE_LABEL_SCALE;
    (raw >= SHARE_LABEL_CUTOFF_PX).then(|| raw.clamp(SHARE_LABEL_MIN_PX, SHARE_LABEL_MAX_PX))
}

/// Web 版の 1200×630 カードで地図を描く高さの目安 (640×400 の枠に 4 px の余白で内接、px)。
pub const SHARE_CARD_MAP_H: f32 = 392.0;
/// 同じく地図を描く幅の上限 (px)。
pub const SHARE_CARD_MAP_W: f32 = 632.0;
/// 国名の配置を決めるときの地図の高さ (px。共有モーダルの地図の大きさの目安)。
pub const SHARE_LAYOUT_MAP_H: f32 = 220.0;

/// 共有モーダル (Native) のように地図を小さく描くときの国名の大きさ。出すかどうかと大きさの比は
/// 1200×630 のカード ([`SHARE_CARD_MAP_H`]) と同じにし、`image_h` に縮めても 12 px は下回らない。
pub fn share_label_px_scaled(label: &ShareMapLabel, image_h: f32) -> Option<f32> {
    share_label_px(label, SHARE_CARD_MAP_H).map(|px| (px * image_h / SHARE_CARD_MAP_H).max(SHARE_LABEL_MIN_PX))
}

/// X 共有文・結果カードの描画に使う対局サマリ。
#[derive(Clone, Debug, PartialEq)]
pub struct ShareSummary {
    pub headline: String,
    pub accent: [u8; 3],
    pub subtitle: String,
    /// シナリオの名前とバージョン (`日本 8 地方 v1.0`)。
    pub scenario_name: String,
    pub winner_name: Option<String>,
    pub player_name: Option<String>,
    pub player_tag: Option<String>,
    pub player_ratio: Option<String>,
    pub elapsed_days: u64,
    /// 経過日数の行・カードの注記に出す結果ラベル (`完全制圧（312 日）`)。
    pub result_label: String,
    pub kind: OutcomeKind,
    pub stance: Stance,
    /// 全土の呼び名 (`日本全土` / `全土`)。
    pub territory: String,
    /// 勝者の支配率 (`62.3%`)。
    pub winner_ratio: Option<String>,
    pub final_date: String,
    pub demo_url: String,
    pub standings: Vec<ShareStanding>,
    /// M5c: 最終勢力図に印字する国名 ([`ShareCardState::new`] が地図の切り抜きに合わせて入れる)。
    pub map_labels: Vec<ShareMapLabel>,
}

/// 最終勢力図のオフスクリーン RGBA スナップショット。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapSnapshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// 元の地図から切り抜いた範囲 (画素、両端を含む `[x0, y0, x1, y1]`)。国名の位置合わせに使う。
    pub crop: [u32; 4],
}

#[cfg(not(target_arch = "wasm32"))]
pub type PendingShot = (Arc<Mutex<Option<Arc<egui::ColorImage>>>>, egui::Rect, f32);

/// 共有モーダルの表示状態と地図スナップショット。
pub struct ShareCardState {
    pub summary: ShareSummary,
    pub map: MapSnapshot,
    pub map_tex: Option<egui::TextureHandle>,
    pub card_rect: Option<egui::Rect>,
    /// 直近の操作結果 (`true` = エラー)。モーダル内にもそのまま表示する。
    pub status: Option<(String, bool)>,
    #[cfg(not(target_arch = "wasm32"))]
    pub pending_shot: Option<PendingShot>,
}

impl ShareCardState {
    pub fn new(
        world: &World,
        outcome: Option<&MatchOutcome>,
        player: Option<RealmId>,
        assets_dir: Option<&Path>,
    ) -> Self {
        let map = MapSnapshot::render_political_map(world, 640, 440);
        let mut summary = ShareSummary::from_world(world, outcome, player, assets_dir);
        summary.map_labels = map.labels_for(world);
        Self {
            summary,
            map,
            map_tex: None,
            card_rect: None,
            status: None,
            #[cfg(not(target_arch = "wasm32"))]
            pending_shot: None,
        }
    }
}

impl ShareSummary {
    /// 現在の `World` と終局情報から共有サマリを組み立てる (`outcome == None` は脱落敗北画面)。
    pub fn from_world(
        world: &World,
        outcome: Option<&MatchOutcome>,
        player: Option<RealmId>,
        assets_dir: Option<&Path>,
    ) -> Self {
        let scenario_name = ScenarioTitle::current(world, assets_dir).name_with_version();
        // `assets/japan_regions` が Web の既定。ほかの 2 つはハッシュで指す。
        let demo_url = match outcome::bundled_scenario(assets_dir) {
            Some(crate::ui::screens::WebScenario::Fictional) => format!("{DEMO_BASE_URL}#fictional"),
            Some(crate::ui::screens::WebScenario::JapanRegions) => DEMO_BASE_URL.to_string(),
            Some(crate::ui::screens::WebScenario::Simple) | None => format!("{DEMO_BASE_URL}#simple"),
        };

        let territory = outcome::territory_label(assets_dir);
        let report = outcome::classify(world, outcome, player, &territory);
        let (fill, _) = report.colors();
        let winner_id = outcome.and_then(|o| o.winner);

        let winner_name = winner_id.and_then(|w| crate::ui::loc::realm_name(world, w));
        let final_date = world
            .format_datetime()
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string();

        let rows = screens::standings(world);
        let standings: Vec<ShareStanding> = rows
            .into_iter()
            .map(|s| ShareStanding {
                name: s.name,
                tag: world.realm(s.realm).map_or_else(String::new, |r| r.tag.clone()),
                color: [s.color.r(), s.color.g(), s.color.b()],
                land: s.land,
                ratio_text: crate::ui::format_percent1(s.ratio),
                ratio_01: (s.ratio.raw() as f32 / 1000.0).clamp(0.0, 1.0),
                units: s.units,
                is_player: player.is_some_and(|p| world.same_top_realm(s.realm, p)),
                is_winner: winner_id.is_some_and(|w| world.same_top_realm(s.realm, w)),
            })
            .collect();

        let player_top = player.map(|p| world.top_realm(p));
        let player_name = player_top
            .and_then(|p| crate::ui::loc::realm_name(world, p));
        let player_tag = player_top
            .and_then(|p| world.realm(p))
            .map(|r| r.tag.clone());
        let player_ratio = standings
            .iter()
            .find(|s| s.is_player)
            .map(|s| s.ratio_text.clone());

        Self {
            headline: report.headline.clone(),
            accent: [fill.r(), fill.g(), fill.b()],
            subtitle: report.subtitle.clone(),
            scenario_name,
            winner_name,
            player_name,
            player_tag,
            player_ratio,
            elapsed_days: report.days,
            result_label: report.result_label.clone(),
            kind: report.kind,
            stance: report.stance,
            territory: territory.to_string(),
            winner_ratio: report.winner_ratio.clone(),
            final_date,
            demo_url,
            standings,
            map_labels: Vec::new(),
        }
    }

    /// X に投稿する本文 (ハッシュタグ含む、URL は Web Intent の `url=` または末尾に付与)。
    pub fn post_text(&self) -> String {
        let days = self.elapsed_days.to_string();
        let days = days.as_str();
        let scen = self.scenario_name.as_str();
        let terr = self.territory.as_str();
        let top = self.winner_ratio.as_deref().unwrap_or("-");
        let you = self.player_name.as_deref();
        let winner = self.winner_name.as_deref();
        let pct = self.player_ratio.as_deref().unwrap_or("100.0%");
        let body = match (self.kind, self.stance, you, winner) {
            (OutcomeKind::Eliminated, _, Some(p), Some(w)) => {
                loc::tf("share.post.eliminated_winner", "{p}は滅亡…（{days}日 / 勝者: {w} / {scen}）", &[("p", p), ("days", days), ("w", w), ("scen", scen)])
            }
            (OutcomeKind::Eliminated, _, Some(p), None) => {
                loc::tf("share.post.eliminated", "{p}は滅亡…（{days}日で脱落 / {scen}）", &[("p", p), ("days", days), ("scen", scen)])
            }
            (OutcomeKind::TotalConquest, Stance::Win, Some(p), _) => {
                loc::tf("share.post.conquest_win", "{p}で{terr}を統一！完全制圧（{days}日 / {scen}）", &[("p", p), ("terr", terr), ("days", days), ("scen", scen)])
            }
            (OutcomeKind::TotalConquest, _, _, Some(w)) => {
                loc::tf("share.post.conquest_other", "{w}が{terr}を統一！完全制圧（{days}日 / {scen}）", &[("w", w), ("terr", terr), ("days", days), ("scen", scen)])
            }
            (OutcomeKind::TimeLimit, Stance::Win, Some(p), _) => {
                loc::tf("share.post.points_win", "{p}で判定勝ち！（{days}日・支配率 {pct} / {scen}）", &[("p", p), ("days", days), ("pct", pct), ("scen", scen)])
            }
            (OutcomeKind::TimeLimit, Stance::Loss, Some(p), Some(w)) => {
                loc::tf("share.post.points_loss", "{p}で判定負け…（{days}日 / 勝者: {w}（支配率 {top}） / {scen}）", &[("p", p), ("days", days), ("w", w), ("top", top), ("scen", scen)])
            }
            (OutcomeKind::TimeLimit, _, _, Some(w)) => {
                loc::tf("share.post.points_other", "{w}が判定勝ち！（{days}日・支配率 {top} / {scen}）", &[("w", w), ("days", days), ("top", top), ("scen", scen)])
            }
            (_, Stance::Win, Some(p), _) => {
                loc::tf("share.post.win", "{p}で勝利！（支配率 {pct}・{days}日 / {scen}）", &[("p", p), ("pct", pct), ("days", days), ("scen", scen)])
            }
            (_, Stance::Loss, Some(p), Some(w)) => {
                loc::tf("share.post.loss_winner", "{p}で敗北…（{days}日 / 勝者: {w} / {scen}）", &[("p", p), ("days", days), ("w", w), ("scen", scen)])
            }
            (_, Stance::Loss, Some(p), None) => {
                loc::tf("share.post.loss", "{p}で敗北…（{days}日で脱落 / {scen}）", &[("p", p), ("days", days), ("scen", scen)])
            }
            (_, _, _, Some(w)) => {
                loc::tf("share.post.other", "{w}が制覇！（{days}日 / {scen}）", &[("w", w), ("days", days), ("scen", scen)])
            }
            _ => loc::tf("share.post.over", "対局終了（{days}日 / {scen}）", &[("days", days), ("scen", scen)]),
        };
        format!("{body}\n#GrandStrategyEngine")
    }

    /// 「文をコピー」用の文字列 (本文 + デモ URL)。
    pub fn copy_bundle_text(&self) -> String {
        format!("{}\n{}", self.post_text(), self.demo_url)
    }

    /// X Web Intent URL (`https://x.com/intent/tweet?...`) を返す。
    pub fn x_intent_url(&self) -> String {
        format!(
            "https://x.com/intent/tweet?text={}&url={}",
            percent_encode(&self.post_text()),
            percent_encode(&self.demo_url)
        )
    }

    /// 見出しが空のときの見出し (`終局` / `Match Over`)。表示言語に従う。
    pub fn fallback_headline(&self) -> String {
        loc::t("share.fallback_headline", "終局")
    }

    /// 最終勢力図の下の 1 行 (`最終勢力図 · 2030-01-01（完全制圧（312 日））` / `Final Map · …`)。表示言語に従う。
    pub fn map_caption(&self) -> String {
        loc::tf(
            "share.map_caption",
            "最終勢力図 · {date}（{result}）",
            &[("date", &self.final_date), ("result", &self.result_label)],
        )
    }

    /// 勢力順位の見出し (`勢力順位` / `Standings`)。表示言語に従う。
    pub fn standings_title(&self) -> String {
        loc::t("share.standings_title", "勢力順位")
    }

    /// Web 版の 1200×630 Canvas 2D 描画へ渡す JSON (`serde_json` を増やさずに生成)。
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn to_card_json(&self) -> String {
        let hex = |c: [u8; 3]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        let opt_str = |v: &Option<String>| match v {
            Some(s) => format!("\"{}\"", json_escape(s)),
            None => "null".to_string(),
        };
        let mut out = String::with_capacity(512);
        let _ = write!(
            out,
            "{{\"headline\":\"{}\",\"accent\":\"{}\",\"subtitle\":\"{}\",\"scenario_name\":\"{}\",\
             \"player_name\":{},\"player_ratio\":{},\"elapsed_days\":{},\"result_label\":\"{}\",\"final_date\":\"{}\",\
             \"demo_url\":\"{}\",\"repo_short\":\"{}\",\"fallback_headline\":\"{}\",\"map_caption\":\"{}\",\"standings_title\":\"{}\",\"standings\":[",
            json_escape(&self.headline),
            hex(self.accent),
            json_escape(&self.subtitle),
            json_escape(&self.scenario_name),
            opt_str(&self.player_name),
            opt_str(&self.player_ratio),
            self.elapsed_days,
            json_escape(&self.result_label),
            json_escape(&self.final_date),
            json_escape(&self.demo_url),
            json_escape(REPO_SHORT),
            json_escape(&self.fallback_headline()),
            json_escape(&self.map_caption()),
            json_escape(&self.standings_title()),
        );
        for (i, s) in self.standings.iter().take(5).enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"name\":\"{}\",\"color\":\"{}\",\"land\":{},\"ratio_text\":\"{}\",\
                 \"ratio_01\":{:.4},\"units\":{},\"is_player\":{},\"is_winner\":{}}}",
                json_escape(&s.name),
                hex(s.color),
                s.land,
                json_escape(&s.ratio_text),
                s.ratio_01,
                s.units,
                s.is_player,
                s.is_winner,
            );
        }
        out.push_str("],\"map_labels\":[");
        for (i, l) in self.map_labels.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(
                out,
                "{{\"name\":\"{}\",\"u\":{:.5},\"v\":{:.5},\"a\":{:.5},\"h\":{:.5},\"g\":[",
                json_escape(&l.name),
                l.u,
                l.v,
                l.angle_rad,
                l.uv_height,
            );
            for (k, g) in l.glyphs.iter().enumerate() {
                if k > 0 {
                    out.push(',');
                }
                let _ = write!(
                    out,
                    "{{\"c\":\"{}\",\"u\":{:.5},\"v\":{:.5},\"a\":{:.5}}}",
                    json_escape(&g.ch.to_string()),
                    g.u,
                    g.v,
                    g.angle_rad
                );
            }
            out.push_str("]}");
        }
        out.push_str("]}");
        out
    }
}

impl MapSnapshot {
    /// 地図の国名ラベル (`ui::country_labels`) を、このスナップショットの切り抜き範囲に置く。地図の上と同じ規則
    /// (自国の陸の主な塊に沿う・字間・必ず横書き・陸に入りきらない国名は出さない) で配置する。
    /// 中心が切り抜きの外に出るものは落とす。
    pub fn labels_for(&self, world: &World) -> Vec<ShareMapLabel> {
        let (mw, mh) = (world.map_width as f32, world.map_height as f32);
        if mw <= 0.0 || mh <= 0.0 {
            return Vec::new();
        }
        let [x0, y0, x1, y1] = self.crop.map(|v| v as f32);
        let (cw, ch) = (x1 - x0 + 1.0, y1 - y0 + 1.0);
        // 配置は共有モーダルの地図の大きさ (高さ `SHARE_LAYOUT_MAP_H`) で決め、カードではそのまま拡大する
        // (小さく描くモーダルでも 12 px の字が重ならず、カードでは字も間隔も大きくなる)。
        let card_scale = (SHARE_CARD_MAP_W / cw).min(SHARE_CARD_MAP_H / ch);
        let grow = SHARE_CARD_MAP_H / SHARE_LAYOUT_MAP_H;
        let scale = card_scale / grow;
        // 周期のある軸では、中心を切り抜きの範囲へ寄せる (字は中心からの相対で置く)。
        let into = |v: f32, lo: f32, size: f32, wrap: bool| if wrap { lo + (v - lo).rem_euclid(size) } else { v };
        crate::ui::country_labels::labels_at_scale(world, scale, SHARE_LABEL_MAX_PX / grow)
            .into_iter()
            .filter_map(|l| {
                let ax = into(l.anchor[0] / scale, x0, mw, world.wrap_x);
                let ay = into(l.anchor[1] / scale, y0, mh, world.wrap_y);
                let (u, v) = ((ax - x0) / cw, (ay - y0) / ch);
                if !((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v)) {
                    return None;
                }
                let glyphs = l
                    .glyphs
                    .iter()
                    .map(|g| ShareGlyph {
                        ch: g.ch,
                        u: u + (g.pos[0] - l.anchor[0]) / scale / cw,
                        v: v + (g.pos[1] - l.anchor[1]) / scale / ch,
                        angle_rad: g.angle,
                    })
                    .collect();
                Some(ShareMapLabel {
                    angle_rad: l.glyphs.first().map_or(0.0, |g| g.angle),
                    // カードでは `h × 地図の高さ × 1.5` px で描くので、置いた大きさになるよう割り戻す。
                    uv_height: l.px * grow / (SHARE_LABEL_SCALE * ch * card_scale),
                    name: l.name,
                    u,
                    v,
                    glyphs,
                })
            })
            .collect()
    }

    /// 現在の `World` から最終勢力図 (`MapMode::Country` + 占領斜線 + 国境/前線) の縮小 RGBA を生成する。
    pub fn render_political_map(world: &World, max_w: u32, max_h: u32) -> Self {
        let mw = world.map_width as usize;
        let mh = world.map_height as usize;
        let max_w = max_w.max(64);
        let max_h = max_h.max(64);
        if mw == 0 || mh == 0 || world.id_grid.len() != mw * mh {
            return solid_ocean_snapshot(160, 110, OCEAN_FALLBACK, [0, 0, (mw.max(1) - 1) as u32, (mh.max(1) - 1) as u32]);
        }

        let mut is_land = vec![false; world.provinces.len()];
        for p in &world.provinces {
            if p.id.0 != 0 && p.kind == ProvinceKind::Land {
                if let Some(slot) = is_land.get_mut(usize::from(p.id.0)) {
                    *slot = true;
                }
            }
        }

        let mut min_x = mw;
        let mut max_x = 0usize;
        let mut min_y = mh;
        let mut max_y = 0usize;
        for y in 0..mh {
            let row = &world.id_grid[y * mw..(y + 1) * mw];
            for (x, &pid) in row.iter().enumerate() {
                if is_land.get(usize::from(pid)).copied().unwrap_or(false) {
                    min_x = min_x.min(x);
                    max_x = max_x.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
        if min_x > max_x || min_y > max_y {
            min_x = 0;
            max_x = mw - 1;
            min_y = 0;
            max_y = mh - 1;
        }

        let raw_w = max_x - min_x + 1;
        let raw_h = max_y - min_y + 1;
        let pad_x = (raw_w * 7 / 100).max(4);
        let pad_y = (raw_h * 7 / 100).max(4);
        let x0 = min_x.saturating_sub(pad_x);
        let x1 = (max_x + pad_x).min(mw - 1);
        let y0 = min_y.saturating_sub(pad_y);
        let y1 = (max_y + pad_y).min(mh - 1);
        let crop_w = (x1 - x0 + 1) as f32;
        let crop_h = (y1 - y0 + 1) as f32;

        let scale = (max_w as f32 / crop_w).min(max_h as f32 / crop_h);
        let out_w = ((crop_w * scale).round() as u32).clamp(32, max_w);
        let out_h = ((crop_h * scale).round() as u32).clamp(32, max_h);
        let ow = out_w as usize;
        let oh = out_h as usize;

        let primary_lut = world.build_primary_lut(MapMode::Country);
        let secondary_lut = world.build_secondary_lut();
        let hierarchy_lut = world.build_hierarchy_lut();
        // 海の色は表示用の `MAP_BG` (`world.sea_rgb` は県 ID の識別色で、暗い紺になるので使わない)。
        let sea_rgb = {
            let c = crate::ui::theme::MAP_BG;
            [c.r(), c.g(), c.b()]
        };

        let mut out_pids = vec![0u16; ow * oh];
        let mut rgba = vec![0u8; ow * oh * 4];

        for oy in 0..oh {
            let sy = (y0 + (oy * (y1 - y0 + 1)) / oh).min(mh - 1);
            for ox in 0..ow {
                let sx = (x0 + (ox * (x1 - x0 + 1)) / ow).min(mw - 1);
                let pid = world.id_grid[sy * mw + sx];
                let idx = oy * ow + ox;
                out_pids[idx] = pid;

                let rgb = if !is_land.get(usize::from(pid)).copied().unwrap_or(false) {
                    sea_rgb
                } else {
                    let li = usize::from(pid) * 4;
                    let occupied = primary_lut.get(li + 3).copied().unwrap_or(0) > 0;
                    if occupied && (ox + oy) % 6 < 2 {
                        [
                            secondary_lut.get(li).copied().unwrap_or(sea_rgb[0]),
                            secondary_lut.get(li + 1).copied().unwrap_or(sea_rgb[1]),
                            secondary_lut.get(li + 2).copied().unwrap_or(sea_rgb[2]),
                        ]
                    } else {
                        [
                            primary_lut.get(li).copied().unwrap_or(sea_rgb[0]),
                            primary_lut.get(li + 1).copied().unwrap_or(sea_rgb[1]),
                            primary_lut.get(li + 2).copied().unwrap_or(sea_rgb[2]),
                        ]
                    }
                };

                let px = idx * 4;
                rgba[px] = rgb[0];
                rgba[px + 1] = rgb[1];
                rgba[px + 2] = rgb[2];
                rgba[px + 3] = 255;
            }
        }

        // 縮小先空間で 1 px の海岸線・国境・前線を上書きする。
        let owner_of = |pid: u16| -> u16 { hierarchy_lut.get(usize::from(pid) * 4 + 1).copied().unwrap_or(0) };
        let ctrl_of = |pid: u16| -> u16 { hierarchy_lut.get(usize::from(pid) * 4 + 2).copied().unwrap_or(0) };

        for oy in 0..oh {
            for ox in 0..ow {
                let idx = oy * ow + ox;
                let pid = out_pids[idx];
                if !is_land.get(usize::from(pid)).copied().unwrap_or(false) {
                    continue;
                }
                let my_owner = owner_of(pid);
                let my_ctrl = ctrl_of(pid);
                let mut coast = false;
                let mut border = false;
                let mut frontline = false;

                let neighbors = [
                    ox.checked_sub(1).map(|nx| oy * ow + nx),
                    (ox + 1 < ow).then_some(oy * ow + ox + 1),
                    oy.checked_sub(1).map(|ny| ny * ow + ox),
                    (oy + 1 < oh).then_some((oy + 1) * ow + ox),
                ];
                for n in neighbors.into_iter().flatten() {
                    let npid = out_pids[n];
                    if !is_land.get(usize::from(npid)).copied().unwrap_or(false) {
                        coast = true;
                        break;
                    }
                    if owner_of(npid) != my_owner {
                        border = true;
                    } else if ctrl_of(npid) != my_ctrl {
                        frontline = true;
                    }
                }

                let line = if coast {
                    Some(COASTLINE_RGB)
                } else if border {
                    Some(BORDER_RGB)
                } else if frontline {
                    Some(FRONTLINE_RGB)
                } else {
                    None
                };
                if let Some(c) = line {
                    let px = idx * 4;
                    rgba[px] = c[0];
                    rgba[px + 1] = c[1];
                    rgba[px + 2] = c[2];
                }
            }
        }

        Self { width: out_w, height: out_h, rgba, crop: [x0 as u32, y0 as u32, x1 as u32, y1 as u32] }
    }
}

fn solid_ocean_snapshot(width: u32, height: u32, rgb: [u8; 3], crop: [u32; 4]) -> MapSnapshot {
    let count = (width as usize).saturating_mul(height as usize);
    let mut rgba = Vec::with_capacity(count * 4);
    for _ in 0..count {
        rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    MapSnapshot { width, height, rgba, crop }
}

/// ウィンドウ全画面キャプチャから指定矩形 (`pt` + `pixels_per_point`) を切り出して PNG へ変換する。
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn crop_and_encode_png(img: &egui::ColorImage, rect_pts: egui::Rect, ppp: f32) -> Result<Vec<u8>, String> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};

    let [img_w, img_h] = img.resolution();
    let scale = ppp.max(0.5);
    let x0 = ((rect_pts.left() * scale).floor().max(0.0) as usize).min(img_w);
    let y0 = ((rect_pts.top() * scale).floor().max(0.0) as usize).min(img_h);
    let x1 = ((rect_pts.right() * scale).ceil().max(0.0) as usize).min(img_w);
    let y1 = ((rect_pts.bottom() * scale).ceil().max(0.0) as usize).min(img_h);
    if x1 <= x0 || y1 <= y0 {
        return Err(loc::t("share.err.crop_empty", "切り出し領域が空です"));
    }

    let cw = x1 - x0;
    let ch = y1 - y0;
    let raw = img.as_raw();
    let mut cropped = Vec::with_capacity(cw * ch * 4);
    for y in y0..y1 {
        let start = (y * img_w + x0) * 4;
        let end = start + cw * 4;
        cropped.extend_from_slice(&raw[start..end]);
    }

    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&cropped, cw as u32, ch as u32, ExtendedColorType::Rgba8)
        .map_err(|e| loc::tf("share.err.png", "PNG エンコードに失敗しました: {error}", &[("error", &e.to_string())]))?;
    Ok(out)
}

/// RFC 3986 unreserved (`A-Z a-z 0-9 - . _ ~`) 以外の UTF-8 バイト列を `%XX` へエンコードする。
pub fn percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gsg_core::{Fixed, MatchEndReason, Province, Realm, State, StateId};

    fn fixture_world() -> World {
        let mut world = World::empty([10, 20, 30]);
        world.scenario.display = Some(gsg_core::ScenarioDisplay {
            name: "テスト用シナリオ".into(),
            version: Some("1.0".into()),
            category: Some(gsg_core::ScenarioCategory::Light),
            sea_color: None,
        });
        world.realms.push(Realm {
            id: RealmId(1),
            tag: "EJP".into(),
            name: "東日本連邦".into(),
            color: [40, 100, 200],
            parent: None,
        });
        world.realms.push(Realm {
            id: RealmId(2),
            tag: "WJP".into(),
            name: "西日本連合".into(),
            color: [200, 60, 50],
            parent: None,
        });
        world.states.push(State {
            id: StateId(1),
            name: "関東".into(),
            owner: RealmId(1),
            color: [40, 100, 200],
            provinces: vec![gsg_core::ProvinceId(1)],
        });
        world.states.push(State {
            id: StateId(2),
            name: "関西".into(),
            owner: RealmId(2),
            color: [200, 60, 50],
            provinces: vec![gsg_core::ProvinceId(2)],
        });
        world.provinces.push(Province {
            id: gsg_core::ProvinceId(1),
            name: "東京".into(),
            rgb: [1, 0, 0],
            kind: ProvinceKind::Land,
            state_id: Some(StateId(1)),
            controller: Some(RealmId(1)),
        });
        world.provinces.push(Province {
            id: gsg_core::ProvinceId(2),
            name: "大阪".into(),
            rgb: [2, 0, 0],
            kind: ProvinceKind::Land,
            state_id: Some(StateId(2)),
            controller: Some(RealmId(2)),
        });
        world.map_width = 16;
        world.map_height = 8;
        let mut grid = vec![0u16; 16 * 8];
        for y in 2..6 {
            for x in 2..8 {
                grid[y * 16 + x] = 1;
            }
            for x in 8..14 {
                grid[y * 16 + x] = 2;
            }
        }
        world.id_grid = grid;
        world
    }

    #[test]
    fn percent_encode_and_x_intent_url_encode_japanese_and_url() {
        assert_eq!(percent_encode("abc-123_~."), "abc-123_~.");
        assert_eq!(percent_encode("勝利！\n"), "%E5%8B%9D%E5%88%A9%EF%BC%81%0A");

        let world = fixture_world();
        let outcome = MatchOutcome {
            winner: Some(RealmId(1)),
            reason: MatchEndReason::LandControl,
            tick: 24 * 12,
        };
        let summary = ShareSummary::from_world(
            &world,
            Some(&outcome),
            Some(RealmId(1)),
            Some(Path::new("assets/prototype")),
        );
        let url = summary.x_intent_url();
        assert!(url.starts_with("https://x.com/intent/tweet?text="), "{url}");
        assert!(url.contains("&url=https%3A%2F%2F"), "{url}");
        assert!(!url.contains(' '), "スペースは %20 になる: {url}");
        assert!(url.contains("%23GrandStrategyEngine"), "{url}");
    }

    #[test]
    fn share_summary_covers_victory_defeat_eliminated_and_spectate() {
        let world = fixture_world();

        let win = MatchOutcome {
            winner: Some(RealmId(1)),
            reason: MatchEndReason::LandControl,
            tick: 24 * 10,
        };
        let s_win = ShareSummary::from_world(&world, Some(&win), Some(RealmId(1)), Some(Path::new("assets/prototype")));
        assert_eq!(s_win.headline, "勝利");
        assert!(s_win.post_text().contains("東日本連邦で勝利！"), "{}", s_win.post_text());
        assert_eq!(s_win.demo_url, format!("{DEMO_BASE_URL}#simple"));

        let s_lose = ShareSummary::from_world(
            &world,
            Some(&win),
            Some(RealmId(2)),
            Some(Path::new("assets/examples/fictional_continent")),
        );
        assert_eq!(s_lose.headline, "敗北");
        assert!(s_lose.post_text().contains("勝者: 東日本連邦"), "{}", s_lose.post_text());
        assert!(s_lose.post_text().contains("テスト用シナリオ v1.0"), "名前はフォルダではなくデータから: {}", s_lose.post_text());
        assert_eq!(s_lose.demo_url, format!("{DEMO_BASE_URL}#fictional"));
        let s_regions = ShareSummary::from_world(&world, Some(&win), Some(RealmId(1)), Some(Path::new("assets/japan_regions")));
        assert_eq!(s_regions.demo_url, DEMO_BASE_URL, "日本 8 地方が Web の既定");
        assert_eq!(s_regions.scenario_name, "テスト用シナリオ v1.0");
        // `display` の無いシナリオはフォルダ名だけ。
        let mut plain = fixture_world();
        plain.scenario.display = None;
        let s_backup = ShareSummary::from_world(&plain, Some(&win), Some(RealmId(1)), Some(Path::new("mods/japan_regions_backup")));
        assert_eq!(s_backup.demo_url, format!("{DEMO_BASE_URL}#simple"));
        assert_eq!(s_backup.scenario_name, "japan_regions_backup");

        let s_elim = ShareSummary::from_world(&world, None, Some(RealmId(2)), None);
        assert_eq!(s_elim.headline, "滅亡");
        assert!(s_elim.post_text().contains("西日本連合は滅亡…"), "{}", s_elim.post_text());
        assert_eq!(s_elim.result_label, "滅亡（0 日）");

        let s_spec = ShareSummary::from_world(&world, Some(&win), None, None);
        assert_eq!(s_spec.headline, "決着");
        assert!(s_spec.post_text().contains("東日本連邦が制覇！"), "{}", s_spec.post_text());
        assert_eq!(s_spec.standings.len(), 2);
        assert!(s_spec.standings.iter().all(|r| Fixed::from_int(0).raw() == 0 && !r.ratio_text.is_empty()));
    }

    /// 英語表示のとき、見出し・副題・結果ラベル・投稿文・カード JSON が英語になる (陣営名などシナリオのデータは原文のまま)。
    #[test]
    fn share_summary_is_english_when_the_language_is_english() {
        use crate::ui::loc::{set_active, Lang};
        let table = std::collections::BTreeMap::from([("scenario.name".to_string(), "Test Scenario".to_string())]);
        set_active(Lang::En, &std::sync::Arc::new(table));
        let mut world = fixture_world();
        world.scenario.rules.max_days = Some(900);
        let proto = Some(Path::new("assets/prototype"));
        let win = MatchOutcome { winner: Some(RealmId(1)), reason: MatchEndReason::LandControl, tick: 24 * 10 };
        let s = ShareSummary::from_world(&world, Some(&win), Some(RealmId(1)), proto);
        assert_eq!(s.headline, "Victory");
        assert!(s.post_text().starts_with("Playing 東日本連邦, won!"), "{}", s.post_text());
        assert!(s.post_text().ends_with("Test Scenario v1.0)\n#GrandStrategyEngine"), "{}", s.post_text());
        let lose = ShareSummary::from_world(&world, Some(&win), Some(RealmId(2)), proto);
        assert_eq!(lose.headline, "Defeat");
        assert!(lose.post_text().contains("defeated") && lose.post_text().contains("Winner:"), "{}", lose.post_text());
        assert!(lose.post_text().contains("東日本連邦"), "{}", lose.post_text());
        let elim = ShareSummary::from_world(&world, None, Some(RealmId(2)), None);
        assert_eq!(elim.headline, "Eliminated");
        assert_eq!(elim.result_label, "Eliminated (0 days)");
        let judged = MatchOutcome { winner: Some(RealmId(1)), reason: MatchEndReason::TimeLimit, tick: 24 * 900 };
        let pts = ShareSummary::from_world(&world, Some(&judged), Some(RealmId(1)), proto);
        assert_eq!(pts.headline, "Won on Points");
        assert!(pts.post_text().contains("Test Scenario v1.0"), "{}", pts.post_text());
        let spec = ShareSummary::from_world(&world, Some(&win), None, proto);
        assert_eq!(spec.headline, "Match Over");
        assert!(spec.to_card_json().contains("\"headline\":\"Match Over\""), "{}", spec.to_card_json());
        for text in [&s.subtitle, &s.result_label, &s.post_text(), &lose.subtitle, &pts.subtitle, &pts.result_label, &spec.subtitle] {
            let stripped = text.replace("東日本連邦", "").replace("西日本連合", "");
            assert!(stripped.chars().all(|c| c.is_ascii() || c == '—' || c == '…'), "日本語が残っている: {text}");
        }
        set_active(Lang::Ja, &std::sync::Arc::default());
    }

    #[test]
    fn share_summary_reports_total_conquest_and_time_limit_outcomes() {
        let mut world = fixture_world();
        world.scenario.rules.max_days = Some(900);
        let proto = Some(Path::new("assets/prototype"));

        // 判定 (期限): 東日本連邦が 1 位 (同率は ID の小さい方)。
        let judged = MatchOutcome { winner: Some(RealmId(1)), reason: MatchEndReason::TimeLimit, tick: 24 * 900 };
        let win = ShareSummary::from_world(&world, Some(&judged), Some(RealmId(1)), proto);
        assert_eq!(win.headline, "判定勝ち");
        assert_eq!(win.subtitle, "期限（900 日）に達し、支配率 1 位（50.0%）で勝利");
        assert_eq!(win.result_label, "判定勝ち（900 日・支配率 50.0%）");
        assert_eq!(win.post_text(), "東日本連邦で判定勝ち！（900日・支配率 50.0% / テスト用シナリオ v1.0）\n#GrandStrategyEngine");
        let lose = ShareSummary::from_world(&world, Some(&judged), Some(RealmId(2)), proto);
        assert_eq!(lose.headline, "判定負け");
        assert_eq!(
            lose.post_text(),
            "西日本連合で判定負け…（900日 / 勝者: 東日本連邦（支配率 50.0%） / テスト用シナリオ v1.0）\n#GrandStrategyEngine"
        );
        let spec = ShareSummary::from_world(&world, Some(&judged), None, proto);
        assert_eq!(spec.headline, "判定");
        assert!(spec.post_text().starts_with("東日本連邦が判定勝ち！"), "{}", spec.post_text());
        assert!(spec.to_card_json().contains("\"result_label\":\"判定（900 日・首位 50.0%）\""), "{}", spec.to_card_json());

        // 完全制圧: 東日本連邦がすべての陸を支配する。
        world.provinces[2].controller = Some(RealmId(1));
        let total = MatchOutcome { winner: Some(RealmId(1)), reason: MatchEndReason::LandControl, tick: 24 * 312 };
        let win = ShareSummary::from_world(&world, Some(&total), Some(RealmId(1)), proto);
        assert_eq!((win.headline.as_str(), win.subtitle.as_str()), ("完全制圧", "日本全土を統一しました"));
        assert_eq!(win.result_label, "完全制圧（312 日）");
        assert_eq!(
            win.post_text(),
            "東日本連邦で日本全土を統一！完全制圧（312日 / テスト用シナリオ v1.0）\n#GrandStrategyEngine"
        );
        let dead = ShareSummary::from_world(&world, Some(&total), Some(RealmId(2)), proto);
        assert_eq!(dead.headline, "滅亡");
        assert_eq!(dead.post_text(), "西日本連合は滅亡…（312日 / 勝者: 東日本連邦 / テスト用シナリオ v1.0）\n#GrandStrategyEngine");
        let spec = ShareSummary::from_world(&world, Some(&total), None, Some(Path::new("assets/examples/fictional_continent")));
        assert_eq!(spec.headline, "完全制圧");
        assert!(spec.post_text().starts_with("東日本連邦が全土を統一！完全制圧（312日"), "{}", spec.post_text());
    }

    #[test]
    fn share_summary_card_json_escapes_special_chars() {
        let mut world = fixture_world();
        world.realms[1].name = "テスト\"国\\改\n行".to_string();
        let outcome = MatchOutcome {
            winner: Some(RealmId(1)),
            reason: MatchEndReason::Elimination,
            tick: 24,
        };
        let summary = ShareSummary::from_world(&world, Some(&outcome), Some(RealmId(1)), None);
        let json = summary.to_card_json();
        assert!(json.contains(r#"\"国\\改\n行"#), "{json}");
        assert!(!json.contains('\n'), "JSON に生の改行を残さない: {json}");
    }

    #[test]
    fn card_json_labels_follow_the_display_language() {
        let mut world = fixture_world();
        world.realms[1].name = "東日本連邦".to_string();
        let outcome = MatchOutcome { winner: Some(RealmId(1)), reason: MatchEndReason::Elimination, tick: 24 };
        let summary = ShareSummary::from_world(&world, Some(&outcome), Some(RealmId(1)), None);
        let field = |json: &str, k: &str| {
            let v: serde_json::Value = serde_json::from_str(json).expect("正しい JSON");
            v[k].as_str().unwrap_or_else(|| panic!("`{k}` が文字列で無い: {json}")).to_string()
        };

        // 日本語 (既定)。
        let ja = summary.to_card_json();
        assert_eq!(field(&ja, "fallback_headline"), "終局");
        assert_eq!(field(&ja, "standings_title"), "勢力順位");
        assert_eq!(
            field(&ja, "map_caption"),
            format!("最終勢力図 · {}（{}）", summary.final_date, summary.result_label)
        );

        // 英語。
        loc::set_active(loc::Lang::En, &std::sync::Arc::new(std::collections::BTreeMap::new()));
        let en = summary.to_card_json();
        loc::set_active(loc::Lang::Ja, &std::sync::Arc::new(std::collections::BTreeMap::new()));
        assert_eq!(field(&en, "fallback_headline"), "Match Over");
        assert_eq!(field(&en, "standings_title"), "Standings");
        assert_eq!(
            field(&en, "map_caption"),
            format!("Final Map · {} ({})", summary.final_date, summary.result_label)
        );
        // 既存のフィールドはそのまま。
        assert_eq!(field(&en, "headline"), summary.headline);
        assert_eq!(field(&en, "demo_url"), summary.demo_url);
        assert!(en.contains(&format!("\"repo_short\":\"{REPO_SHORT}\"")), "{en}");
        assert!(ja.contains(&format!("\"repo_short\":\"{REPO_SHORT}\"")), "{ja}");
    }

    /// i18n Step 3: 英語の共有カードは、順位表・本文・地図の国名ラベルがシナリオの英語名 (`loc/en.json`) になる。
    /// 表示言語は World に入らない (state_hash は変わらない)。
    #[test]
    fn english_share_card_uses_scenario_english_names_for_standings_text_and_map_labels() {
        use crate::ui::loc::{self, Lang};
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype");
        let world = gsg_core::load_from_dir(&root).expect("prototype を読み込めること");
        let hash = (world.state_hash(), world.data_hash());
        let ejp = world.realm_by_tag("EJP").unwrap();
        let outcome = MatchOutcome { winner: Some(ejp), reason: MatchEndReason::LandControl, tick: 24 * 312 };

        loc::set_active(Lang::Ja, &std::sync::Arc::default());
        let ja = ShareCardState::new(&world, Some(&outcome), Some(ejp), Some(&root));
        assert!(ja.summary.standings.iter().any(|s| s.name == "東日本連邦"));
        assert_eq!(ja.summary.player_name.as_deref(), Some("東日本連邦"));
        assert!(ja.summary.map_labels.iter().any(|l| l.name == "東日本連邦"));

        let table = std::sync::Arc::new(loc::load_scenario_loc(&root, Lang::En).expect("loc/en.json"));
        loc::set_active(Lang::En, &table);
        let en = ShareCardState::new(&world, Some(&outcome), Some(ejp), Some(&root));
        loc::set_active(Lang::Ja, &std::sync::Arc::default());
        let names: Vec<&str> = en.summary.standings.iter().map(|s| s.name.as_str()).collect();
        for want in ["East Japan", "Central Japan", "West Japan", "Kyushu"] {
            assert!(names.contains(&want), "順位表に `{want}`: {names:?}");
        }
        assert_eq!(en.summary.player_name.as_deref(), Some("East Japan"));
        assert_eq!(en.summary.winner_name.as_deref(), Some("East Japan"));
        assert!(en.summary.map_labels.iter().any(|l| l.name == "East Japan"), "地図に英語の国名: {:?}", en.summary.map_labels.iter().map(|l| &l.name).collect::<Vec<_>>());
        for l in &en.summary.map_labels {
            assert!(l.name.is_ascii(), "{l:?}");
            assert_eq!(l.glyphs.len(), l.name.chars().count(), "{l:?}");
        }
        let json = en.summary.to_card_json();
        assert!(json.contains("East Japan") && !json.contains("東日本連邦"), "{json}");
        assert_eq!((world.state_hash(), world.data_hash()), hash, "言語は World に入らない");
    }

    /// M5c: 共有カードの地図に国名が載る (切り抜き範囲の座標で、JSON にも出る)。
    #[test]
    fn share_card_carries_country_labels_in_crop_coordinates_and_json() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/prototype");
        let world = gsg_core::load_from_dir(&root).expect("prototype を読み込めること");
        let card = ShareCardState::new(&world, None, None, Some(&root));
        let labels = &card.summary.map_labels;
        // 陸に入りきらない国名は出さない (共有モーダルの大きさで配置するので、小さな陣営は省かれることがある)。
        assert!(labels.iter().any(|l| l.name == "東日本連邦"), "大きな陣営の国名は出る: {labels:?}");
        for l in labels {
            assert!((0.0..=1.0).contains(&l.u) && (0.0..=1.0).contains(&l.v), "{l:?}");
            assert!(l.uv_height > 0.0 && l.uv_height < 0.5, "{l:?}");
            // 切り抜きの座標から元の地図の画素へ戻すと、どの字もその陣営の県の上か、自国の岸のすぐ外の海 (他国の陸には載らない)。
            assert_eq!(l.glyphs.len(), l.name.chars().count(), "{l:?}");
            let [x0, y0, x1, y1] = card.map.crop.map(|v| v as f32);
            for g in &l.glyphs {
                let x = x0 + g.u * (x1 - x0 + 1.0);
                let y = y0 + g.v * (y1 - y0 + 1.0);
                let pid = world.pick_province_uv(x / world.map_width as f32, y / world.map_height as f32);
                let holder = world.province(pid).and_then(|p| p.controller).map(|c| world.top_realm(c));
                let name = holder.and_then(|r| world.realm(r)).map(|r| r.name.as_str());
                assert!(name.is_none() || name == Some(l.name.as_str()), "{g:?}: {name:?}");
            }
            // Web の 640×400 枠 (画像の高さ ≈ 392 px) では 12〜34 px で描ける。
            let px = share_label_px(l, 392.0).expect("初期配置ではどの陣営も十分に大きい");
            assert!((SHARE_LABEL_MIN_PX..=SHARE_LABEL_MAX_PX).contains(&px));
        }
        let json: serde_json::Value = serde_json::from_str(&card.summary.to_card_json()).expect("正しい JSON");
        let arr = json["map_labels"].as_array().expect("map_labels の配列");
        assert_eq!(arr.len(), labels.len());
        assert!(arr.iter().all(|l| l["name"].is_string() && l["u"].is_f64() && l["h"].is_f64()));
        assert!(arr.iter().all(|l| l["g"].as_array().is_some_and(|g| !g.is_empty() && g.iter().all(|c| c["c"].is_string() && c["a"].is_f64()))));
    }

    #[test]
    fn share_label_size_rule_scales_clamps_and_drops_tiny_remnants() {
        let l = |h: f32| ShareMapLabel { name: "国".into(), u: 0.5, v: 0.5, angle_rad: 0.0, uv_height: h, glyphs: Vec::new() };
        assert_eq!(share_label_px(&l(0.01), 400.0), None, "6 px は省く");
        assert_eq!(share_label_px(&l(0.0125), 400.0), Some(12.0), "7.5 px は 12 px へ");
        assert_eq!(share_label_px(&l(0.04), 400.0), Some(24.0));
        assert_eq!(share_label_px(&l(0.2), 400.0), Some(34.0));
        // 小さく描くモーダルでも、出すかどうかはカードと同じ。大きさは縮めるが 12 px 未満にはしない。
        assert_eq!(share_label_px_scaled(&l(0.01), 196.0), None);
        assert_eq!(share_label_px_scaled(&l(0.2), 196.0), Some(17.0));
        assert_eq!(share_label_px_scaled(&l(0.04), 196.0), Some(12.0));
    }

    #[test]
    fn render_political_map_renders_land_sea_and_borders() {
        let world = fixture_world();
        let snap = MapSnapshot::render_political_map(&world, 128, 64);
        assert!(snap.width >= 32 && snap.height >= 32);
        assert_eq!(snap.rgba.len(), snap.width as usize * snap.height as usize * 4);

        let mut has_sea = false;
        let mut has_ejp = false;
        let mut has_wjp = false;
        let mut has_border = false;
        for &[r, g, b, _] in snap.rgba.as_chunks::<4>().0 {
            let rgb = [r, g, b];
            let sea = crate::ui::theme::MAP_BG;
            if rgb == [sea.r(), sea.g(), sea.b()] {
                has_sea = true;
            } else if rgb == [40, 100, 200] {
                has_ejp = true;
            } else if rgb == [200, 60, 50] {
                has_wjp = true;
            } else if rgb == BORDER_RGB {
                has_border = true;
            }
        }
        assert!(has_sea && has_ejp && has_wjp && has_border, "sea={has_sea} ejp={has_ejp} wjp={has_wjp} border={has_border}");
    }

    #[test]
    fn crop_and_encode_png_roundtrips_valid_png() {
        let mut img = egui::ColorImage::filled([40, 20], egui::Color32::WHITE);
        img[(10, 5)] = egui::Color32::from_rgb(200, 30, 40);
        let bytes = crop_and_encode_png(
            &img,
            egui::Rect::from_min_max(egui::pos2(4.0, 2.0), egui::pos2(14.0, 10.0)),
            2.0,
        )
        .expect("PNG encode");
        let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).expect("PNG decode");
        assert_eq!(decoded.width(), 20);
        assert_eq!(decoded.height(), 16);
    }
}
